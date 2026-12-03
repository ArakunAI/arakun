// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Requests for Teams. The code is the one cloud access uses
// (cloud_access.test.ts covers it in full); these check what differs: the
// table, the flag, the routes, and that a team gives access too.
import { createExecutionContext, env, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { CLOUD_TERMS } from "../src/access_requests";
import worker from "../src/index";
import { ADMIN, as, call, github, nowSeconds, signIn, signInByEmail, webhook } from "./helpers";

async function user(id: number, login: string) {
  github.profiles.set(id, { id, login, created_at: "2020-01-01T00:00:00Z", public_repos: 12, followers: 3, following: 4 });
  return signIn(id, login);
}

function ask(session: string, reason?: string): Promise<Response> {
  const headers = { ...as(session), "Content-Type": "application/json" };
  return call("POST", "/teams/access", headers, reason === undefined ? undefined : JSON.stringify({ reason }));
}

async function access(session: string): Promise<{ status: string }> {
  const res = await call("GET", "/teams/access", as(session));
  expect(res.status).toBe(200);
  return res.json();
}

function decide(id: number, decision: "grant" | "decline"): Promise<Response> {
  return call("PUT", `/admin/teams/requests/${id}/${decision}`, ADMIN, JSON.stringify({ by: "rik" }));
}

/// Makes a team owned by a flagged account and puts `accountId` in it.
async function joinTeam(accountId: number): Promise<void> {
  const owner = await signIn(3900, "owner");
  await call("PUT", `/admin/users/${owner.account_id}/flags/teams`, ADMIN);
  const res = await call("POST", "/teams", { ...as(owner.session), "Content-Type": "application/json" }, JSON.stringify({ name: "Arakun" }));
  expect(res.status).toBe(201);
  const { team_id } = await res.json<{ team_id: string }>();
  await env.DB.prepare("INSERT INTO members (team_id, account_id, role, joined_at) VALUES (?, ?, 'member', ?)").bind(team_id, accountId, nowSeconds()).run();
}

describe("asking for Teams", () => {
  it("is open to an account without Teams, and kept apart from cloud access", async () => {
    const me = await user(3001, "teamer");
    expect(await access(me.session)).toEqual({ status: "none", requested_at: null, decided_at: null, retry_at: null, github: true });

    const res = await ask(me.session, "for my team");
    expect(res.status).toBe(201);
    expect(await res.json()).toMatchObject({ status: "pending" });
    expect(await access(me.session)).toMatchObject({ status: "pending" });
    expect(await env.DB.prepare("SELECT reason, gh_login FROM teams_access_requests WHERE account_id = ?").bind(me.account_id).first()).toEqual({
      reason: "for my team",
      gh_login: "teamer",
    });
    // Asking for one is not asking for the other.
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_access_requests").first()).toEqual({ n: 0 });
    const cloud = await call("GET", "/cloud/access", as(me.session));
    expect(await cloud.json()).toMatchObject({ status: "none" });
  });

  it("needs a linked GitHub account", async () => {
    const em = await signInByEmail("teams@example.com");
    const res = await ask(em.session);
    expect(res.status).toBe(403);
    expect(await res.json()).toEqual({ error: "github required" });
  });

  it("is granted already for a team member, who need not ask", async () => {
    const me = await user(3002, "member");
    await joinTeam(me.account_id);
    expect(await access(me.session)).toMatchObject({ status: "granted" });
    const res = await ask(me.session);
    expect(res.status).toBe(409);
    expect(await res.json()).toMatchObject({ error: "already granted" });
  });
});

describe("the operator", () => {
  it("keeps no terms for Teams or artifact sharing, which have none", async () => {
    for (const table of ["teams_access_requests", "artifact_access_requests"]) {
      const cols = await env.DB.prepare(`SELECT name FROM pragma_table_info('${table}')`).all<{ name: string }>();
      expect(cols.results.map((c) => c.name)).not.toContain("terms_version");
    }
    const me = await user(3005, "termless");
    expect((await ask(me.session)).status).toBe(201);
    const list = await (await call("GET", "/admin/teams/requests", ADMIN)).json<{ terms: string | null }[]>();
    expect(list[0]!.terms).toBeNull();
  });

  it("lists Teams requests apart, and a grant sets the teams flag", async () => {
    const me = await user(3003, "granted");
    const other = await user(3004, "cloudy");
    expect((await ask(me.session)).status).toBe(201);
    expect((await call("POST", "/cloud/access", as(other.session), JSON.stringify({ terms: CLOUD_TERMS }))).status).toBe(201);

    const list = await call("GET", "/admin/teams/requests", ADMIN);
    expect(list.status).toBe(200);
    const rows = await list.json<{ account_id: number; status: string; has_flag: boolean; has_access: boolean }[]>();
    expect(rows.map((r) => [r.account_id, r.status, r.has_flag, r.has_access])).toEqual([[me.account_id, "pending", false, false]]);

    const granted = await decide(me.account_id, "grant");
    expect(granted.status).toBe(200);
    expect(await granted.json()).toMatchObject({ status: "granted", decided_by: "rik", has_flag: true, has_access: true });
    expect(await env.DB.prepare("SELECT flag FROM user_flags WHERE account_id = ?").bind(me.account_id).all()).toMatchObject({ results: [{ flag: "teams" }] });
    expect(await access(me.session)).toMatchObject({ status: "granted" });
    // The account can use Teams now.
    expect((await call("GET", "/teams", as(me.session))).status).toBe(200);

    const log = await call("GET", `/admin/log?account_id=${me.account_id}`, ADMIN);
    expect((await log.json<{ entries: { action: string }[] }>()).entries.map((e) => e.action)).toEqual(["teams.grant"]);
    // The cloud request is untouched.
    expect(await env.DB.prepare("SELECT status FROM cloud_access_requests WHERE account_id = ?").bind(other.account_id).first()).toEqual({ status: "pending" });
  });

  it("declines, and shows the request in the account's detail", async () => {
    const me = await user(3005, "declined");
    expect((await ask(me.session)).status).toBe(201);
    expect(await (await decide(me.account_id, "decline")).json()).toMatchObject({ status: "declined", retry_at: expect.any(Number) });
    expect(await access(me.session)).toMatchObject({ status: "declined" });
    expect((await ask(me.session)).status).toBe(409);

    const detail = await (await call("GET", `/admin/users/${me.account_id}`, ADMIN)).json<{ cloud_request: unknown; teams_request: { status: string } }>();
    expect(detail.cloud_request).toBeNull();
    expect(detail.teams_request).toMatchObject({ status: "declined" });
  });

  it("is told of a new request on the webhook, as Teams access", async () => {
    const me = await user(3006, "hooked");
    const ctx = createExecutionContext();
    const req = new Request("https://teams.test/teams/access", { method: "POST", headers: as(me.session) });
    const res = await worker.fetch(req, { ...env, CLOUD_REQUESTS_WEBHOOK: webhook.url }, ctx);
    await waitOnExecutionContext(ctx);
    expect(res.status).toBe(201);
    expect(webhook.bodies).toHaveLength(1);
    expect(JSON.parse(webhook.bodies[0]!).content).toContain(`New Teams access request from \`hooked\` (account ${me.account_id})`);
  });
});
