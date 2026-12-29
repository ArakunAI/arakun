// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Deleting an account and exporting what the server holds about it.
import {
  createExecutionContext,
  env,
  runInDurableObject,
  waitOnExecutionContext,
} from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { CLOUD_FLAG } from "../src/access_requests";
import { deleteAccount } from "../src/account";
import { newShareId } from "../src/artifact_shares";
import worker from "../src/index";
import { hex, sha256 } from "../src/util";
import {
  api,
  envelope,
  expectJson,
  join,
  makeDevice,
  register,
  team,
  user,
} from "./clients";
import { ADMIN, as, call, signIn, signInByEmail } from "./helpers";

function deleteMe(
  session: string,
  confirm: unknown,
  headers: Record<string, string> = {},
): Promise<Response> {
  return call(
    "DELETE",
    "/me",
    { ...as(session), "Content-Type": "application/json", ...headers },
    JSON.stringify({ confirm }),
  );
}

async function count(
  table: string,
  where: string,
  ...binds: unknown[]
): Promise<number> {
  const row = await env.DB.prepare(
    `SELECT COUNT(*) AS n FROM ${table} WHERE ${where}`,
  )
    .bind(...binds)
    .first<{ n: number }>();
  return row?.n ?? 0;
}

/// A call to the Worker with the session cache on, so a session deleted in D1
/// still lets the request in, as one already on its way when it went would.
async function callCached(
  method: string,
  path: string,
  headers: Record<string, string>,
  body?: BodyInit,
): Promise<Response> {
  const ctx = createExecutionContext();
  const res = await worker.fetch(
    new Request(`https://teams.test${path}`, { method, headers, body }),
    { ...env, SESSION_CACHE_SECONDS: "60" },
    ctx,
  );
  await waitOnExecutionContext(ctx);
  return res;
}

/// The parts of GET /me/export these tests read.
interface Export {
  account: { id: number; login: string } | null;
  flags: string[];
  sign_in_methods: { provider: string; name: string; linked_at: number }[];
  sessions: { id: string; name: string; kind: string }[];
  operator_changes: { at: number; action: string; detail: unknown }[];
}

/// A binding the test Worker always has.
function bound<T>(binding: T | undefined): T {
  if (!binding) throw new Error("the test Worker lacks a binding");
  return binding;
}

/// The database, with `meanwhile` run once after its first batch: between the
/// first read of what the account has and the batch that deletes its rows.
function afterFirstBatch(meanwhile: () => Promise<void>): {
  db: D1Database;
  ran: () => boolean;
} {
  let ran = false;
  const db = new Proxy(env.DB, {
    get(target, key) {
      if (key !== "batch") {
        const value: unknown = Reflect.get(target, key);
        return typeof value === "function" ? value.bind(target) : value;
      }
      return async (statements: D1PreparedStatement[]) => {
        const results = await target.batch(statements);
        if (!ran) {
          ran = true;
          await meanwhile();
        }
        return results;
      };
    },
  });
  return { db, ran: () => ran };
}

describe("exporting an account", () => {
  it("answers what the server holds, without secrets", async () => {
    const me = await signIn(7001, "octocat", undefined, {
      name: "Laptop",
      kind: "app",
    });
    await call("PUT", `/admin/users/${me.account_id}/flags/teams`, ADMIN);
    const res = await call("GET", "/me/export", as(me.session));
    expect(res.status).toBe(200);
    expect(res.headers.get("Content-Disposition")).toBe(
      `attachment; filename="arakun-account-${me.account_id}.json"`,
    );
    const body = await res.json<Export>();
    expect(body.account).toMatchObject({ id: me.account_id, login: "octocat" });
    expect(body.flags).toEqual(["teams"]);
    expect(body.sign_in_methods).toEqual([
      { provider: "github", name: "octocat", linked_at: expect.any(Number) },
    ]);
    expect(body.sessions).toEqual([
      expect.objectContaining({
        id: me.session_id,
        name: "Laptop",
        kind: "app",
      }),
    ]);
    expect(body.operator_changes).toEqual([
      {
        at: expect.any(Number),
        action: "flag.grant",
        detail: { flag: "teams" },
      },
    ]);
    const text = JSON.stringify(body);
    expect(text).not.toContain(me.session);
    expect(text).not.toContain("token_hash");
  });

  it("has the access request as stored, and links to the shared pages", async () => {
    const me = await signIn(7010, "asker");
    await env.DB.prepare(
      `INSERT INTO cloud_access_requests (account_id, status, requested_at, gh_login, gh_created_at, gh_public_repos, gh_followers, gh_following, terms_version)
       VALUES (?, 'pending', 1, 'asker', 2, 3, 4, 5, '2026-01')`,
    )
      .bind(me.account_id)
      .run();
    await env.DB.prepare("INSERT INTO cloud_github (account_id, installation_id) VALUES (?, 77)").bind(me.account_id).run();
    await call("PUT", `/admin/users/${me.account_id}/flags/artifacts`, ADMIN);
    const shared = await call(
      "POST",
      "/artifacts/shares?title=Hello",
      { ...as(me.session), "Content-Type": "text/html" },
      "<h1>Hello</h1>",
    );
    const { url } = await shared.json<{ url: string }>();
    const body = await (
      await call("GET", "/me/export", as(me.session))
    ).json<{
      access_requests: { cloud: unknown };
      cloud_github: unknown;
      shared_artifacts: { url: string }[];
    }>();
    expect(body.access_requests.cloud).toMatchObject({
      gh_created_at: 2,
      gh_public_repos: 3,
      gh_followers: 4,
      gh_following: 5,
      terms_version: "2026-01",
    });
    expect(body.cloud_github).toEqual({ installation_id: 77 });
    expect(body.shared_artifacts.map((s) => s.url)).toEqual([url]);
  });

  it("needs a session", async () => {
    expect((await call("GET", "/me/export")).status).toBe(401);
  });
});

describe("deleting an account", () => {
  it("needs the login typed to confirm", async () => {
    const me = await signIn(7002, "octocat");
    expect((await call("DELETE", "/me", as(me.session))).status).toBe(400);
    expect((await deleteMe(me.session, "someone-else")).status).toBe(400);
    expect(await count("accounts", "id = ?", me.account_id)).toBe(1);
  });

  it("removes the account and its sessions at once, and a sign-in later starts afresh", async () => {
    const me = await signIn(7003, "octocat");
    await call("PUT", `/admin/users/${me.account_id}/flags/teams`, ADMIN);
    const res = await deleteMe(me.session, " OctoCat ");
    expect(res.status).toBe(204);
    expect(res.headers.get("Set-Cookie")).toContain("Max-Age=0");
    expect(await count("accounts", "id = ?", me.account_id)).toBe(0);
    expect(await count("identities", "account_id = ?", me.account_id)).toBe(0);
    expect(await count("user_flags", "account_id = ?", me.account_id)).toBe(0);
    expect((await call("GET", "/me", as(me.session))).status).toBe(401);

    const again = await signIn(7003, "octocat");
    expect(again.flags).toEqual([]);
  });

  it("takes an address for an account without GitHub", async () => {
    const me = await signInByEmail("ada@example.com");
    expect((await deleteMe(me.session, "ADA@example.com")).status).toBe(204);
    expect(await count("accounts", "id = ?", me.account_id)).toBe(0);
    expect(
      await count("sign_in_changes", "account_id = ?", me.account_id),
    ).toBe(0);
  });

  it("deletes a team where the account is the only member", async () => {
    const setup = await team();
    const res = await deleteMe(
      setup.owner.user.session,
      setup.owner.user.login,
    );
    expect(res.status).toBe(204);
    expect(await count("teams", "team_id = ?", setup.teamId)).toBe(0);
    expect(await count("channels", "team_id = ?", setup.teamId)).toBe(0);
    expect(await count("devices", "account_id = ?", setup.owner.user.id)).toBe(
      0,
    );
    // The channel's object kept nothing: not even its tables.
    const channel = env.CHANNEL.get(
      env.CHANNEL.idFromName(`${setup.teamId}/${setup.channelId}`),
    );
    expect(
      await runInDurableObject(channel, (_, state) =>
        state.storage.sql
          .exec("SELECT name FROM sqlite_master WHERE type = 'table'")
          .toArray(),
      ),
    ).toEqual([]);
  });

  it("is refused while a team has other members, and names the team", async () => {
    const setup = await team();
    const member = await join(setup);
    for (const who of [setup.owner.user, member.user]) {
      const res = await deleteMe(who.session, who.login);
      expect(res.status).toBe(409);
      const body = await res.json<{ teams: unknown[] }>();
      expect(body.teams).toEqual([
        {
          team_id: setup.teamId,
          name: "Arakun",
          role: who === member.user ? "member" : "owner",
          members: 2,
        },
      ]);
    }
    expect(
      await count(
        "accounts",
        "id IN (?, ?)",
        setup.owner.user.id,
        member.user.id,
      ),
    ).toBe(2);
    expect(await count("members", "team_id = ?", setup.teamId)).toBe(2);
  });

  it("goes once the account left, and the team it made names its owner now", async () => {
    const setup = await team();
    const member = await join(setup);
    await expectJson(
      api(
        setup.owner.user,
        "PUT",
        `/teams/${setup.teamId}/members/${member.user.id}`,
        { body: { role: "owner" } },
      ),
      200,
    );
    await expectJson(
      api(
        setup.owner.user,
        "DELETE",
        `/teams/${setup.teamId}/members/${setup.owner.user.id}`,
      ),
      200,
    );
    expect(
      (await deleteMe(setup.owner.user.session, setup.owner.user.login)).status,
    ).toBe(204);
    expect(
      await env.DB.prepare("SELECT created_by FROM teams WHERE team_id = ?")
        .bind(setup.teamId)
        .first(),
    ).toEqual({ created_by: member.user.id });
    expect(await count("members", "team_id = ?", setup.teamId)).toBe(1);
  });

  it("removes the account's shared artifacts with their pages", async () => {
    const me = await signIn(7004, "maker");
    await call("PUT", `/admin/users/${me.account_id}/flags/artifacts`, ADMIN);
    const shared = await call(
      "POST",
      "/artifacts/shares?title=Hello",
      { ...as(me.session), "Content-Type": "text/html" },
      "<h1>Hello</h1>",
    );
    expect(shared.status).toBe(201);
    const { id } = await shared.json<{ id: string }>();
    expect((await deleteMe(me.session, "maker")).status).toBe(204);
    expect(await count("artifact_shares", "id = ?", id)).toBe(0);
    expect(await bound(env.ARTIFACTS).get(id)).toBeNull();
  });

  it("takes no share uploaded once the delete started", async () => {
    const me = await signIn(7011, "racer");
    await call("PUT", `/admin/users/${me.account_id}/flags/artifacts`, ADMIN);
    const upload = () =>
      callCached(
        "POST",
        "/artifacts/shares?title=Late",
        { ...as(me.session), "Content-Type": "text/html" },
        "<h1>Late</h1>",
      );
    // Puts the session in the cache.
    const first = await upload();
    expect(first.status).toBe(201);
    const { id } = await first.json<{ id: string }>();
    const { db, ran } = afterFirstBatch(async () => {
      expect((await upload()).status).toBe(401);
    });
    expect(await deleteAccount({ ...env, DB: db }, me.account_id)).toBe(
      "deleted",
    );
    expect(ran()).toBe(true);
    expect(
      await count("artifact_shares", "account_id = ?", me.account_id),
    ).toBe(0);
    expect(await bound(env.ARTIFACTS).get(id)).toBeNull();
  });

  it("removes the account's cloud environments", async () => {
    const me = await signIn(7007, "cloudy");
    await call(
      "PUT",
      `/admin/users/${me.account_id}/flags/${CLOUD_FLAG}`,
      ADMIN,
    );
    const made = await call("POST", "/cloud/machines", {
      ...as(me.session),
      "Content-Type": "application/json",
    });
    expect(made.status).toBe(201);
    const { label } = await made.json<{ label: string }>();
    expect((await deleteMe(me.session, "cloudy")).status).toBe(204);
    expect(await count("cloud_machines", "label = ?", label)).toBe(0);
    const machines = bound(env.CLOUD_MACHINE);
    expect(await machines.get(machines.idFromName(label)).state()).toBeNull();
  });

  it("makes no cloud environment once the delete started", async () => {
    const me = await signIn(7012, "cloudracer");
    await call(
      "PUT",
      `/admin/users/${me.account_id}/flags/${CLOUD_FLAG}`,
      ADMIN,
    );
    const make = () =>
      callCached("POST", "/cloud/machines", {
        ...as(me.session),
        "Content-Type": "application/json",
      });
    // Puts the session in the cache.
    const first = await make();
    expect(first.status).toBe(201);
    const { label } = await first.json<{ label: string }>();
    const { db, ran } = afterFirstBatch(async () => {
      expect((await make()).status).toBe(401);
    });
    expect(await deleteAccount({ ...env, DB: db }, me.account_id)).toBe(
      "deleted",
    );
    expect(ran()).toBe(true);
    expect(await count("cloud_machines", "account_id = ?", me.account_id)).toBe(
      0,
    );
    const machines = bound(env.CLOUD_MACHINE);
    expect(await machines.get(machines.idFromName(label)).state()).toBeNull();
  });

  it("lets nobody into a team where the account is alone once the delete started", async () => {
    const setup = await team();
    const m = {
      user: await user(7014, "joiner", false),
      device: await makeDevice(),
    };
    await expectJson(
      api(setup.owner.user, "POST", `/teams/${setup.teamId}/invites`, {
        body: { github_login: m.user.login },
      }),
      201,
    );
    await expectJson(register(m.user, m.device), 201);
    const [inv] = await expectJson<{ invite_id: string }[]>(
      api(m.user, "GET", "/invites"),
      200,
    );
    await expectJson(
      api(m.user, "POST", `/invites/${inv!.invite_id}/accept`, {
        device: m.device,
      }),
      200,
    );
    const pending = await expectJson<
      { github_id: number; request_id: string }[]
    >(api(setup.owner.user, "GET", `/teams/${setup.teamId}/pending`), 200);
    const request_id = pending.find(
      (p) => p.github_id === m.user.id,
    )!.request_id;
    const envelopes = await Promise.all(
      [...setup.keys.keys()].map((e) =>
        envelope(
          setup.teamId,
          e,
          setup.keys.get(e)!,
          m.device,
          setup.owner.device,
        ),
      ),
    );
    const { db, ran } = afterFirstBatch(async () => {
      const approved = await api(
        setup.owner.user,
        "POST",
        `/teams/${setup.teamId}/pending/${m.user.id}/approve`,
        { device: setup.owner.device, body: { request_id, envelopes } },
      );
      expect(approved.status).not.toBe(200);
    });
    expect(await deleteAccount({ ...env, DB: db }, setup.owner.user.id)).toBe(
      "deleted",
    );
    expect(ran()).toBe(true);
    expect(await count("teams", "team_id = ?", setup.teamId)).toBe(0);
    expect(await count("members", "account_id = ?", m.user.id)).toBe(0);
  });

  it("stops for a session signed out or an account blocked before it starts", async () => {
    const me = await signIn(7015, "quitter");
    const hash = hex(await sha256(me.session));
    await env.DB.prepare("UPDATE accounts SET blocked_at = 1 WHERE id = ?")
      .bind(me.account_id)
      .run();
    expect(await deleteAccount(env, me.account_id, { session: hash })).toBe(
      "stopped",
    );
    expect(await count("sessions", "token_hash = ?", hash)).toBe(1);
    await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ?")
      .bind(hash)
      .run();
    await env.DB.prepare("UPDATE accounts SET blocked_at = NULL WHERE id = ?")
      .bind(me.account_id)
      .run();
    expect(await deleteAccount(env, me.account_id, { session: hash })).toBe(
      "stopped",
    );
    expect(await count("accounts", "id = ?", me.account_id)).toBe(1);
  });

  it("is refused to a blocked account", async () => {
    const me = await signIn(7005, "octocat");
    await call("PUT", `/admin/users/${me.account_id}/block`, ADMIN);
    expect((await deleteMe(me.session, "octocat")).status).toBe(403);
    expect(await count("accounts", "id = ?", me.account_id)).toBe(1);
  });
});

describe("the operator deleting an account", () => {
  it("deletes it and writes the log", async () => {
    const me = await signIn(7006, "octocat");
    expect(
      (await call("DELETE", `/admin/users/${me.account_id}`, ADMIN)).status,
    ).toBe(204);
    expect(await count("accounts", "id = ?", me.account_id)).toBe(0);
    expect(
      await count(
        "admin_log",
        "action = 'account.delete' AND account_id = ?",
        me.account_id,
      ),
    ).toBe(1);
    expect(
      (await call("DELETE", `/admin/users/${me.account_id}`, ADMIN)).status,
    ).toBe(404);
  });

  it("writes no log for an account its owner deleted first", async () => {
    const me = await signIn(7013, "octocat");
    expect(await deleteAccount(env, me.account_id)).toBe("deleted");
    expect(
      await deleteAccount(env, me.account_id, {
        op: { id: null, login: null },
      }),
    ).toBe("gone");
    expect(
      await count(
        "admin_log",
        "action = 'account.delete' AND account_id = ?",
        me.account_id,
      ),
    ).toBe(0);
  });

  it("is refused for an account in a team with others", async () => {
    const setup = await team();
    await join(setup);
    const res = await call(
      "DELETE",
      `/admin/users/${setup.owner.user.id}`,
      ADMIN,
    );
    expect(res.status).toBe(409);
    expect(await count("admin_log", "action = 'account.delete'")).toBe(0);
  });
});
