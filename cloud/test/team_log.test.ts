// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The membership log of PROTOCOL.md: entries signed with WebCrypto as a client
// signs them, and what the Worker takes, refuses and serves.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { b64url, ulid, utf8 } from "../src/util";
import { entryHash, entrySigned, parseEntry } from "../src/team_log";
import { sigKey, verify } from "../src/wire";
// What WebCrypto signed for log.rs's tests (src/arakun_teams/testdata/vectors.mjs
// --log): the Worker must read the same text, hash and signature out of it.
import vectors from "../../src/arakun_teams/testdata/vectors.json";
import { api, envelope, expectJson, makeDevice, newKey, register, signText, team, user, type Device, type User } from "./clients";

type Role = "owner" | "admin" | "member";

interface Person {
  user: User;
  device: Device;
}

/// A client's view of a team's log: where the next entry goes.
interface Log {
  teamId: string;
  seq: number;
  prev: string;
}

interface Change {
  kind: "create" | "add" | "remove" | "leave" | "role";
  subject: number;
  role?: Role | null;
  first?: Device;
}

/// The entry for `change`, signed by `device` of `by`, as log.rs signs it.
/// The text is written out here, not taken from src/team_log.ts, so the test
/// checks the Worker's spelling of it.
async function sign(log: Log, by: User, device: Device, change: Change): Promise<Record<string, unknown>> {
  const e = {
    v: 1,
    team_id: log.teamId,
    seq: log.seq,
    prev: log.prev,
    at: 1_795_000_000,
    by: by.id,
    device: device.id,
    kind: change.kind,
    subject: change.subject,
    role: change.role ?? null,
    first_device: change.first?.id ?? null,
    first_enc_pub: change.first?.encPub ?? null,
  };
  const text = `arakun-teams/v1/log|${e.team_id}|${e.seq}|${e.prev}|${e.at}|${e.by}|${e.device}|${e.kind}|${e.subject}|${e.role ?? ""}|${e.first_device ?? ""}|${e.first_enc_pub ?? ""}`;
  return { ...e, sig: await signText(device, text) };
}

async function hashOf(e: Record<string, unknown>): Promise<string> {
  const text = `arakun-teams/v1/log|${e.team_id}|${e.seq}|${e.prev}|${e.at}|${e.by}|${e.device}|${e.kind}|${e.subject}|${e.role ?? ""}|${e.first_device ?? ""}|${e.first_enc_pub ?? ""}`;
  return b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", utf8(text) as BufferSource)));
}

/// Moves the client's view past an entry the Worker took.
async function took(log: Log, e: Record<string, unknown>): Promise<void> {
  log.seq += 1;
  log.prev = await hashOf(e);
}

let nextId = 7000;

async function person(flag = true): Promise<Person> {
  const id = nextId++;
  const p = { user: await user(id, `log-${id}`, flag), device: await makeDevice() };
  await expectJson(register(p.user, p.device), 201);
  return p;
}

/// A team started with the log's create, with its first key on the owner's device.
async function logTeam(): Promise<{ owner: Person; log: Log; key: Uint8Array }> {
  const owner = await person();
  const log = { teamId: ulid(), seq: 0, prev: "" };
  const entry = await sign(log, owner.user, owner.device, { kind: "create", subject: owner.user.id, role: "owner", first: owner.device });
  expect(await expectJson(api(owner.user, "POST", "/teams", { body: { name: "Arakun", entry } }), 201)).toEqual({ team_id: log.teamId, epoch: 1 });
  await took(log, entry);
  const key = newKey();
  await expectJson(
    api(owner.user, "PUT", `/teams/${log.teamId}/envelopes`, { device: owner.device, body: { envelopes: [await envelope(log.teamId, 1, key, owner.device, owner.device)] } }),
    200,
  );
  return { owner, log, key };
}

/// Invite and accept: `p` waits for approval. Answers the request ID.
async function ask(teamId: string, admin: Person, p: Person): Promise<string> {
  await expectJson(api(admin.user, "POST", `/teams/${teamId}/invites`, { body: { github_login: p.user.login } }), 201);
  const [inv] = await expectJson<{ invite_id: string }[]>(api(p.user, "GET", "/invites"), 200);
  await expectJson(api(p.user, "POST", `/invites/${inv!.invite_id}/accept`, { device: p.device }), 200);
  const pending = await expectJson<{ github_id: number; request_id: string }[]>(api(admin.user, "GET", `/teams/${teamId}/pending`), 200);
  return pending.find((r) => r.github_id === p.user.id)!.request_id;
}

function approve(teamId: string, admin: Person, p: Person, requestId: string, key: Uint8Array, entry?: unknown) {
  return envelope(teamId, 1, key, p.device, admin.device).then((e) =>
    api(admin.user, "POST", `/teams/${teamId}/pending/${p.user.id}/approve`, { device: admin.device, body: { request_id: requestId, envelopes: [e], entry } }),
  );
}

/// `p` joins with the add `admin` signs.
async function add(t: { log: Log; key: Uint8Array }, admin: Person, p: Person): Promise<void> {
  const requestId = await ask(t.log.teamId, admin, p);
  const entry = await sign(t.log, admin.user, admin.device, { kind: "add", subject: p.user.id, role: "member", first: p.device });
  await expectJson(approve(t.log.teamId, admin, p, requestId, t.key, entry), 200);
  await took(t.log, entry);
}

async function setRole(log: Log, owner: Person, p: Person, role: Role): Promise<void> {
  const entry = await sign(log, owner.user, owner.device, { kind: "role", subject: p.user.id, role });
  await expectJson(api(owner.user, "PUT", `/teams/${log.teamId}/members/${p.user.id}`, { body: { role, entry } }), 200);
  await took(log, entry);
}

interface Page {
  entries: Record<string, unknown>[];
  devices: Record<string, { device_id: string; enc_pub: string }[]>;
  more: boolean;
}

describe("membership log", () => {
  it("signs, hashes and checks the entries of the shared test vectors as log.rs does", async () => {
    const log = vectors.log;
    const key = await sigKey(vectors.sender.sig_pub);
    expect(key).not.toBeNull();
    let prev = "";
    for (const [i, raw] of log.entries.entries()) {
      const e = await parseEntry(raw, vectors.team_id);
      if (typeof e === "string") throw new Error(e);
      expect(e.prev).toBe(prev);
      expect(entrySigned(e)).toBe(log.signed[i]);
      expect(await entryHash(e)).toBe(log.hashes[i]);
      expect(await verify(key!, e.sig, entrySigned(e))).toBe(true);
      prev = log.hashes[i]!;
    }
  });

  it("starts with the create of a new team and serves each entry with its people's devices", async () => {
    const t = await logTeam();
    const { owner, log } = t;
    const got = await expectJson(api(owner.user, "GET", `/teams/${log.teamId}`), 200);
    expect(got.log_head).toEqual({ seq: 0, hash: log.prev });

    const a = await person();
    const m = await person();
    await add(t, owner, a);
    await setRole(log, owner, a, "admin");
    // The new admin adds someone, from a later device that chains to their first.
    const later = await makeDevice();
    await expectJson(register(a.user, later, a.device), 201);
    await add(t, { user: a.user, device: later }, m);
    // The member leaves, and the owner removes the admin.
    const leave = await sign(log, m.user, m.device, { kind: "leave", subject: m.user.id });
    expect(await expectJson(api(m.user, "DELETE", `/teams/${log.teamId}/members/${m.user.id}`, { body: { entry: leave } }), 200)).toMatchObject({ rotation_pending: true });
    await took(log, leave);
    const remove = await sign(log, owner.user, owner.device, { kind: "remove", subject: a.user.id });
    await expectJson(api(owner.user, "DELETE", `/teams/${log.teamId}/members/${a.user.id}`, { body: { entry: remove } }), 200);
    await took(log, remove);

    const page = await expectJson<Page>(api(owner.user, "GET", `/teams/${log.teamId}/log`), 200);
    expect(page.more).toBe(false);
    expect(page.entries.map((e) => [e.seq, e.kind])).toEqual([
      [0, "create"],
      [1, "add"],
      [2, "role"],
      [3, "add"],
      [4, "leave"],
      [5, "remove"],
    ]);
    expect(page.entries[5]).toEqual(remove);
    expect(page.entries[3]!.device).toBe(later.id);
    // Those who left are served too: a client that joins later checks their entries.
    expect(Object.keys(page.devices).sort()).toEqual([owner.user.id, a.user.id, m.user.id].map(String).sort());
    expect(page.devices[String(a.user.id)]!.map((d) => d.device_id).sort()).toEqual([a.device.id, later.id].sort());
    expect(page.devices[String(m.user.id)]![0]!.enc_pub).toBe(m.device.encPub);

    const rest = await expectJson<Page>(api(owner.user, "GET", `/teams/${log.teamId}/log?after=3`), 200);
    expect(rest.entries.map((e) => e.seq)).toEqual([4, 5]);
    expect(Object.keys(rest.devices).sort()).toEqual([owner.user.id, a.user.id, m.user.id].map(String).sort());
    await expectJson(api(owner.user, "GET", `/teams/${log.teamId}/log?after=-1`), 400);
    // Only members read it.
    await expectJson(api(m.user, "GET", `/teams/${log.teamId}/log`), 404);
  });

  it("needs the entry for each change of a team on the log, and keeps v1 teams without one", async () => {
    const t = await logTeam();
    const p = await person();
    const requestId = await ask(t.log.teamId, t.owner, p);
    const needs = await expectJson(approve(t.log.teamId, t.owner, p, requestId, t.key), 409);
    expect(needs.error).toMatch(/membership log/);
    await expectJson(api(t.owner.user, "PUT", `/teams/${t.log.teamId}/members/${t.owner.user.id}`, { body: { role: "owner" } }), 409);
    const entry0 = await sign(t.log, t.owner.user, t.owner.device, { kind: "add", subject: p.user.id, role: "member", first: p.device });
    await expectJson(approve(t.log.teamId, t.owner, p, requestId, t.key, entry0), 200);
    await expectJson(api(p.user, "DELETE", `/teams/${t.log.teamId}/members/${p.user.id}`), 409);
    expect((await env.DB.prepare("SELECT COUNT(*) AS n FROM members WHERE team_id = ?").bind(t.log.teamId).first<{ n: number }>())!.n).toBe(2);

    // A v1 team takes changes as before, and refuses an entry until it is on the log.
    const v1 = await team();
    const owner = { user: v1.owner.user, device: v1.owner.device };
    const q = await person();
    const rq = await ask(v1.teamId, owner, q);
    const entry = await sign({ teamId: v1.teamId, seq: 1, prev: "A".repeat(43) }, owner.user, owner.device, { kind: "add", subject: q.user.id, role: "member", first: q.device });
    expect((await expectJson(approve(v1.teamId, owner, q, rq, v1.keys.get(1)!, entry), 409)).error).toMatch(/no log yet/);
    await expectJson(approve(v1.teamId, owner, q, rq, v1.keys.get(1)!), 200);
    expect((await expectJson(api(owner.user, "GET", `/teams/${v1.teamId}/log`), 200)).entries).toEqual([]);
  });

  it("refuses an entry that is not the change, not in order, not signed by the caller's device, or not well formed", async () => {
    const t = await logTeam();
    const { owner, log } = t;
    const p = await person();
    const requestId = await ask(log.teamId, owner, p);
    const good = { kind: "add" as const, subject: p.user.id, role: "member" as const, first: p.device };
    const refused = async (entry: unknown, status: number) => (await expectJson(approve(log.teamId, owner, p, requestId, t.key, entry), status)).error as string;

    expect(await refused(await sign(log, owner.user, owner.device, { ...good, subject: owner.user.id }), 400)).toMatch(/not the add of this member/);
    expect(await refused(await sign({ ...log, seq: 2 }, owner.user, owner.device, good), 409)).toMatch(/log is at entry 1/);
    expect(await refused(await sign({ ...log, prev: "A".repeat(43) }, owner.user, owner.device, good), 409)).toMatch(/log is at entry 1/);
    // Another device, of no one or of someone else, and a changed field.
    const stranger = await makeDevice();
    expect(await refused(await sign(log, owner.user, stranger, good), 400)).toMatch(/signature/);
    expect(await refused(await sign(log, owner.user, p.device, good), 400)).toMatch(/signature/);
    expect(await refused({ ...(await sign(log, owner.user, owner.device, good)), at: 1 }, 400)).toMatch(/signature/);
    // first_enc_pub must be the enc_pub of the subject's first device.
    expect(await refused(await sign(log, owner.user, owner.device, { ...good, first: { ...p.device, encPub: stranger.encPub } }), 400)).toMatch(/first device/);
    // Signed by someone other than the caller.
    expect(await refused(await sign(log, p.user, p.device, good), 400)).toMatch(/someone else/);
    // A field the protocol does not list, and a missing one.
    const entry = await sign(log, owner.user, owner.device, good);
    expect(await refused({ ...entry, note: "hi" }, 400)).toMatch(/no field "note"/);
    const { at: _, ...noAt } = entry;
    expect(await refused(noAt, 400)).toMatch(/needs at/);
    expect(await refused({ ...entry, role: "admin" }, 400)).toMatch(/makes a member/);
    // A later device is not the first one.
    const later = await makeDevice();
    await expectJson(register(p.user, later, p.device), 201);
    const twoDevices = async (entry: unknown) => {
      const es = await Promise.all([p.device, later].map((d) => envelope(log.teamId, 1, t.key, d, owner.device)));
      return api(owner.user, "POST", `/teams/${log.teamId}/pending/${p.user.id}/approve`, { device: owner.device, body: { request_id: requestId, envelopes: es, entry } });
    };
    expect((await expectJson(twoDevices(await sign(log, owner.user, owner.device, { ...good, first: later })), 400)).error).toMatch(/first device/);
    expect((await env.DB.prepare("SELECT COUNT(*) AS n FROM team_log WHERE team_id = ?").bind(log.teamId).first<{ n: number }>())!.n).toBe(1);
    await expectJson(twoDevices(entry), 200);
  });

  it("checks the role rules against the log", async () => {
    const t = await logTeam();
    const { owner, log } = t;
    const a = await person();
    await add(t, owner, a);
    await setRole(log, owner, a, "admin");
    // The last owner cannot step down, and an admin cannot remove an owner.
    const down = await sign(log, owner.user, owner.device, { kind: "role", subject: owner.user.id, role: "admin" });
    await expectJson(api(owner.user, "PUT", `/teams/${log.teamId}/members/${owner.user.id}`, { body: { role: "admin", entry: down } }), 403);
    const kick = await sign(log, a.user, a.device, { kind: "remove", subject: owner.user.id });
    await expectJson(api(a.user, "DELETE", `/teams/${log.teamId}/members/${owner.user.id}`, { body: { entry: kick } }), 403);
    // A role change that is not the one asked for.
    const other = await sign(log, owner.user, owner.device, { kind: "role", subject: a.user.id, role: "owner" });
    await expectJson(api(owner.user, "PUT", `/teams/${log.teamId}/members/${a.user.id}`, { body: { role: "member", entry: other } }), 400);
    // The owner hands the team over, and the log follows.
    await setRole(log, owner, a, "owner");
    await setRole(log, owner, owner, "admin");
    const head = await expectJson(api(a.user, "GET", `/teams/${log.teamId}`), 200);
    expect(head.log_head).toEqual({ seq: log.seq - 1, hash: log.prev });
    expect(head.members.map((m: { role: Role }) => m.role).sort()).toEqual(["admin", "owner"]);
  });

  it("refuses a create whose first device is not the caller's, and a team ID taken already", async () => {
    const owner = await person();
    const later = await makeDevice();
    await expectJson(register(owner.user, later, owner.device), 201);
    const log = { teamId: ulid(), seq: 0, prev: "" };
    const create = (first: Device, by = owner.device) => sign(log, owner.user, by, { kind: "create", subject: owner.user.id, role: "owner", first });
    await expectJson(api(owner.user, "POST", "/teams", { body: { name: "A", entry: await create(later) } }), 400);
    await expectJson(api(owner.user, "POST", "/teams", { body: { name: "A", entry: await create(owner.device, await makeDevice()) } }), 400);
    const entry = await create(owner.device, later);
    await expectJson(api(owner.user, "POST", "/teams", { body: { name: "A", entry } }), 201);
    expect((await expectJson(api(owner.user, "POST", "/teams", { body: { name: "A", entry } }), 409)).error).toMatch(/exists/);
    const add = await sign({ ...log, teamId: ulid() }, owner.user, owner.device, { kind: "add", subject: 1, role: "member", first: owner.device });
    await expectJson(api(owner.user, "POST", "/teams", { body: { name: "A", entry: add } }), 400);
  });

  it("moves a v1 team onto the log when the entries describe its members", async () => {
    const v1 = await team();
    const owner = { user: v1.owner.user, device: v1.owner.device };
    const a = await person();
    const m = await person();
    for (const p of [a, m]) await expectJson(approve(v1.teamId, owner, p, await ask(v1.teamId, owner, p), v1.keys.get(1)!), 200);
    await expectJson(api(owner.user, "PUT", `/teams/${v1.teamId}/members/${a.user.id}`, { body: { role: "admin" } }), 200);

    const roster = async (log: Log, withRole = true) => {
      const out = [];
      for (const change of [
        { kind: "create", subject: owner.user.id, role: "owner", first: owner.device },
        { kind: "add", subject: a.user.id, role: "member", first: a.device },
        { kind: "add", subject: m.user.id, role: "member", first: m.device },
        ...(withRole ? [{ kind: "role", subject: a.user.id, role: "admin" }] : []),
      ] as Change[]) {
        const e = await sign(log, owner.user, owner.device, change);
        out.push(e);
        await took(log, e);
      }
      return out;
    };
    const path = `/teams/${v1.teamId}/log`;
    // One that leaves out the admin's role is not the team as it is.
    expect((await expectJson(api(owner.user, "POST", path, { body: { entries: await roster({ teamId: v1.teamId, seq: 0, prev: "" }, false) } }), 409)).error).toMatch(/members/);
    // Only an owner moves it.
    await expectJson(api(a.user, "POST", path, { body: { entries: await roster({ teamId: v1.teamId, seq: 0, prev: "" }) } }), 403);
    const log = { teamId: v1.teamId, seq: 0, prev: "" };
    const entries = await roster(log);
    expect(await expectJson(api(owner.user, "POST", path, { body: { entries } }), 200)).toEqual({ seq: 3, hash: log.prev });
    expect((await expectJson<Page>(api(m.user, "GET", path), 200)).entries).toEqual(entries);
    await expectJson(api(owner.user, "POST", path, { body: { entries } }), 409);
    // From now on, a change needs its entry.
    const leave = await sign(log, m.user, m.device, { kind: "leave", subject: m.user.id });
    await expectJson(api(m.user, "DELETE", `/teams/${v1.teamId}/members/${m.user.id}`), 409);
    await expectJson(api(m.user, "DELETE", `/teams/${v1.teamId}/members/${m.user.id}`, { body: { entry: leave } }), 200);
  });

  it("holds at most 10,000 entries, served in pages", async () => {
    const t = await logTeam();
    const { owner, log } = t;
    // Entries 1 to 9999 written straight to D1: the Worker reads only the
    // newest to place the next one.
    const body = JSON.stringify({ by: owner.user.id, subject: owner.user.id });
    await env.DB.prepare(
      `WITH RECURSIVE n(seq) AS (SELECT 1 UNION ALL SELECT seq + 1 FROM n WHERE seq < 9999)
       INSERT INTO team_log (team_id, seq, hash, body, created_at) SELECT ?1, seq, 'h' || seq, ?2, 0 FROM n`,
    )
      .bind(log.teamId, body)
      .run();
    // A hash in shape for the newest, for the next entry to name.
    await env.DB.prepare("UPDATE team_log SET hash = ? WHERE team_id = ? AND seq = 9999").bind("B".repeat(43), log.teamId).run();
    const atCap = await sign({ teamId: log.teamId, seq: 10_000, prev: "B".repeat(43) }, owner.user, owner.device, { kind: "role", subject: owner.user.id, role: "owner" });
    expect((await expectJson(api(owner.user, "PUT", `/teams/${log.teamId}/members/${owner.user.id}`, { body: { role: "owner", entry: atCap } }), 409)).error).toMatch(/at most 10000/);

    const first = await expectJson<Page>(api(owner.user, "GET", `/teams/${log.teamId}/log`), 200);
    expect(first.entries.length).toBe(1000);
    expect(first.more).toBe(true);
    const last = await expectJson<Page>(api(owner.user, "GET", `/teams/${log.teamId}/log?after=9000`), 200);
    expect(last.entries.length).toBe(999);
    expect(last.more).toBe(false);
  });
});
