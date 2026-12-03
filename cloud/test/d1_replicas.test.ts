// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// D1 sessions on read replicas (src/d1_replicas.ts) and the cached session
// check (src/auth.ts). The local D1 has no replicas, so these check the
// plumbing: bookmarks in and out, the write mark and the cache.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { logout, session } from "../src/auth";
import { BOOKMARK_HEADER, openReplicas, primary } from "../src/d1_replicas";
import { hex, sha256 } from "../src/util";
import { as, call, signIn } from "./helpers";

/// Collects what `finish` hands to waitUntil, so a test can wait for it.
function context(): { waitUntil(p: Promise<unknown>): void; done(): Promise<unknown> } {
  const pending: Promise<unknown>[] = [];
  return { waitUntil: (p) => pending.push(p), done: () => Promise.all(pending) };
}

describe("D1 sessions", () => {
  it("answers each API request with a bookmark", async () => {
    const { session: token } = await signIn(9101, "replica-one");
    const res = await call("GET", "/me", as(token));
    expect(res.status).toBe(200);
    expect(res.headers.get(BOOKMARK_HEADER)).toMatch(/^[0-9a-f]+(-[0-9a-f]+)+$/i);
  });

  it("starts from the bookmark a client sends back", async () => {
    const { session: token } = await signIn(9102, "replica-two");
    const first = await call("GET", "/me", as(token));
    const bookmark = first.headers.get(BOOKMARK_HEADER)!;
    const again = await call("GET", "/me", { ...as(token), [BOOKMARK_HEADER]: bookmark });
    expect(again.status).toBe(200);
  });

  it("ignores a bookmark that is not one", async () => {
    const { session: token } = await signIn(9103, "replica-three");
    const res = await call("GET", "/me", { ...as(token), [BOOKMARK_HEADER]: "'; DROP TABLE sessions; --" });
    expect(res.status).toBe(200);
  });

  it("marks a token after a write, and not after a read", async () => {
    const token = "replica-token";
    const key = `https://d1-wrote.invalid/${hex(await sha256(token))}`;
    await caches.default.delete(key);

    const get = new Request("https://teams.test/me");
    const read = await openReplicas(get, env.DB, token);
    await read.db.prepare("SELECT 1").run();
    const readCtx = context();
    read.finish(get, new Response("ok"), readCtx);
    await readCtx.done();
    expect(await caches.default.match(key)).toBeUndefined();

    const post = new Request("https://teams.test/teams", { method: "POST" });
    const write = await openReplicas(post, env.DB, token);
    await write.db.prepare("UPDATE accounts SET plan = plan WHERE id = -1").run();
    const writeCtx = context();
    write.finish(post, new Response("ok"), writeCtx);
    await writeCtx.done();
    expect(await caches.default.match(key)).toBeDefined();

    // The marked token's next GET still answers, from the primary.
    const after = await openReplicas(get, env.DB, token);
    expect(await after.db.prepare("SELECT 1 AS one").first("one")).toBe(1);
  });

  it("leaves a socket's answer as it is", async () => {
    const replicas = await openReplicas(new Request("https://teams.test/events"), env.DB, null);
    await replicas.db.prepare("SELECT 1").run();
    const socket = new Response(null, { status: 101, webSocket: new WebSocketPair()[0] });
    expect(replicas.finish(new Request("https://teams.test/events"), socket, context())).toBe(socket);
  });

  it("reaches the primary from a session, and leaves a plain binding as it is", async () => {
    expect(primary(env.DB)).toBe(env.DB);
    const replicas = await openReplicas(new Request("https://teams.test/me"), env.DB, null);
    const sure = primary(replicas.db);
    expect(sure).not.toBe(replicas.db);
    expect(await sure.prepare("SELECT 1 AS one").first("one")).toBe(1);
  });
});

describe("cached session checks", () => {
  const cached = { ...env, SESSION_CACHE_SECONDS: "60" };
  const request = (token: string, init: RequestInit = {}) =>
    new Request("https://teams.test/me", { ...init, headers: { ...as(token), ...(init.headers ?? {}) } });

  it("serve a check from this location's cache", async () => {
    const { session: token } = await signIn(9111, "cached-one");
    expect(await session(request(token), cached)).not.toBeNull();
    // Gone from D1, still in the cache for its seconds.
    await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?").bind(hex(await sha256(token))).run();
    expect(await session(request(token), cached)).not.toBeNull();
    // Without the cache, D1 decides.
    expect(await session(request(token), env)).toBeNull();
  });

  it("keep the flag apart", async () => {
    const { session: token } = await signIn(9112, "cached-two");
    expect((await session(request(token), cached, { flag: "linear" }))?.flagged).toBe(false);
    expect((await session(request(token), cached, { flag: "linear" }))?.flagged).toBe(false);
    expect((await session(request(token), cached))?.flagged).toBe(false);
  });

  it("drop on sign-out", async () => {
    const { session: token } = await signIn(9113, "cached-three");
    expect(await session(request(token), cached)).not.toBeNull();
    expect(await session(request(token), cached, { flag: "teams" })).not.toBeNull();
    const out = await logout(request(token, { method: "POST" }), cached);
    expect(out.status).toBe(204);
    expect(await session(request(token), cached)).toBeNull();
    expect(await session(request(token), cached, { flag: "teams" })).toBeNull();
  });

  it("are off unless SESSION_CACHE_SECONDS is set", async () => {
    const { session: token } = await signIn(9114, "cached-four");
    expect(await session(request(token), env)).not.toBeNull();
    await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?").bind(hex(await sha256(token))).run();
    expect(await session(request(token), env)).toBeNull();
  });
});
