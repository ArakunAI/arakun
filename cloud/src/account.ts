// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// An account's own data: a copy of what the server holds about it, and its
// deletion.
//
//   GET    /me/export              → everything the server keeps about the account, as JSON
//   DELETE /me    { confirm }      → 204; 409 { error, teams } while a team has other members
//   DELETE /admin/users/<id>       → the same for the operator, without the confirmation (admin.ts)
//
// `confirm` is the GitHub login or an address the account signs in with, as
// the person typed it to say they mean it. Deleting is at once and for good:
// there is no grace period and nothing to restore.
//
// What goes with the account:
// - its cloud environments, each as DELETE /cloud/machines/<label> removes
//   it; a snapshot at Cloudflare cannot be deleted and expires by itself;
// - its shared artifacts, page and link;
// - every team where it is the only member, with its channels and messages;
// - every row about it in D1, and its events object.
// A team with other members stays, and so does the account until it left
// them: leaving signs an entry in the team's log, which only the person's
// own device can. An owner hands the team over first (PUT .../members/<id>)
// or deletes it. The 409 names those teams.
//
// What stays: the operator's log (admin_log), which outlives the account by
// design, and the entries a team's signed log has about it, which the other
// members' devices check.

import { announce, logRow, type Operator } from "./admin_log";
import { drop, shareOrigin } from "./artifact_shares";
import { SESSION_COOKIE, session, type Session } from "./auth";
import { removeMachine } from "./cloud_machines";
import { recheckMachine } from "./machines";
import { methods } from "./sign_in_methods";
import { log, report } from "./telemetry";
import {
  GITHUB_ID_OF,
  error,
  flagsQuery,
  jsonBody,
  isObject,
  now,
  type Env,
} from "./util";

const MAX_BODY = 4096;

/// A team that keeps the account from going, as the 409 names it.
export interface BlockingTeam {
  team_id: string;
  name: string;
  role: string;
  members: number;
}

/// The answer for /me/export and DELETE /me, or null for any other route.
export function account(
  request: Request,
  env: Env,
  url: URL,
): Promise<Response> | null {
  const route = `${request.method} ${url.pathname}`;
  if (route === "GET /me/export") return exportAccount(request, env);
  if (route === "DELETE /me") return deleteMe(request, env);
  return null;
}

async function deleteMe(request: Request, env: Env): Promise<Response> {
  const me = await session(request, env, { renew: false });
  if (!me) return error(401, "not signed in");
  const refusal = await standing(env, me);
  if (refusal) return refusal;
  const body = await jsonBody(request, MAX_BODY);
  const typed = isObject(body) ? body["confirm"] : undefined;
  if (typeof typed !== "string")
    return error(400, 'expected {"confirm": "<your login or address>"}');
  const names = (await methods(env, me.accountId)).map((m) =>
    m.name.toLowerCase(),
  );
  if (!names.includes(typed.trim().toLowerCase()))
    return error(400, "that is not the login or address of this account");
  const gone = await deleteAccount(env, me.accountId, { session: me.hash });
  if (Array.isArray(gone)) return refused(gone);
  // Signed out or blocked since the check above.
  if (gone === "stopped")
    return (await standing(env, me)) ?? error(401, "not signed in");
  log.info("account deleted", { by: "owner" });
  // The cookie goes with the account.
  return new Response(null, {
    status: 204,
    headers: {
      "Set-Cookie": `${SESSION_COOKIE}=; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=0`,
    },
  });
}

/// Why the session may not delete its account, or null. Read from D1 rather
/// than the session cache, which can be older than a block or a sign-out.
async function standing(env: Env, me: Session): Promise<Response | null> {
  const fresh = await env.DB.prepare(
    `SELECT a.blocked_at IS NOT NULL AS blocked FROM sessions s JOIN accounts a ON a.id = s.account_id
     WHERE s.token_hash = ? AND s.account_id = ?`,
  )
    .bind(me.hash, me.accountId)
    .first<{ blocked: number }>();
  if (!fresh) return error(401, "not signed in");
  // A blocked account could otherwise start again under a new sign-in.
  if (fresh.blocked)
    return error(403, "the account is blocked: write to us to have it deleted");
  return null;
}

/// The operator's delete, for a person who asked by mail.
export async function adminDeleteAccount(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  accountId: number,
): Promise<Response> {
  const login = await env.DB.prepare("SELECT login FROM accounts WHERE id = ?")
    .bind(accountId)
    .first<{ login: string }>();
  if (!login) return error(404, "no such account");
  const gone = await deleteAccount(env, accountId, { op });
  if (Array.isArray(gone)) return refused(gone);
  // Deleted meanwhile by its owner, so this call has nothing to log.
  if (gone === "gone") return error(404, "no such account");
  announce(env, ctx, op, "account.delete", accountId);
  return new Response(null, { status: 204 });
}

function refused(teams: BlockingTeam[]): Response {
  return Response.json(
    {
      error:
        "the account is in teams with other members: leave them, hand them over or delete them first",
      teams,
    },
    { status: 409 },
  );
}

/// The rows of one statement in a batch; none for a statement it lacks.
function rowsOf<T>(result: D1Result | undefined): T[] {
  return (result?.results ?? []) as T[];
}

/// The teams with other members that the account is in.
function blockingTeams(db: D1Database, accountId: number): D1PreparedStatement {
  return db
    .prepare(
      `SELECT t.team_id, t.name, m.role, (SELECT COUNT(*) FROM members o WHERE o.team_id = t.team_id) AS members
       FROM members m JOIN teams t ON t.team_id = m.team_id
       WHERE m.account_id = ?1 AND EXISTS (SELECT 1 FROM members o WHERE o.team_id = t.team_id AND o.account_id <> ?1)
       ORDER BY t.created_at, t.team_id`,
    )
    .bind(accountId);
}

/// Deletes the account and all it has, or answers the teams that keep it.
///
/// First, in one transaction and only while the account is in no team with
/// others, its sessions and pending requests go and what it has is read.
/// Every other way to add to that, or to put the account in a team with
/// others, needs one of its sessions: uploading a share, making a cloud
/// environment, asking to join, and approving someone into a team where it
/// is alone. So the list read is all there is, and the account stays out of
/// shared teams until it is gone.
///
/// What only the account has outside D1 goes next, each part safe to run
/// again: when a step fails, the account is still there and a second try
/// finishes. The D1 rows go last, in one batch. A team's channels and events
/// go only after that batch.
///
/// With `session`, the owner's: it must still be signed in and not blocked,
/// or nothing happens and the answer is "stopped". "gone" is an account
/// another delete took first. With `op`, the operator's log gets its row in
/// the same batch, so only the call that deleted the account logs it.
export async function deleteAccount(
  env: Env,
  accountId: number,
  { op, session }: { op?: Operator; session?: string } = {},
): Promise<"deleted" | "gone" | "stopped" | BlockingTeam[]> {
  const db = env.DB;
  const free = `NOT EXISTS (SELECT 1 FROM members m JOIN members o ON o.team_id = m.team_id
    WHERE m.account_id = ?1 AND o.account_id <> ?1)`;
  const may = `${free} AND (?2 IS NULL OR EXISTS (SELECT 1 FROM sessions s JOIN accounts a ON a.id = s.account_id
    WHERE s.token_hash = ?2 AND s.account_id = ?1 AND a.blocked_at IS NULL))`;
  const [fence, , , cloud, shares, labels, blocking] = await db.batch([
    db.prepare(`SELECT ${may} AS ok`).bind(accountId, session ?? null),
    // Pending first: the sessions they are checked against go next.
    db
      .prepare(`DELETE FROM pending WHERE account_id = ?1 AND ${may}`)
      .bind(accountId, session ?? null),
    db
      .prepare(`DELETE FROM sessions WHERE account_id = ?1 AND ${may}`)
      .bind(accountId, session ?? null),
    db
      .prepare("SELECT label FROM cloud_machines WHERE account_id = ?")
      .bind(accountId),
    db
      .prepare("SELECT id FROM artifact_shares WHERE account_id = ?")
      .bind(accountId),
    db
      .prepare("SELECT label FROM machines WHERE account_id = ?")
      .bind(accountId),
    blockingTeams(db, accountId),
  ]);
  if (!rowsOf<{ ok: number }>(fence)[0]?.ok) {
    const still = rowsOf<BlockingTeam>(blocking);
    return still.length > 0 ? still : "stopped";
  }

  const ns = env.CLOUD_MACHINE;
  for (const { label } of rowsOf<{ label: string }>(cloud)) {
    if (ns) await removeMachine(env, ns, label, accountId);
  }
  const bucket = env.ARTIFACTS;
  for (const { id } of rowsOf<{ id: string }>(shares)) {
    if (bucket) await drop(bucket, env, id);
  }
  // Each change holds only while the account is in no team with others, as
  // a last guard. The batch is one transaction: the channels read first are
  // those of the teams it deletes.
  const results = await db.batch([
    db
      .prepare(
        `SELECT m.team_id, c.channel_id FROM members m LEFT JOIN channels c ON c.team_id = m.team_id
         WHERE m.account_id = ?1 AND ${free}`,
      )
      .bind(accountId),
    // Teams where it is alone, with what cascades from them: channels,
    // envelopes, invites, the log.
    db
      .prepare(
        `DELETE FROM teams WHERE team_id IN (SELECT team_id FROM members WHERE account_id = ?1) AND ${free}`,
      )
      .bind(accountId),
    // A team it made and left keeps a record of who made it, which must
    // name an account: its oldest owner now.
    db
      .prepare(
        `UPDATE teams SET created_by = (SELECT account_id FROM members m WHERE m.team_id = teams.team_id AND m.role = 'owner' ORDER BY joined_at, account_id LIMIT 1)
         WHERE created_by = ?1 AND ${free}`,
      )
      .bind(accountId),
    // A Linear install it made stays for the others linked in that
    // workspace; with nobody else, it goes.
    db
      .prepare(
        `UPDATE linear_workspaces SET installed_by = (SELECT l.account_id FROM linear_links l
           WHERE l.organization_id = linear_workspaces.organization_id AND l.account_id <> ?1 ORDER BY l.linked_at, l.account_id LIMIT 1)
         WHERE installed_by = ?1 AND EXISTS (SELECT 1 FROM linear_links l WHERE l.organization_id = linear_workspaces.organization_id AND l.account_id <> ?1)
           AND ${free}`,
      )
      .bind(accountId),
    db
      .prepare(
        `DELETE FROM linear_workspaces WHERE installed_by = ?1 AND ${free}`,
      )
      .bind(accountId),
    // Rows that name it without a foreign key, so nothing cascades to them.
    // The GitHub ID is read before the identity goes.
    db
      .prepare(
        `DELETE FROM invites WHERE github_id = ${GITHUB_ID_OF("?1")} AND ${free}`,
      )
      .bind(accountId),
    db
      .prepare(
        `DELETE FROM invite_refusals WHERE github_id = ${GITHUB_ID_OF("?1")} AND ${free}`,
      )
      .bind(accountId),
    db
      .prepare(
        `DELETE FROM email_codes WHERE (for_account = ?1 OR address IN (SELECT subject FROM identities WHERE account_id = ?1 AND provider = 'email')) AND ${free}`,
      )
      .bind(accountId),
    db
      .prepare(`DELETE FROM sign_in_changes WHERE account_id = ?1 AND ${free}`)
      .bind(accountId),
    db
      .prepare(
        `DELETE FROM linear_deliveries WHERE account_id = ?1 AND ${free}`,
      )
      .bind(accountId),
    db
      .prepare(`DELETE FROM linear_picks WHERE account_id = ?1 AND ${free}`)
      .bind(accountId),
    db
      .prepare(`DELETE FROM linear_routes WHERE account_id = ?1 AND ${free}`)
      .bind(accountId),
    db
      .prepare(
        `DELETE FROM linear_repositories WHERE account_id = ?1 AND ${free}`,
      )
      .bind(accountId),
    // Shares whose page is gone already; without the bucket, their rows.
    db
      .prepare(`DELETE FROM artifact_shares WHERE account_id = ?1 AND ${free}`)
      .bind(accountId),
    ...(op
      ? [
          logRow(
            db,
            op,
            "account.delete",
            accountId,
            undefined,
            `EXISTS (SELECT 1 FROM accounts WHERE id = ?1) AND ${free}`,
          ),
        ]
      : []),
    // The rest cascades: identities, sessions, flags, devices and their
    // envelopes, memberships, requests, machines, notices, usage, push.
    db
      .prepare(`DELETE FROM accounts WHERE id = ?1 AND ${free}`)
      .bind(accountId),
    blockingTeams(db, accountId),
  ]);
  if ((results.at(-2)?.meta.changes ?? 0) === 0) {
    const still = rowsOf<BlockingTeam>(results.at(-1));
    // Gone meanwhile, by another delete.
    return still.length === 0 ? "gone" : still;
  }
  // The relay closes the sockets of machines with no row, now rather than at
  // its alarm, and forgets them.
  await Promise.all(
    rowsOf<{ label: string }>(labels).map((r) => recheckMachine(env, r.label)),
  );
  // No row points at these objects any more, so a wipe that fails is not
  // tried again; what they keep is sealed with keys the server never had,
  // or is when the account's phones last heard of a channel.
  const solo = rowsOf<{ team_id: string; channel_id: string | null }>(
    results[0],
  );
  const objects = [
    ...solo.flatMap((r) =>
      r.channel_id
        ? [
            env.CHANNEL.get(
              env.CHANNEL.idFromName(`${r.team_id}/${r.channel_id}`),
            ),
          ]
        : [],
    ),
    ...[...new Set(solo.map((r) => r.team_id))].map((team) =>
      eventsStub(env, `team:${team}`),
    ),
    eventsStub(env, `user:${accountId}`),
  ];
  const wiped = await Promise.allSettled(objects.map((o) => o.wipe()));
  for (const w of wiped)
    if (w.status === "rejected")
      report("wiping a deleted account's object failed", w.reason);
  return "deleted";
}

function eventsStub(env: Env, name: string) {
  return env.EVENTS.get(env.EVENTS.idFromName(name));
}

/// Everything the server keeps about the account, for the person it is
/// about. Secrets stay out (session and push tokens, the Linear install's
/// tokens), and so do other people's details. Messages are not here: the
/// server holds them sealed with team keys it does not have, and the app
/// shows them.
async function exportAccount(request: Request, env: Env): Promise<Response> {
  const me = await session(request, env, { renew: false });
  if (!me) return error(401, "not signed in");
  const db = env.DB;
  const id = me.accountId;
  const query = (sql: string) => db.prepare(sql).bind(id);
  const results = await db.batch([
    query(
      "SELECT id, login, email, plan, created_at, last_seen_at, blocked_at, blocked_reason FROM accounts WHERE id = ?1",
    ),
    flagsQuery(db, id),
    query(
      "SELECT at, action, provider, subject FROM sign_in_changes WHERE account_id = ?1 ORDER BY id",
    ),
    query(
      "SELECT id, name, kind, machine_label, created_at, last_used_at, expires_at FROM sessions WHERE account_id = ?1 ORDER BY created_at, id",
    ),
    query(
      "SELECT device_id, name, sig_pub, enc_pub, endorsed_by, created_at FROM devices WHERE account_id = ?1 ORDER BY created_at, device_id",
    ),
    query(
      `SELECT m.team_id, t.name, m.role, m.joined_at, t.created_by = ?1 AS created_by_you
       FROM members m JOIN teams t ON t.team_id = m.team_id WHERE m.account_id = ?1 ORDER BY m.joined_at, m.team_id`,
    ),
    query(
      "SELECT team_id, requested_at FROM pending WHERE account_id = ?1 ORDER BY requested_at",
    ),
    query(
      `SELECT invite_id, team_id, login, created_at, expires_at FROM invites WHERE github_id = ${GITHUB_ID_OF("?1")} ORDER BY created_at`,
    ),
    query(
      `SELECT team_id, declined_at, muted FROM invite_refusals WHERE github_id = ${GITHUB_ID_OF("?1")} ORDER BY declined_at`,
    ),
    query(
      "SELECT label, name, kind, created_at, last_seen_at FROM machines WHERE account_id = ?1 ORDER BY created_at, label",
    ),
    query(
      "SELECT label, name, created_at FROM cloud_machines WHERE account_id = ?1 ORDER BY created_at, label",
    ),
    query(
      "SELECT month, awake_ms FROM cloud_usage WHERE account_id = ?1 ORDER BY month",
    ),
    query("SELECT reason, held_at FROM cloud_holds WHERE account_id = ?1"),
    query(
      "SELECT status, requested_at, decided_at, reason, gh_login, gh_created_at, gh_public_repos, gh_followers, gh_following, terms_version FROM cloud_access_requests WHERE account_id = ?1",
    ),
    query(
      "SELECT status, requested_at, decided_at, reason, gh_login, gh_created_at, gh_public_repos, gh_followers, gh_following FROM teams_access_requests WHERE account_id = ?1",
    ),
    query(
      "SELECT status, requested_at, decided_at, reason, gh_login, gh_created_at, gh_public_repos, gh_followers, gh_following FROM artifact_access_requests WHERE account_id = ?1",
    ),
    query(
      "SELECT platform, email, status, requested_at, decided_at, invited_at FROM beta_signups WHERE account_id = ?1 ORDER BY platform",
    ),
    query(
      "SELECT id, title, size, created_at FROM artifact_shares WHERE account_id = ?1 ORDER BY created_at, id",
    ),
    query(
      "SELECT id, text, url, created_at, expires_at FROM notices WHERE account_id = ?1 ORDER BY created_at, id",
    ),
    query(
      "SELECT notice_id FROM notice_reads WHERE account_id = ?1 ORDER BY notice_id",
    ),
    query(
      "SELECT service, created_at FROM phone_push WHERE account_id = ?1 ORDER BY created_at",
    ),
    query(
      "SELECT organization_id, linear_user_id, linked_at FROM linear_links WHERE account_id = ?1 ORDER BY linked_at",
    ),
    query(
      "SELECT organization_id, name, installed_at FROM linear_workspaces WHERE installed_by = ?1 ORDER BY installed_at",
    ),
    query(
      "SELECT label, organization_id, kind, target_id, updated_at FROM linear_routes WHERE account_id = ?1 ORDER BY updated_at",
    ),
    query(
      "SELECT label, organization_id, repository, updated_at FROM linear_repositories WHERE account_id = ?1 ORDER BY updated_at",
    ),
    query(
      "SELECT organization_id, issue_id, kind, label, repository, created_at FROM linear_deliveries WHERE account_id = ?1 ORDER BY created_at",
    ),
    query(
      "SELECT at, action, detail FROM admin_log WHERE account_id = ?1 ORDER BY id",
    ),
    query(
      "SELECT h.label, date(h.day * 86400, 'unixepoch') AS day, h.host FROM cloud_hosts h JOIN cloud_machines c ON c.label = h.label WHERE c.account_id = ?1 ORDER BY h.label, h.day, h.host",
    ),
    query(
      "SELECT revision, generation, length(sealed) AS size, updated_at FROM keychains WHERE account_id = ?1",
    ),
    query(
      "SELECT id, name, envelope IS NOT NULL AS approved, created_at FROM keychain_devices WHERE account_id = ?1 ORDER BY created_at, id",
    ),
    query(
      "SELECT installation_id FROM cloud_github WHERE account_id = ?1 AND installation_id IS NOT NULL",
    ),
  ]);
  const base = shareOrigin(env);
  const rows = (i: number) => rowsOf<Record<string, unknown>>(results[i]);
  const body = {
    exported_at: now(),
    account: rows(0)[0] ?? null,
    flags: rows(1).map((r) => r["flag"]),
    sign_in_methods: await methods(env, id),
    sign_in_changes: rows(2),
    sessions: rows(3),
    devices: rows(4),
    teams: rows(5).map((r) => ({
      ...r,
      created_by_you: r["created_by_you"] === 1,
    })),
    team_requests: rows(6),
    invites: rows(7),
    declined_invites: rows(8).map((r) => ({ ...r, muted: r["muted"] === 1 })),
    machines: rows(9),
    cloud_environments: rows(10),
    cloud_usage: rows(11),
    cloud_stop: rows(12)[0] ?? null,
    cloud_hosts: rows(27),
    cloud_github: rows(30)[0] ?? null,
    access_requests: {
      cloud: rows(13)[0] ?? null,
      teams: rows(14)[0] ?? null,
      artifacts: rows(15)[0] ?? null,
    },
    beta_signups: rows(16),
    // The link, not the page: a hundred pages of up to 10 MB do not fit in
    // one answer, and the link opens each until the account goes.
    shared_artifacts: rows(17).map((r) => ({
      ...r,
      url: base ? `${base}/${String(r["id"])}` : null,
    })),
    notices: rows(18),
    notices_read: rows(19).map((r) => r["notice_id"]),
    phone_notifications: rows(20),
    linear: {
      links: rows(21),
      installs: rows(22),
      routes: rows(23),
      repositories: rows(24),
      deliveries: rows(25),
    },
    // That there is a keychain, and its devices. The secrets stay out: they are
    // sealed with a key the server does not have.
    keychain: rows(28)[0] ?? null,
    keychain_devices: rows(29).map((r) => ({
      ...r,
      approved: r["approved"] === 1,
    })),
    // What the operator changed on the account and when; the operator's name stays out.
    operator_changes: rows(26).map((r) => ({
      ...r,
      detail: typeof r["detail"] === "string" ? JSON.parse(r["detail"]) : null,
    })),
  };
  return new Response(JSON.stringify(body, null, 2), {
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Content-Disposition": `attachment; filename="arakun-account-${id}.json"`,
    },
  });
}
