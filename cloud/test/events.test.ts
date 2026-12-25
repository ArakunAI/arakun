// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env, runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { describe, expect, it, vi } from "vitest";
import type { Events } from "../src/events";
import { ulid } from "../src/util";
import { ADMIN, call } from "./helpers";
import { api, expectJson, join, makeDevice, message, openChannel, openEvents, register, seal, team, user, type Frame, type Socket, type TeamSetup } from "./clients";

function teamEvents(teamId: string) {
  return env.EVENTS.get(env.EVENTS.idFromName(`team:${teamId}`));
}

/// Sends a message on the team's channel and waits for its ack.
async function send(t: TeamSetup, text: string, channelId = t.channelId): Promise<number> {
  const s = await openChannel(t.owner.user, t.owner.device, t.teamId, channelId);
  s.send(await message(t.teamId, channelId, t.owner.device, 1, t.keys.get(1)!, text));
  const ack = await s.inbox.next();
  s.ws.close();
  if (typeof ack.seq !== "number") throw new Error(`expected an ack, got ${JSON.stringify(ack)}`);
  return ack.seq;
}

async function addChannel(t: TeamSetup): Promise<string> {
  const channelId = ulid();
  const name_ct = await seal(t.keys.get(1)!, 1, `arakun-teams/v1/channel|${t.teamId}|${channelId}|${channelId}`, "random");
  await expectJson(api(t.owner.user, "POST", `/teams/${t.teamId}/channels`, { body: { channel_id: channelId, name_ct } }), 201);
  return channelId;
}

/// Waits until the team's events object holds a head for the channel: the
/// channel reports it after its ack, in the background.
async function reported(t: TeamSetup, seq: number, channelId = t.channelId): Promise<void> {
  for (let i = 0; i < 200; i++) {
    const heads = await runInDurableObject<Events, { channel_id: string; seq: number }[]>(teamEvents(t.teamId) as DurableObjectStub, (o) => o.heads());
    if (heads.some((h) => h.channel_id === channelId && h.seq >= seq)) return;
    await new Promise((r) => setTimeout(r, 10));
  }
  throw new Error("the head was never reported");
}

/// The private members of a live Channel or Events that these tests reach into.
interface Inside {
  sql: SqlStorage;
  ctx: DurableObjectState;
  env: Cloudflare.Env;
  reportHead(teamId: string, channelId: string): Promise<void>;
}

function inside(o: object): Inside {
  return o as unknown as Inside;
}

/// The channel's pending head retry, if any.
function retryOf(t: TeamSetup) {
  const channel = env.CHANNEL.get(env.CHANNEL.idFromName(`${t.teamId}/${t.channelId}`));
  return runInDurableObject(channel, (o) => inside(o).sql.exec("SELECT seq, wait FROM head_retry").toArray()[0] ?? null);
}

/// Makes the next device insert commit and then lose its answer, as when the
/// stream that carries it is cut off. Returns how often the insert ran.
function loseDeviceInsert(): { runs: number } {
  const seen = { runs: 0 };
  const open = env.DB.withSession.bind(env.DB);
  const losing = (stmt: D1PreparedStatement) =>
    ({
      bind: (...values: unknown[]) => losing(stmt.bind(...values)),
      run: async () => {
        const result = await stmt.run();
        if (++seen.runs === 1) throw new Error("D1_ERROR: ReadableStream received over RPC disconnected prematurely.");
        return result;
      },
    }) as unknown as D1PreparedStatement;
  vi.spyOn(env.DB, "withSession").mockImplementation((constraint) => {
    const session = open(constraint);
    return {
      prepare: (query: string) => (query.startsWith("INSERT INTO devices") ? losing(session.prepare(query)) : session.prepare(query)),
      batch: (statements: D1PreparedStatement[]) => session.batch(statements),
      getBookmark: () => session.getBookmark(),
    } as unknown as D1DatabaseSession;
  });
  return seen;
}

/// The next frame.
async function next(s: Socket): Promise<Frame> {
  return s.inbox.next();
}

describe("team events", () => {
  it("send a channel's head for every stored message, and answer every channel's head in one call", async () => {
    const t = await team();
    const quiet = await addChannel(t);
    const m = await join(t);
    const ev = await openEvents(m.user, `/teams/${t.teamId}/events`);
    expect(await send(t, "one")).toBe(1);
    expect(await next(ev)).toEqual({ type: "head", channel_id: t.channelId, seq: 1, at: expect.any(Number) });
    expect(await send(t, "two")).toBe(2);
    expect(await next(ev)).toMatchObject({ type: "head", channel_id: t.channelId, seq: 2 });

    const heads = await expectJson<{ channel_id: string; seq: number; at: number | null }[]>(api(m.user, "GET", `/teams/${t.teamId}/unread`), 200);
    expect(heads.sort((a, b) => a.channel_id.localeCompare(b.channel_id))).toEqual(
      [
        { channel_id: t.channelId, seq: 2, at: expect.any(Number) },
        { channel_id: quiet, seq: 0, at: null },
      ].sort((a, b) => a.channel_id.localeCompare(b.channel_id)),
    );
    ev.ws.close();
  });

  it("ask a channel the events object never heard from, once, and keep what it says", async () => {
    const t = await team();
    await send(t, "before the events object knew");
    // Else the report could land after the delete below, and the test pass
    // without the channel being asked.
    await reported(t, 1);
    // As for a channel whose messages are older than the object.
    await runInDurableObject<Events, void>(teamEvents(t.teamId) as DurableObjectStub, (o) => void inside(o).sql.exec("DELETE FROM heads"));
    const [head] = await expectJson<{ seq: number }[]>(api(t.owner.user, "GET", `/teams/${t.teamId}/unread`), 200);
    expect(head!.seq).toBe(1);
    const kept = await runInDurableObject<Events, unknown>(teamEvents(t.teamId) as DurableObjectStub, (o) => o.heads());
    expect(kept).toEqual([{ channel_id: t.channelId, seq: 1, at: expect.any(Number) }]);
  });

  it("report a head again from the channel's alarm when the report failed", async () => {
    const t = await team();
    await send(t, "lost on the way");
    await reported(t, 1);
    const events = teamEvents(t.teamId);
    // As if the report after the send had failed: the events object lacks the
    // head, and the channel holds a retry.
    await runInDurableObject<Events, void>(events as DurableObjectStub, (o) => void inside(o).sql.exec("DELETE FROM heads"));
    const channel = env.CHANNEL.get(env.CHANNEL.idFromName(`${t.teamId}/${t.channelId}`));
    await runInDurableObject(channel, (o) =>
      void inside(o).sql.exec("INSERT INTO head_retry (one, team_id, channel_id, seq, wait) VALUES (1, ?, ?, 1, 10)", t.teamId, t.channelId),
    );
    expect(await runDurableObjectAlarm(channel)).toBe(false);
    await runInDurableObject(channel, (_o, state) => state.storage.setAlarm(Date.now() + 60_000));
    expect(await runDurableObjectAlarm(channel)).toBe(true);
    expect(await runInDurableObject<Events, unknown>(events as DurableObjectStub, (o) => o.heads())).toEqual([{ channel_id: t.channelId, seq: 1, at: expect.any(Number) }]);
    expect(await retryOf(t)).toBeNull();
  });

  it("keep a newer head's retry when an older report succeeds, and its backoff when another send fails", async () => {
    const t = await team();
    await send(t, "one");
    await reported(t, 1);
    const channel = env.CHANNEL.get(env.CHANNEL.idFromName(`${t.teamId}/${t.channelId}`));
    // A retry for seq 5 waits with a long backoff; a report of seq 1 that
    // succeeds must leave it, and a failed one must not shorten it.
    await runInDurableObject(channel, (o) => void inside(o).sql.exec("INSERT INTO head_retry (one, team_id, channel_id, seq, wait) VALUES (1, ?, ?, 5, 320)", t.teamId, t.channelId));
    await runInDurableObject(channel, (o) => inside(o).reportHead(t.teamId, t.channelId));
    expect(await retryOf(t)).toEqual({ seq: 5, wait: 320 });
    await runInDurableObject(channel, async (o, state) => {
      const ch = inside(o);
      const real = ch.env.EVENTS;
      ch.env = { ...ch.env, EVENTS: { idFromName: () => real.idFromName("x"), get: () => ({ head: () => Promise.reject(new Error("down")) }) } as unknown as Cloudflare.Env["EVENTS"] };
      try {
        await ch.reportHead(t.teamId, t.channelId);
      } finally {
        ch.env = { ...ch.env, EVENTS: real };
      }
      expect(await state.storage.getAlarm()).toBeNull();
    });
    expect(await retryOf(t)).toEqual({ seq: 5, wait: 320 });
  });

  it("never take a head back", async () => {
    const t = await team();
    const ev = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    const stub = teamEvents(t.teamId);
    await stub.head(t.channelId, 5, 100);
    expect(await next(ev)).toMatchObject({ type: "head", seq: 5 });
    await stub.head(t.channelId, 4, 99);
    await stub.head(t.channelId, 6, 101);
    expect(await next(ev)).toMatchObject({ type: "head", seq: 6 });
    ev.ws.close();
  });

  it("tell members which lists changed, and the people concerned on their own streams", async () => {
    const t = await team();
    const owner = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    await addChannel(t);
    expect(await next(owner)).toEqual({ type: "changed", what: ["channels"] });

    // The guest has the flag, so their stream is open before the invite.
    const guest = await user(9101, "guest");
    const d = await makeDevice();
    await expectJson(register(guest, d), 201);
    const mine = await openEvents(guest, "/events");
    await expectJson(api(t.owner.user, "POST", `/teams/${t.teamId}/invites`, { body: { github_login: guest.login } }), 201);
    expect(await next(owner)).toEqual({ type: "changed", what: ["invites"] });
    expect(await next(mine)).toEqual({ type: "changed", what: ["invites"] });

    const [inv] = await expectJson<{ invite_id: string }[]>(api(guest, "GET", "/invites"), 200);
    await expectJson(api(guest, "POST", `/invites/${inv!.invite_id}/accept`, { device: d }), 200);
    expect(await next(owner)).toEqual({ type: "changed", what: ["invites", "pending"] });
    expect(await next(mine)).toEqual({ type: "changed", what: ["invites", "pending"] });

    const [p] = await expectJson<{ request_id: string }[]>(api(t.owner.user, "GET", `/teams/${t.teamId}/pending`), 200);
    await expectJson(api(t.owner.user, "POST", `/teams/${t.teamId}/pending/${guest.id}/reject`, { body: { request_id: p!.request_id } }), 204);
    expect(await next(owner)).toEqual({ type: "changed", what: ["pending"] });
    expect(await next(mine)).toEqual({ type: "changed", what: ["pending"] });
    owner.ws.close();
    mine.ws.close();
  });

  it("tell an approved member they joined, and the team that its members and keys changed", async () => {
    const t = await team();
    const owner = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    const m = await join(t);
    const frames: unknown[] = [];
    for (;;) {
      const f = await next(owner);
      frames.push(f);
      if (JSON.stringify(f).includes("members")) break;
    }
    expect(frames.at(-1)).toEqual({ type: "changed", what: ["members", "pending", "envelopes"] });
    const mine = await openEvents(m.user, "/events");
    const second = await makeDevice();
    await expectJson(register(m.user, second, m.device, "phone"), 201);
    expect(await next(mine)).toEqual({ type: "changed", what: ["devices"] });
    expect(await next(owner)).toEqual({ type: "changed", what: ["devices"] });
    owner.ws.close();
    mine.ws.close();
  });

  it("tell of a new device when the answer to its insert was lost", async () => {
    const t = await team();
    const m = await join(t);
    const owner = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    const mine = await openEvents(m.user, "/events");
    const second = await makeDevice();
    const insert = loseDeviceInsert();
    expect(await expectJson(register(m.user, second, m.device, "phone"), 200)).toEqual({ device_id: second.id });
    expect(insert.runs).toBe(2);
    expect(await next(mine)).toEqual({ type: "changed", what: ["devices"] });
    expect(await next(owner)).toEqual({ type: "changed", what: ["devices"] });
    owner.ws.close();
    mine.ws.close();
  });

  it("close a removed member's team stream at once, and tell them on their own", async () => {
    const t = await team();
    const m = await join(t);
    const theirs = await openEvents(m.user, `/teams/${t.teamId}/events`);
    const mine = await openEvents(m.user, "/events");
    const owner = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    await expectJson(api(t.owner.user, "DELETE", `/teams/${t.teamId}/members/${m.user.id}`), 200);
    expect(await theirs.inbox.closedWith()).toEqual({ code: 4403, reason: "removed from the team" });
    expect(await next(mine)).toEqual({ type: "changed", what: ["teams"] });
    expect(await next(owner)).toEqual({ type: "changed", what: ["members", "team", "envelopes"] });
    // And they may not open it again, nor read the heads. Without the flag
    // they lost Teams access with the team, so the answer is 403.
    await expect(openEvents(m.user, `/teams/${t.teamId}/events`)).rejects.toThrow(/403/);
    expect((await api(m.user, "GET", `/teams/${t.teamId}/unread`)).status).toBe(403);
    mine.ws.close();
    owner.ws.close();
  });

  it("close a socket whose session ended or whose user was blocked, once its check is due", async () => {
    const t = await team();
    const out = await join(t);
    const blocked = await join(t);
    const a = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    const b = await openEvents(out.user, `/teams/${t.teamId}/events`);
    const c = await openEvents(blocked.user, `/teams/${t.teamId}/events`);
    expect((await api(out.user, "POST", "/auth/logout")).status).toBe(204);
    expect((await call("PUT", `/admin/users/${blocked.user.id}/block`, ADMIN)).status).toBe(204);
    // Make every socket's check due, as a minute later.
    await runInDurableObject<Events, void>(teamEvents(t.teamId) as DurableObjectStub, (o) => {
      for (const ws of inside(o).ctx.getWebSockets()) ws.serializeAttachment({ ...ws.deserializeAttachment(), until: 0 });
    });
    await send(t, "hi");
    expect(await next(a)).toMatchObject({ type: "head", seq: 1 });
    expect(await b.inbox.closedWith()).toEqual({ code: 4403, reason: "not allowed any more" });
    expect(await c.inbox.closedWith()).toEqual({ code: 4403, reason: "not allowed any more" });
    a.ws.close();
  });

  it("close an idle socket whose session ended, from the alarm", async () => {
    const t = await team();
    const out = await join(t);
    const a = await openEvents(t.owner.user, `/teams/${t.teamId}/events`);
    const b = await openEvents(out.user, `/teams/${t.teamId}/events`);
    expect((await api(out.user, "POST", "/auth/logout")).status).toBe(204);
    const events = teamEvents(t.teamId) as DurableObjectStub;
    expect(await runInDurableObject(events, (_o, state) => state.storage.getAlarm())).not.toBeNull();
    await runInDurableObject<Events, void>(events, (o) => {
      for (const ws of inside(o).ctx.getWebSockets()) ws.serializeAttachment({ ...ws.deserializeAttachment(), until: 0 });
    });
    expect(await runDurableObjectAlarm(events)).toBe(true);
    expect(await b.inbox.closedWith()).toEqual({ code: 4403, reason: "not allowed any more" });
    // The owner's socket stays, so the alarm comes back.
    expect(a.inbox.closed).toBeNull();
    expect(await runInDurableObject(events, (_o, state) => state.storage.getAlarm())).not.toBeNull();
    a.ws.close();
  });

  it("tell a member whose role changed on their own stream", async () => {
    const t = await team();
    const m = await join(t);
    const mine = await openEvents(m.user, "/events");
    await expectJson(api(t.owner.user, "PUT", `/teams/${t.teamId}/members/${m.user.id}`, { body: { role: "admin" } }), 200);
    expect(await next(mine)).toEqual({ type: "changed", what: ["teams"] });
    mine.ws.close();
  });

  it("refuse a stranger, and answer a ping", async () => {
    const t = await team();
    const stranger = await user(9102, "stranger");
    await expect(openEvents(stranger, `/teams/${t.teamId}/events`)).rejects.toThrow(/404/);
    expect((await api(stranger, "GET", `/teams/${t.teamId}/unread`)).status).toBe(404);
    expect((await api(t.owner.user, "GET", `/teams/${t.teamId}/events`)).status).toBe(426);
    // A raw socket: the inbox would read the answer as JSON.
    const res = await api(t.owner.user, "GET", `/teams/${t.teamId}/events`, { headers: { Upgrade: "websocket" } });
    const ws = res.webSocket!;
    const pong = new Promise((r) => ws.addEventListener("message", (e) => r(e.data), { once: true }));
    ws.accept();
    ws.send("ping");
    expect(await pong).toBe("pong");
    ws.close();
  });
});
