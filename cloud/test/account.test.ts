// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Deleting an account and exporting what the server holds about it.
import { env, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { CLOUD_FLAG } from "../src/access_requests";
import { deleteAccount } from "../src/account";
import { newShareId } from "../src/artifact_shares";
import { api, expectJson, join, team } from "./clients";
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
      shared_artifacts: { url: string }[];
    }>();
    expect(body.access_requests.cloud).toMatchObject({
      gh_created_at: 2,
      gh_public_repos: 3,
      gh_followers: 4,
      gh_following: 5,
      terms_version: "2026-01",
    });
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

  it("removes the page of a share made while the account was being deleted", async () => {
    const me = await signIn(7011, "racer");
    const late = newShareId();
    const bucket = bound(env.ARTIFACTS);
    const { db, ran } = afterFirstBatch(async () => {
      await env.DB.prepare(
        "INSERT INTO artifact_shares (id, account_id, title, size, created_at) VALUES (?, ?, 'Late', 1, 1)",
      )
        .bind(late, me.account_id)
        .run();
      await bucket.put(late, "<h1>Late</h1>");
    });
    expect(await deleteAccount({ ...env, DB: db }, me.account_id)).toBe(
      "deleted",
    );
    expect(ran()).toBe(true);
    expect(await count("artifact_shares", "id = ?", late)).toBe(0);
    expect(await bucket.get(late)).toBeNull();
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

  it("removes a cloud environment made while the account was being deleted", async () => {
    const me = await signIn(7012, "cloudracer");
    await call(
      "PUT",
      `/admin/users/${me.account_id}/flags/${CLOUD_FLAG}`,
      ADMIN,
    );
    let label = "";
    const { db, ran } = afterFirstBatch(async () => {
      const made = await call("POST", "/cloud/machines", {
        ...as(me.session),
        "Content-Type": "application/json",
      });
      expect(made.status).toBe(201);
      label = (await made.json<{ label: string }>()).label;
    });
    expect(await deleteAccount({ ...env, DB: db }, me.account_id)).toBe(
      "deleted",
    );
    expect(ran()).toBe(true);
    expect(await count("cloud_machines", "label = ?", label)).toBe(0);
    const machines = bound(env.CLOUD_MACHINE);
    expect(await machines.get(machines.idFromName(label)).state()).toBeNull();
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
      await deleteAccount(env, me.account_id, { id: null, login: null }),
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
