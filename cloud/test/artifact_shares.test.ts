// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Sharing an artifact by link: asking for it, sharing, listing and removing,
// and the operator's side. The request code is the one cloud access uses
// (cloud_access.test.ts covers it in full).
import { createExecutionContext, env } from "cloudflare:test";
import { beforeEach, describe, expect, it, vi } from "vitest";
import worker from "../src/index";
import { MAX_PAGE, MAX_SHARES, SHARE_ID, cleanTitle, newShareId } from "../src/artifact_shares";
import { ADMIN, as, call, github, nowSeconds, signIn } from "./helpers";

const PAGE = "<!doctype html><title>Hello</title><h1>Hello</h1>";
const ORIGIN = "http://localhost:8789";

interface Share {
  id: string;
  url: string;
  title: string;
  size: number;
  created_at: number;
}

async function user(id: number, login: string) {
  github.profiles.set(id, { id, login, created_at: "2020-01-01T00:00:00Z", public_repos: 12, followers: 3, following: 4 });
  return signIn(id, login);
}

/// A signed-in account that may share.
async function sharer(id: number, login: string) {
  const me = await user(id, login);
  expect((await call("PUT", `/admin/users/${me.account_id}/flags/artifacts`, ADMIN)).status).toBe(200);
  return me;
}

function share(session: string, body: BodyInit = PAGE, title = "Hello"): Promise<Response> {
  return call("POST", `/artifacts/shares?title=${encodeURIComponent(title)}`, { ...as(session), "Content-Type": "text/html" }, body);
}

beforeEach(async () => {
  const kept = await env.ARTIFACTS!.list();
  for (const o of kept.objects) await env.ARTIFACTS!.delete(o.key);
});

describe("asking to share artifacts", () => {
  it("is a request of its own, and a grant sets the artifacts flag", async () => {
    const me = await user(5001, "maker");
    const first = await call("GET", "/artifacts/access", as(me.session));
    expect(await first.json()).toEqual({ status: "none", requested_at: null, decided_at: null, retry_at: null, github: true });
    expect((await share(me.session)).status).toBe(403);

    const asked = await call("POST", "/artifacts/access", { ...as(me.session), "Content-Type": "application/json" }, JSON.stringify({ reason: "for my team" }));
    expect(asked.status).toBe(201);
    expect(await env.DB.prepare("SELECT status, reason FROM artifact_access_requests WHERE account_id = ?").bind(me.account_id).first()).toEqual({
      status: "pending",
      reason: "for my team",
    });
    // Asking for one is not asking for another.
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_access_requests").first()).toEqual({ n: 0 });

    const listed = await call("GET", "/admin/artifacts/requests?status=pending", ADMIN);
    expect(await listed.json()).toMatchObject([{ account_id: me.account_id, status: "pending", has_access: false }]);
    const granted = await call("PUT", `/admin/artifacts/requests/${me.account_id}/grant`, ADMIN, JSON.stringify({ by: "rik" }));
    expect(granted.status).toBe(200);
    expect(await granted.json()).toMatchObject({ status: "granted", has_flag: true, decided_by: "rik" });
    expect(await (await call("GET", "/artifacts/access", as(me.session))).json()).toMatchObject({ status: "granted" });
    expect(await env.DB.prepare("SELECT action FROM admin_log ORDER BY id DESC").first()).toEqual({ action: "artifacts.grant" });
    expect((await share(me.session)).status).toBe(201);

    const detail = await call("GET", `/admin/users/${me.account_id}`, ADMIN);
    expect(await detail.json()).toMatchObject({ artifacts_request: { status: "granted" } });
  });
});

describe("sharing an artifact", () => {
  it("needs a session and the flag", async () => {
    expect((await call("POST", "/artifacts/shares", {}, PAGE)).status).toBe(401);
    const me = await user(5002, "noflag");
    const res = await share(me.session);
    expect(res.status).toBe(403);
    expect(await res.json()).toEqual({ error: "access required" });
    expect((await env.ARTIFACTS!.list()).objects).toEqual([]);
  });

  it("refuses a blocked account", async () => {
    const me = await sharer(5003, "blocked");
    await call("PUT", `/admin/users/${me.account_id}/block`, ADMIN);
    const res = await share(me.session);
    expect(res.status).toBe(403);
    expect(await res.json()).toEqual({ error: "blocked" });
  });

  it("names the host ARTIFACTS_ORIGIN gives, as artifacts.arakun.ai in production", async () => {
    const me = await sharer(5014, "aimaker");
    const res = await worker.fetch(
      new Request(`https://teams.test/artifacts/shares?title=Hello`, { method: "POST", headers: { ...as(me.session), "Content-Type": "text/html" }, body: PAGE }),
      { ...env, ARTIFACTS_ORIGIN: "https://artifacts.arakun.ai/" },
      createExecutionContext(),
    );
    expect(res.status).toBe(201);
    const made = await res.json<Share>();
    expect(made.url).toBe(`https://artifacts.arakun.ai/${made.id}`);
  });

  it("stores the page under a random ID and answers with its link", async () => {
    const me = await sharer(5004, "maker");
    const before = nowSeconds();
    const res = await share(me.session, PAGE, "  Café\nplan  ");
    expect(res.status).toBe(201);
    const made = await res.json<Share>();
    expect(made.id).toMatch(SHARE_ID);
    expect(made).toEqual({ id: made.id, url: `${ORIGIN}/${made.id}`, title: "Café plan", size: PAGE.length, created_at: expect.any(Number) });
    expect(made.created_at).toBeGreaterThanOrEqual(before);

    const object = await env.ARTIFACTS!.get(made.id);
    expect(await object!.text()).toBe(PAGE);
    expect(object!.httpMetadata?.contentType).toBe("text/html; charset=utf-8");
    expect(decodeURIComponent(object!.customMetadata!["title"]!)).toBe("Café plan");
    expect(object!.customMetadata!["created_at"]).toBe(String(made.created_at));

    const second = await (await share(me.session)).json<Share>();
    expect(second.id).not.toBe(made.id);
  });

  it("refuses an empty page and one over the limit", async () => {
    const me = await sharer(5005, "maker");
    expect((await share(me.session, "")).status).toBe(400);
    const big = await share(me.session, new Uint8Array(MAX_PAGE + 1));
    expect(big.status).toBe(413);
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM artifact_shares").first()).toEqual({ n: 0 });
    expect((await env.ARTIFACTS!.list()).objects).toEqual([]);
  });

  it("stops at the most one account may share", async () => {
    const me = await sharer(5006, "maker");
    const rows = Array.from({ length: MAX_SHARES }, () =>
      env.DB.prepare("INSERT INTO artifact_shares (id, account_id, title, size, created_at) VALUES (?, ?, 'x', 1, 1)").bind(newShareId(), me.account_id),
    );
    await env.DB.batch(rows);
    const res = await share(me.session);
    expect(res.status).toBe(409);
    expect((await env.ARTIFACTS!.list()).objects).toEqual([]);
  });
});

describe("a share removed while its page uploads", () => {
  it("does not come back with the page: no row, no object", async () => {
    const me = await sharer(5020, "maker");
    const bucket = env.ARTIFACTS!;
    const put = bucket.put.bind(bucket);
    // As the account's phone would, between the row and the page.
    const spy = vi.spyOn(bucket, "put").mockImplementation((async (key: string, value: never, options: never) => {
      const listed = await (await call("GET", "/artifacts/shares", as(me.session))).json<{ shares: Share[] }>();
      expect(listed.shares.map((s) => s.id)).toEqual([key]);
      expect((await call("DELETE", `/artifacts/shares/${key}`, as(me.session))).status).toBe(204);
      return put(key, value, options);
    }) as never);
    const res = await share(me.session);
    expect(spy).toHaveBeenCalledTimes(1);
    spy.mockRestore();
    expect(res.status).toBe(409);
    expect(await res.json()).toEqual({ error: "the shared artifact was removed while it uploaded" });
    expect((await bucket.list()).objects).toEqual([]);
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM artifact_shares").first()).toEqual({ n: 0 });
  });
});

describe("an account's shared artifacts", () => {
  it("lists its own, newest first, and removes one", async () => {
    const me = await sharer(5007, "maker");
    const other = await sharer(5008, "other");
    const a = await (await share(me.session, PAGE, "A")).json<Share>();
    await env.DB.prepare("UPDATE artifact_shares SET created_at = created_at - 10 WHERE id = ?").bind(a.id).run();
    const b = await (await share(me.session, PAGE, "B")).json<Share>();
    const theirs = await (await share(other.session, PAGE, "C")).json<Share>();

    const listed = await call("GET", "/artifacts/shares", as(me.session));
    expect(listed.status).toBe(200);
    const body = await listed.json<{ shares: Share[]; limit: number }>();
    expect(body.limit).toBe(MAX_SHARES);
    expect(body.shares.map((s) => s.title)).toEqual(["B", "A"]);
    expect(body.shares[0]!.url).toBe(`${ORIGIN}/${b.id}`);

    // Another account's share is not there to remove.
    expect((await call("DELETE", `/artifacts/shares/${theirs.id}`, as(me.session))).status).toBe(404);
    expect((await call("DELETE", "/artifacts/shares/nope", as(me.session))).status).toBe(404);
    expect(await env.ARTIFACTS!.head(theirs.id)).not.toBeNull();

    expect((await call("DELETE", `/artifacts/shares/${a.id}`, as(me.session))).status).toBe(204);
    expect(await env.ARTIFACTS!.head(a.id)).toBeNull();
    expect(await env.DB.prepare("SELECT id FROM artifact_shares WHERE account_id = ?").bind(me.account_id).all()).toMatchObject({ results: [{ id: b.id }] });
  });

  it("can still be listed and removed after the flag is taken away", async () => {
    const me = await sharer(5009, "maker");
    const made = await (await share(me.session)).json<Share>();
    await call("DELETE", `/admin/users/${me.account_id}/flags/artifacts`, ADMIN);
    expect((await share(me.session)).status).toBe(403);
    expect((await (await call("GET", "/artifacts/shares", as(me.session))).json<{ shares: Share[] }>()).shares).toHaveLength(1);
    expect((await call("DELETE", `/artifacts/shares/${made.id}`, as(me.session))).status).toBe(204);
  });
});

describe("the operator's side", () => {
  it("lists every share with its account, and removes one with a log entry", async () => {
    const me = await sharer(5010, "maker");
    const other = await sharer(5011, "other");
    const mine = await (await share(me.session, PAGE, "Mine")).json<Share>();
    await share(other.session, PAGE, "Theirs");

    expect((await call("GET", "/admin/artifacts/shares")).status).toBe(401);
    const all = await (await call("GET", "/admin/artifacts/shares", ADMIN)).json<(Share & { account_id: number; login: string })[]>();
    expect(all.map((s) => s.login).sort()).toEqual(["maker", "other"]);
    const one = await (await call("GET", `/admin/artifacts/shares?account_id=${me.account_id}`, ADMIN)).json<Share[]>();
    expect(one).toMatchObject([{ id: mine.id, title: "Mine", account_id: me.account_id, url: `${ORIGIN}/${mine.id}` }]);
    expect((await call("GET", "/admin/artifacts/shares?account_id=x", ADMIN)).status).toBe(400);

    expect((await call("DELETE", `/admin/artifacts/shares/${mine.id}`, ADMIN)).status).toBe(204);
    expect(await env.ARTIFACTS!.head(mine.id)).toBeNull();
    expect((await call("DELETE", `/admin/artifacts/shares/${mine.id}`, ADMIN)).status).toBe(404);
    expect(await env.DB.prepare("SELECT action, account_id, detail FROM admin_log ORDER BY id DESC").first()).toEqual({
      action: "artifacts.share.remove",
      account_id: me.account_id,
      detail: JSON.stringify({ share_id: mine.id }),
    });
  });
});

describe("cleanTitle", () => {
  it("keeps one line of at most 200 characters, and names an empty one", () => {
    expect(cleanTitle(null)).toBe("Untitled");
    expect(cleanTitle(" \n ")).toBe("Untitled");
    expect(cleanTitle("a\tb\u0000c")).toBe("a b c");
    expect(Array.from(cleanTitle("é".repeat(300)))).toHaveLength(200);
  });
});
