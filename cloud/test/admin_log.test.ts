// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, env, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { staffMessage } from "../src/admin_log";
import worker from "../src/index";
import { ADMIN, call, webhook } from "./helpers";

const OP = { ...ADMIN, "X-Arakun-Operator-Id": "1001", "X-Arakun-Operator-Login": "octocat" };

interface Entry {
  id: number;
  at: number;
  operator_id: number | null;
  operator_login: string | null;
  action: string;
  account_id: number | null;
  login: string | null;
  detail: Record<string, unknown> | null;
}
interface Page {
  entries: Entry[];
  next: number | null;
}

async function log(query = ""): Promise<Page> {
  const res = await call("GET", `/admin/log${query}`, ADMIN);
  expect(res.status).toBe(200);
  return res.json();
}

/// The account of GitHub user 2002, made before it signs in, as an operator would.
async function account(headers: Record<string, string> = ADMIN): Promise<number> {
  const res = await call("PUT", "/admin/github/2002", headers);
  expect(res.status).toBe(200);
  return ((await res.json()) as { account_id: number }).account_id;
}

async function ask(id: number, status = "pending"): Promise<void> {
  await env.DB.prepare("INSERT OR IGNORE INTO accounts (id, login, created_at, last_seen_at) VALUES (?1, 'two', 1, 0)").bind(id).run();
  await env.DB.prepare(
    `INSERT INTO cloud_access_requests (account_id, status, requested_at, decided_at, gh_login) VALUES (?1, ?2, 1, ?3, 'two')
     ON CONFLICT (account_id) DO UPDATE SET status = excluded.status, decided_at = excluded.decided_at`,
  )
    .bind(id, status, status === "pending" ? null : 2)
    .run();
}

describe("the admin log", () => {
  it("records each change with the operator", async () => {
    const id = await account(OP);
    const base = `/admin/users/${id}`;
    expect((await call("PUT", `${base}/flags/teams`, OP)).status).toBe(200);
    expect((await call("DELETE", `${base}/flags/teams`, OP)).status).toBe(200);
    expect((await call("DELETE", `${base}/sessions`, OP)).status).toBe(200);
    expect((await call("PUT", `${base}/block`, OP, JSON.stringify({ reason: "spam" }))).status).toBe(204);
    expect((await call("DELETE", `${base}/block`, OP)).status).toBe(204);
    expect((await call("PUT", `${base}/plan`, OP, JSON.stringify({ plan: "pro" }))).status).toBe(204);
    const made = await call("POST", "/admin/notices", OP, JSON.stringify({ account_id: id, text: "hello" }));
    const { id: noticeId } = (await made.json()) as { id: string };
    expect((await call("DELETE", `/admin/notices/${noticeId}`, OP)).status).toBe(204);
    await ask(id);
    expect((await call("PUT", `/admin/cloud/requests/${id}/grant`, OP)).status).toBe(200);
    await ask(id);
    expect((await call("PUT", `/admin/cloud/requests/${id}/decline`, OP)).status).toBe(200);

    const { entries, next } = await log();
    expect(next).toBeNull();
    expect(entries.map((e) => e.action)).toEqual([
      "cloud.decline",
      "cloud.grant",
      "notice.delete",
      "notice.create",
      "plan.set",
      "unblock",
      "block",
      "sessions.close",
      "flag.revoke",
      "flag.grant",
      "account.create",
    ]);
    for (const e of entries) {
      expect(e.operator_id).toBe(1001);
      expect(e.operator_login).toBe("octocat");
      expect(e.account_id).toBe(id);
      // PUT /admin/github made the account before it signed in, so it has no login yet.
      expect(e.login).toBe("");
      expect(e.at).toBeGreaterThan(0);
    }
    const detail = Object.fromEntries(entries.map((e) => [e.action, e.detail]));
    expect(detail).toEqual({
      "account.create": { github_id: 2002 },
      "flag.grant": { flag: "teams" },
      "flag.revoke": { flag: "teams" },
      "sessions.close": { closed: 0 },
      block: { reason: "spam" },
      unblock: null,
      "plan.set": { plan: "pro" },
      "notice.create": { notice_id: noticeId },
      "notice.delete": { notice_id: noticeId },
      "cloud.grant": null,
      "cloud.decline": null,
    });
  });

  it("records a call without operator headers with a null operator", async () => {
    const id = await account();
    await call("PUT", `/admin/users/${id}/flags/teams`, ADMIN);
    const { entries } = await log();
    expect(entries).toHaveLength(2);
    expect(entries[0]).toMatchObject({ operator_id: null, operator_login: null, action: "flag.grant" });
    expect(entries[1]).toMatchObject({ operator_id: null, operator_login: null, action: "account.create" });
  });

  it("does not take one operator header without the other", async () => {
    const cases = [
      { ...ADMIN, "X-Arakun-Operator-Id": "1001" },
      { ...ADMIN, "X-Arakun-Operator-Login": "octocat" },
      { ...ADMIN, "X-Arakun-Operator-Id": "abc", "X-Arakun-Operator-Login": "octocat" },
    ];
    const id = await account();
    for (const headers of cases) await call("PUT", `/admin/users/${id}/flags/teams`, headers);
    const { entries } = await log();
    expect(entries).toHaveLength(4);
    for (const e of entries) expect([e.operator_id, e.operator_login]).toEqual([null, null]);
  });

  it("names an operator by their Cloudflare Access email", async () => {
    const id = await account();
    await call("PUT", `/admin/users/${id}/flags/teams`, { ...ADMIN, "X-Arakun-Operator-Email": "ops@example.com" });
    await call("PUT", `/admin/users/${id}/flags/beta`, { ...ADMIN, "X-Arakun-Operator-Email": "not an email" });
    const { entries } = await log();
    expect(entries[1]).toMatchObject({ operator_id: null, operator_login: "ops@example.com", action: "flag.grant" });
    expect(entries[0]).toMatchObject({ operator_id: null, operator_login: null, action: "flag.grant" });
  });

  it("records nothing for a refused change", async () => {
    await ask(2002, "granted");
    expect((await call("PUT", "/admin/cloud/requests/2002/decline", OP)).status).toBe(409);
    expect((await call("PUT", "/admin/users/2002/plan", OP, JSON.stringify({ plan: "Bad Plan" }))).status).toBe(400);
    expect((await call("DELETE", "/admin/notices/nope", OP)).status).toBe(404);
    expect((await log()).entries).toEqual([]);
  });

  it("a second grant records nothing new", async () => {
    await ask(2002);
    expect((await call("PUT", "/admin/cloud/requests/2002/grant", OP)).status).toBe(200);
    expect((await call("PUT", "/admin/cloud/requests/2002/grant", OP)).status).toBe(200);
    expect((await log()).entries.filter((e) => e.action === "cloud.grant")).toHaveLength(1);
  });

  it("records a grant that only restores the flag", async () => {
    await ask(2002);
    await call("PUT", "/admin/cloud/requests/2002/grant", OP);
    expect((await call("DELETE", "/admin/users/2002/flags/cloud", OP)).status).toBe(200);
    expect((await call("PUT", "/admin/cloud/requests/2002/grant", OP)).status).toBe(200);
    expect((await log()).entries.filter((e) => e.action === "cloud.grant")).toHaveLength(2);
  });

  it("records a notice for everyone with no account", async () => {
    await call("POST", "/admin/notices", OP, JSON.stringify({ text: "hello" }));
    expect((await log()).entries[0]).toMatchObject({ action: "notice.create", account_id: null });
  });

  it("counts the sessions it closed", async () => {
    const now = Math.floor(Date.now() / 1000);
    await env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (2002, 'two', 1, 0)").run();
    await env.DB.batch(
      ["a", "b"].map((id) =>
        env.DB.prepare("INSERT INTO sessions (token_hash, account_id, created_at, expires_at, last_used_at) VALUES (?, 2002, ?, ?, ?)").bind(id, now, now + 1000, now),
      ),
    );
    await call("DELETE", "/admin/users/2002/sessions", OP);
    expect((await log()).entries[0]).toMatchObject({ action: "sessions.close", detail: { closed: 2 } });
  });

  it("filters by account and pages", async () => {
    const rows = Array.from({ length: 60 }, (_, i) => env.DB.prepare("INSERT INTO admin_log (at, action, account_id) VALUES (?, 'plan.set', ?)").bind(i + 1, i < 5 ? 2002 : 3003));
    await env.DB.batch(rows);
    const first = await log();
    expect(first.entries).toHaveLength(50);
    expect(first.next).toBe(first.entries[49]!.id);
    const rest = await log(`?before=${first.next}`);
    expect(rest.entries).toHaveLength(10);
    expect(rest.next).toBeNull();
    const mine = await log("?account_id=2002");
    expect(mine.entries).toHaveLength(5);
    expect(mine.entries.every((e) => e.account_id === 2002)).toBe(true);
    expect((await log("?limit=10")).entries).toHaveLength(10);
    expect((await call("GET", "/admin/log?limit=101", ADMIN)).status).toBe(400);
    expect((await call("GET", "/admin/log?before=x", ADMIN)).status).toBe(400);
    expect((await call("GET", "/admin/log?account_id=x", ADMIN)).status).toBe(400);
  });

  it("records account.create once, when PUT /admin/github makes the account", async () => {
    const first = await call("PUT", "/admin/github/2002", OP);
    const made = (await first.json()) as { account_id: number; github_id: number; created: boolean };
    expect(made).toMatchObject({ github_id: 2002, created: true });
    const second = await call("PUT", "/admin/github/2002", OP);
    expect(await second.json()).toEqual({ account_id: made.account_id, github_id: 2002, created: false });
    const { entries } = await log();
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      operator_id: 1001,
      operator_login: "octocat",
      action: "account.create",
      account_id: made.account_id,
      detail: { github_id: 2002 },
    });
  });

  it("needs the secret", async () => {
    const res = await call("GET", "/admin/log", { "X-Arakun-Operator-Id": "1001", "X-Arakun-Operator-Login": "octocat" });
    expect(res.status).toBe(401);
  });

  it("has no route that changes it", async () => {
    expect((await call("DELETE", "/admin/log", ADMIN)).status).toBe(404);
    expect((await call("PUT", "/admin/log/1", ADMIN)).status).toBe(404);
  });
});

describe("the staff webhook", () => {
  async function callWith(method: string, path: string, body: string | undefined, extra: Partial<Cloudflare.Env>): Promise<Response> {
    const ctx = createExecutionContext();
    const req = new Request(`https://teams.test${path}`, { method, headers: OP, body });
    const res = await worker.fetch(req, { ...env, ...extra }, ctx);
    await waitOnExecutionContext(ctx);
    return res;
  }

  async function named(id: number, login: string): Promise<void> {
    await env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (?1, ?2, 1, 0)").bind(id, login).run();
  }

  it("hears of each change, with no mentions and no free text", async () => {
    await named(2101, "hooked");
    const hook = { STAFF_WEBHOOK: webhook.url };
    expect((await callWith("PUT", "/admin/users/2101/flags/teams", undefined, hook)).status).toBe(200);
    expect((await callWith("PUT", "/admin/users/2101/block", JSON.stringify({ reason: "@everyone spam" }), hook)).status).toBe(204);
    expect((await callWith("POST", "/admin/notices", JSON.stringify({ text: "@here hello" }), hook)).status).toBe(200);

    const sent = webhook.bodies.map((b) => JSON.parse(b) as { content: string; allowed_mentions: unknown });
    expect(sent.map((s) => s.content)).toEqual([
      "**octocat** granted the `teams` flag to `hooked` (account 2101)",
      "**octocat** blocked `hooked` (account 2101) (the reason is in the admin panel)",
      "**octocat** sent a notice to everyone",
    ]);
    for (const s of sent) expect(s.allowed_mentions).toEqual({ parse: [] });
  });

  it("never names an account by its email address", async () => {
    await named(2104, "someone@example.com");
    expect((await callWith("DELETE", "/admin/users/2104/block", undefined, { STAFF_WEBHOOK: webhook.url })).status).toBe(204);
    expect(webhook.bodies.map((b) => (JSON.parse(b) as { content: string }).content)).toEqual(["**octocat** unblocked account 2104"]);
  });

  it("still makes the change when the webhook is down", async () => {
    await named(2102, "down");
    webhook.outage = 500;
    expect((await callWith("PUT", "/admin/users/2102/plan", JSON.stringify({ plan: "pro" }), { STAFF_WEBHOOK: webhook.url })).status).toBe(204);
    webhook.outage = "throw";
    expect((await callWith("DELETE", "/admin/users/2102/block", undefined, { STAFF_WEBHOOK: webhook.url })).status).toBe(204);
    expect(webhook.bodies).toHaveLength(2);
    const { entries } = await log("?account_id=2102");
    expect(entries.map((e) => e.action)).toEqual(["unblock", "plan.set"]);
  });

  it("is not called when unset", async () => {
    await named(2103, "quiet");
    expect((await callWith("PUT", "/admin/users/2103/flags/teams", undefined, { STAFF_WEBHOOK: undefined })).status).toBe(200);
    expect(webhook.bodies).toHaveLength(0);
  });

  it("names each action and leaves out what it cannot vouch for", () => {
    const op = { id: 1001, login: "octocat" };
    const anon = { id: null, login: null };
    expect(staffMessage(anon, "unblock", 7, null, {})).toBe("Someone with the admin secret unblocked account 7");
    expect(staffMessage(op, "account.create", 7, null, { github_id: 2002 })).toBe("**octocat** made an account for GitHub ID 2002");
    expect(staffMessage(op, "flag.revoke", 7, "", { flag: "cloud" })).toBe("**octocat** took the `cloud` flag from account 7");
    expect(staffMessage(op, "plan.set", 7, "two", { plan: "`@everyone`" })).toBe("**octocat** put `two` (account 7) on the ? plan");
    expect(staffMessage(op, "sessions.close", 7, "two", { closed: 3 })).toContain("out everywhere (3 sessions)");
    expect(staffMessage(op, "block", 7, "two", { reason: null })).toBe("**octocat** blocked `two` (account 7)");
    expect(staffMessage(op, "notice.delete", null, null, { notice_id: "ab" })).toBe("**octocat** took back a notice to everyone");
    expect(staffMessage(op, "teams.grant", 7, "two", {})).toBe("**octocat** granted Teams access to `two` (account 7)");
    expect(staffMessage(op, "artifacts.decline", 7, "two", {})).toBe("**octocat** declined the artifact sharing request of `two` (account 7)");
    expect(staffMessage(op, "cloud.machine.sleep", 7, "two", { label: "abcdefghijklmnop" })).toBe(
      "**octocat** put the cloud machine `abcdefghijklmnop` of `two` (account 7) to sleep",
    );
    expect(staffMessage(op, "cloud.stop_all", null, null, { reason: "<@123> look", machines: 4 })).toBe(
      "**octocat** stopped every cloud machine (4 stopped) (the reason is in the admin panel)",
    );
    expect(staffMessage(op, "operator.totp.reset", null, null, { github_id: 2002 })).toBe("**octocat** reset the sign-in code of GitHub ID 2002");
    expect(staffMessage(op, "operator.totp.add", 7, "two", { github_id: 2002 })).toBe("**octocat** set up a sign-in code for `two` (account 7)");
    expect(staffMessage(op, "beta.admit", 7, "two", { platform: "ios" })).toBe("**octocat** admitted `two` (account 7) to the iOS beta");
    expect(staffMessage(op, "widget.pull", null, null, { id: "me/clock", version: "0.4.1", reason: "bad" })).toBe(
      "**octocat** pulled the widget `me/clock` `0.4.1` (the reason is in the admin panel)",
    );
    expect(staffMessage(op, "widget.unpull", null, null, { id: "https://evil", version: null, reason: null })).toBe("**octocat** put the widget ? back");
  });

  it("names an operator signed in with Access without their email address", () => {
    expect(staffMessage({ id: null, login: "rik.v@arakun.dev" }, "unblock", 7, null, {})).toBe("**rik.v** unblocked account 7");
    expect(staffMessage({ id: null, login: "a*b<@1>@arakun.dev" }, "unblock", 7, null, {})).toBe("**an operator** unblocked account 7");
  });
});
