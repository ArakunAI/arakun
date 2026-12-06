// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env, runInDurableObject, SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import type { Channel } from "../src/channel";
import { tag, transferFetch, untag, type Cell, type Manifest, type Tagged } from "../src/transfer";

const AUTH = { Authorization: "Bearer transfer-test" };

async function call(method: string, path: string, body?: unknown): Promise<Response> {
  return SELF.fetch(`https://app.example${path}`, { method, headers: { ...AUTH, "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
}

async function op<T>(binding: string, name: string, body: unknown): Promise<T> {
  const res = await call("POST", `/_transfer/do/${binding}/${encodeURIComponent(name)}`, body);
  const data = (await res.json()) as T & { error?: string };
  if (!res.ok) throw new Error(data.error ?? String(res.status));
  return data;
}

/// What scripts/migrate-account.mjs does for one object, with small pages.
async function copy(binding: string, from: string, to: string, force = false): Promise<Manifest> {
  const m = await op<Manifest>(binding, from, { op: "manifest" });
  await op(binding, to, { op: "begin", manifest: m, force });
  for (const t of m.tables) {
    let offset: number | null = 0;
    while (offset !== null) {
      const page: { columns: string[]; rows: Cell[][]; next: number | null } = await op(binding, from, { op: "rows", table: t.name, offset, limit: 2 });
      if (page.rows.length) await op(binding, to, { op: "put_rows", table: t.name, columns: page.columns, rows: page.rows });
      offset = page.next;
    }
  }
  let after: string | null | undefined;
  do {
    const page: { entries: [string, Tagged][]; next: string | null } = await op(binding, from, { op: "kv", after: after ?? undefined, limit: 2 });
    if (page.entries.length) await op(binding, to, { op: "put_kv", entries: page.entries });
    after = page.next;
  } while (after);
  return op<Manifest>(binding, to, { op: "finish", manifest: m });
}

function channel(name: string) {
  return env.CHANNEL.get(env.CHANNEL.idFromName(name));
}

describe("transfer", () => {
  it("answers 404 without a secret and 401 with a wrong one", async () => {
    const url = new URL("https://app.example/_transfer/do/CHANNEL");
    const off = await transferFetch(new Request(url, { headers: AUTH }), url, { secret: undefined, objects: {}, buckets: {} });
    expect(off?.status).toBe(404);
    const res = await SELF.fetch(url, { headers: { Authorization: "Bearer nope" } });
    expect(res.status).toBe(401);
    expect(await transferFetch(new Request("https://app.example/teams"), new URL("https://app.example/teams"), { secret: "x", objects: {}, buckets: {} })).toBeNull();
  });

  it("round-trips stored values", () => {
    const value = {
      $: "not a tag",
      n: [1, -0, NaN, Infinity, 2n ** 70n],
      d: new Date(1_700_000_000_000),
      bytes: new Uint8Array([1, 2, 255]),
      ab: new Uint16Array([7, 8]).buffer,
      map: new Map<unknown, unknown>([["k", new Set([1, "two"])]]),
      none: undefined,
      nil: null,
    };
    const back = untag(JSON.parse(JSON.stringify(tag(value))) as Tagged);
    expect(back).toEqual(value);
    expect(Object.is((back as typeof value).n[1], -0)).toBe(true);
    expect(() => tag(new RegExp("x"))).toThrow(/cannot copy/);
  });

  it("copies a channel's rows, counter, keys and alarm to another object", async () => {
    const from = `t-${crypto.randomUUID()}/a`;
    const to = `t-${crypto.randomUUID()}/b`;
    const alarm = Date.now() + 3_600_000;
    await runInDurableObject<Channel, void>(channel(from), async (_o, state) => {
      const sql = state.storage.sql;
      for (let i = 1; i <= 5; i++) sql.exec("INSERT INTO messages (id, at, device_id, message) VALUES (?, ?, 'd1', ?)", `m${i}`, i, JSON.stringify({ epoch: 1, i }));
      // The newest is gone: the counter is past every stored key, and the trigger keeps its ID.
      sql.exec("DELETE FROM messages WHERE seq = 5");
      await state.storage.put({ plain: "text", bytes: new Uint8Array([9, 9]), nested: { m: new Map([[1, 2]]) } });
      await state.storage.setAlarm(alarm);
    });

    const got = await copy("CHANNEL", from, to);
    expect(got.tables.find((t) => t.name === "messages")?.rows).toBe(4);
    expect(got.tables.find((t) => t.name === "retired_ids")?.rows).toBe(1);
    expect(got.sequence).toEqual([{ name: "messages", seq: 5 }]);
    expect(got.kv).toBe(3);
    expect(got.alarm).toBe(alarm);

    await runInDurableObject<Channel, void>(channel(to), async (_o, state) => {
      const sql = state.storage.sql;
      expect(sql.exec("SELECT seq, id FROM messages ORDER BY seq").toArray()).toEqual([1, 2, 3, 4].map((i) => ({ seq: i, id: `m${i}` })));
      // The trigger came over too, and a new message does not reuse the deleted seq.
      sql.exec("INSERT INTO messages (id, at, device_id, message) VALUES ('m6', 6, 'd1', '{}')");
      expect(sql.exec("SELECT MAX(seq) AS s FROM messages").one().s).toBe(6);
      sql.exec("DELETE FROM messages WHERE id = 'm1'");
      expect(sql.exec("SELECT COUNT(*) AS n FROM retired_ids").one().n).toBe(2);
      expect(await state.storage.get("bytes")).toEqual(new Uint8Array([9, 9]));
      expect(await state.storage.get("nested")).toEqual({ m: new Map([[1, 2]]) });
      await state.storage.deleteAlarm();
    });
    await runInDurableObject<Channel, void>(channel(from), async (_o, state) => {
      await state.storage.deleteAlarm();
    });
  });

  it("refuses to copy over an object with data unless forced", async () => {
    const from = `t-${crypto.randomUUID()}/a`;
    const to = `t-${crypto.randomUUID()}/b`;
    for (const [name, id] of [[from, "new"], [to, "old"]] as const) {
      await runInDurableObject<Channel, void>(channel(name), (_o, state) => {
        state.storage.sql.exec("INSERT INTO messages (id, at, device_id, message) VALUES (?, 1, 'd', '{}')", id);
      });
    }
    await expect(copy("CHANNEL", from, to)).rejects.toThrow(/already holds data/);
    await copy("CHANNEL", from, to, true);
    await runInDurableObject<Channel, void>(channel(to), (_o, state) => {
      expect(state.storage.sql.exec("SELECT id FROM messages").toArray()).toEqual([{ id: "new" }]);
    });
  });

  it("names the objects to copy from the database", async () => {
    await env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (4242, 'mover', 1, 1)").run();
    await env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES ('movemovemovemove', 4242, 'p', 'Desk', 'app', 1, 1)").run();
    const names = async (binding: string) => ((await (await call("GET", `/_transfer/do/${binding}`)).json()) as { names: string[] }).names;
    expect(await names("RELAY")).toEqual(["movemovemovemove"]);
    expect(await names("EVENTS")).toContain("user:4242");
    expect((await call("GET", "/_transfer/do/NOPE")).status).toBe(404);
  });

  it("copies an R2 object with its metadata", async () => {
    const key = `share-${crypto.randomUUID()}`;
    await env.ARTIFACTS!.put(key, "<p>hi</p>", { httpMetadata: { contentType: "text/html; charset=utf-8" }, customMetadata: { title: "A%20page", created_at: "17" } });
    const list = (await (await call("GET", "/_transfer/r2/ARTIFACTS")).json()) as { objects: { key: string; customMetadata: Record<string, string> }[] };
    expect(list.objects.find((o) => o.key === key)?.customMetadata).toEqual({ title: "A%20page", created_at: "17" });

    const got = await call("GET", `/_transfer/r2/ARTIFACTS/object?key=${key}`);
    const meta = got.headers.get("x-transfer-meta")!;
    const body = await got.arrayBuffer();
    const copyKey = `${key}-copy`;
    const put = await SELF.fetch(`https://app.example/_transfer/r2/ARTIFACTS/object?key=${copyKey}`, {
      method: "PUT",
      headers: { ...AUTH, "x-transfer-meta": meta, "content-length": String(body.byteLength) },
      body,
    });
    expect(put.status).toBe(200);
    const copied = await env.ARTIFACTS!.get(copyKey);
    expect(await copied!.text()).toBe("<p>hi</p>");
    expect(copied!.httpMetadata?.contentType).toBe("text/html; charset=utf-8");
    expect(copied!.customMetadata).toEqual({ title: "A%20page", created_at: "17" });

    // A share removed from the old bucket is deleted from the new one, so it stops being served.
    const removed = await SELF.fetch(`https://app.example/_transfer/r2/ARTIFACTS/object?key=${copyKey}`, { method: "DELETE", headers: AUTH });
    expect(removed.status).toBe(204);
    expect(await env.ARTIFACTS!.get(copyKey)).toBeNull();
    await env.ARTIFACTS!.delete(key);
  });
});
