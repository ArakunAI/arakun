// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Asking for access to what is given by hand, one grant per GitHub account:
// cloud environments, which run on CPU we pay for, so a person with many
// accounts must not get many allowances, Teams while it is tried out, and
// sharing artifacts by link, which puts a page anyone can open on our domain.
// Sharing will be part of the paid plans; until then it is asked for here.
// Each is an `AccessKind` with its own table and flag; the code is the same.
// An account asks here; the operator grants or declines at
// /admin/<kind>/requests (admin.ts calls the functions at the bottom).
//
//   GET  /cloud/access, /teams/access, /artifacts/access  → { status, requested_at, decided_at, retry_at, github, terms? }
//   POST /cloud/access, /teams/access, /artifacts/access  → 201 with the same, after asking, { reason?, terms? }
//
// `status` is "none", "pending", "granted" or "declined"; the times are null
// when they do not apply. `retry_at` is set only for "declined": when the
// account may ask again. Having access is the truth for "granted": the `cloud`
// flag, or for Teams anything TEAMS_ACCESS counts, a team that took the
// account in included. A request marked granted whose access was taken away
// later reads as "none", and the account may ask again. To keep someone out,
// block the account, or decline the request they make next.
//
// Asking needs a GitHub account linked to the Arakun account (`github`), and
// so do making and starting a cloud machine (cloud_machines.ts,
// cloud_machine.ts) and Linear delegation (linear.ts). The review looks at
// the GitHub account's age and activity, and one GitHub account is harder to
// come by many times than an address. Without one the answer is a 403 whose
// `error` is GITHUB_REQUIRED, for the app to offer linking.
//
// A kind with `terms` (cloud environments) has a text the person agrees to by
// asking: docs/cloud-terms.md and the cloud section of docs/privacy.md. GET
// says which version is in force, the app links to both, and POST must send
// that version back as `terms`; the request keeps it. Without one (an app
// from before the terms) the answer is 400, and with another version (the
// terms changed since the app asked) 409 with the version in force.

import { record, type Operator } from "./admin_log";
import { alertDiscord } from "./discord_alerts";
import { githubHeaders, githubIdOf, GITHUB_TIMEOUT_MS, session } from "./auth";
import { DAY, GITHUB_ID_OF, NUMERIC_ID, GITHUB_LOGIN, TEAMS_ACCESS, TEAMS_FLAG, discard, error, isObject, jsonBody, now, type Env } from "./util";
import { log, report } from "./telemetry";

/// The flag that lets an account make cloud environments.
export const CLOUD_FLAG = "cloud";
/// The version of the terms for cloud environments in force: the date at the
/// top of docs/cloud-terms.md. Change both together, when either text changes
/// in a way a person must agree to again.
export const CLOUD_TERMS = "2026-12-03";
/// The flag that lets an account share artifacts by link (artifact_shares.ts).
export const ARTIFACTS_FLAG = "artifacts";

/// One thing an account can ask for.
export interface AccessKind {
  /// The first segment of its paths (/<key>/access, /admin/<key>/requests)
  /// and of its log actions (<key>.grant).
  key: "cloud" | "teams" | "artifacts";
  /// Its requests, one row per account; the tables have the same columns,
  /// and `terms_version` for a kind with terms.
  table: "cloud_access_requests" | "teams_access_requests" | "artifact_access_requests";
  /// The flag a grant sets.
  flag: string;
  /// SQL for whether the account `account` (an SQL expression) has access.
  access(account: string): string;
  /// What it is called in the operator's channel.
  name: string;
  /// The version of the terms an account agrees to by asking, if it has any.
  terms?: string;
}

function hasFlag(flag: string): (account: string) => string {
  return (account) => `EXISTS (SELECT 1 FROM user_flags f WHERE f.account_id = ${account} AND f.flag = '${flag}')`;
}

export const CLOUD: AccessKind = {
  key: "cloud",
  table: "cloud_access_requests",
  flag: CLOUD_FLAG,
  access: hasFlag(CLOUD_FLAG),
  name: "cloud access",
  terms: CLOUD_TERMS,
};
/// A team that took the account in gives Teams too, so a member never needs
/// to ask, and one who asks first and joins later reads as granted.
export const TEAMS: AccessKind = { key: "teams", table: "teams_access_requests", flag: TEAMS_FLAG, access: TEAMS_ACCESS, name: "Teams access" };
export const ARTIFACTS: AccessKind = {
  key: "artifacts",
  table: "artifact_access_requests",
  flag: ARTIFACTS_FLAG,
  access: hasFlag(ARTIFACTS_FLAG),
  name: "artifact sharing",
};
const KINDS = [CLOUD, TEAMS, ARTIFACTS];
/// The keys, for the admin door's paths.
export const KIND_KEYS = KINDS.map((k) => k.key).join("|");

/// The kind an admin path names by its key, or null.
export function kindOf(key: string): AccessKind | null {
  return KINDS.find((k) => k.key === key) ?? null;
}
/// How long a declined account waits before it may ask again. Long enough that
/// asking again and again does not fill the operator's list; short enough that
/// a new account, declined for having no history yet, can come back once it
/// has some.
export const DECLINE_COOLDOWN_DAYS = 30;
export const MAX_REASON = 500;
/// Who decided, as the operator writes it.
const MAX_BY = 100;
/// The operator's list stops here; older decisions stay in the table.
const MAX_LIST = 500;
const MAX_BODY = 4096;
const STATUSES = ["pending", "granted", "declined"] as const;

/// The `error` of a refusal for want of a linked GitHub account.
export const GITHUB_REQUIRED = "github required";

export type AccessStatus = "none" | (typeof STATUSES)[number];

/// What GitHub says about an account, for the reviewer. Null fields when it did
/// not answer.
export interface Signals {
  login: string | null;
  created_at: number | null;
  public_repos: number | null;
  followers: number | null;
  following: number | null;
}

/// What the account sees about its own access.
export interface Access {
  status: AccessStatus;
  requested_at: number | null;
  decided_at: number | null;
  retry_at: number | null;
  /// A GitHub account is linked, which asking and starting need.
  github: boolean;
  /// The version of the terms that asking agrees to, for a kind with terms.
  terms?: string;
}

/// The account's request, if any, and whether it has access. The request's
/// fields are null when it has none.
interface Row {
  status: (typeof STATUSES)[number] | null;
  requested_at: number | null;
  decided_at: number | null;
  flagged: number;
  github: number;
}

/// The answer for /<kind>/access, or null when the path is
/// none. Before the teams router, which would refuse an account without
/// Teams: the very account that asks here.
export async function accessRequests(request: Request, env: Env, url: URL, ctx: ExecutionContext): Promise<Response | null> {
  const kind = KINDS.find((k) => url.pathname === `/${k.key}/access`);
  if (!kind) return null;
  if (request.method === "GET") return getAccess(request, env, kind);
  if (request.method === "POST") return requestAccess(request, env, ctx, kind);
  return error(404, "not found");
}

async function getAccess(request: Request, env: Env, kind: AccessKind): Promise<Response> {
  // A cloud session counts as none here, as everywhere but its own door.
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  return Response.json(answer(kind, await readRow(env, kind, s.accountId)));
}

async function requestAccess(request: Request, env: Env, ctx: ExecutionContext, kind: AccessKind): Promise<Response> {
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  if (s.blocked) return error(403, "blocked");
  let limited: boolean;
  try {
    // One limiter, a count per kind: both ask GitHub the same way.
    limited = !(await env.CLOUD_ACCESS_LIMIT.limit({ key: `${kind.key}:${s.accountId}` })).success;
  } catch (e) {
    report("access request limit failed", e, { kind: kind.name });
    return error(503, "the server could not check the request: try again");
  }
  if (limited) return error(429, "too many requests, try again in a minute");
  if (!(await hasGitHub(env, s.accountId))) return githubRequired();
  const body = request.headers.get("Content-Length") === "0" || !request.body ? {} : await jsonBody(request, MAX_BODY);
  if (!isObject(body)) return error(400, kind.terms ? 'expected {"reason": "...", "terms": "..."}' : 'expected {"reason": "..."} or no body');
  const reason = body["reason"];
  if (reason !== undefined && reason !== null && (typeof reason !== "string" || reason.length > MAX_REASON)) {
    return error(400, `reason must be text of at most ${MAX_REASON} characters`);
  }
  if (kind.terms !== undefined && typeof body["terms"] !== "string") return termsMissing();

  const current = answer(kind, await readRow(env, kind, s.accountId));
  // Having asked already, or having access, says more than terms that changed.
  const refused = refusal(current) ?? termsChanged(kind, body["terms"], current);
  if (refused) return refused;

  const t = now();
  const signals = await githubSignals(await githubIdOf(env, s.accountId), env);
  const login = signals.login ?? s.login;
  const text = typeof reason === "string" && reason.trim().length > 0 ? reason.trim() : null;
  // Only a kind with terms has the column for them.
  const terms = kind.terms === undefined ? { column: "", value: "", set: "" } : { column: ", terms_version", value: ", ?10", set: ", terms_version = excluded.terms_version" };
  // The conditions are those checked above, again in the one statement that
  // writes, so two requests at once make one request and one notification.
  const result = await env.DB.prepare(
    `INSERT INTO ${kind.table}
       (account_id, status, requested_at, decided_at, decided_by, reason, gh_login, gh_created_at, gh_public_repos, gh_followers, gh_following${terms.column})
     VALUES (?1, 'pending', ?2, NULL, NULL, ?3, ?4, ?5, ?6, ?7, ?8${terms.value})
     ON CONFLICT (account_id) DO UPDATE SET
       status = 'pending', requested_at = excluded.requested_at, decided_at = NULL, decided_by = NULL, reason = excluded.reason,
       gh_login = excluded.gh_login, gh_created_at = excluded.gh_created_at, gh_public_repos = excluded.gh_public_repos,
       gh_followers = excluded.gh_followers, gh_following = excluded.gh_following${terms.set}
     WHERE NOT ${kind.access("?1")}
       AND (${kind.table}.status = 'granted'
         OR (${kind.table}.status = 'declined' AND ${kind.table}.decided_at <= ?9))`,
  )
    .bind(
      s.accountId,
      t,
      text,
      login,
      signals.created_at,
      signals.public_repos,
      signals.followers,
      signals.following,
      t - DECLINE_COOLDOWN_DAYS * DAY,
      ...(kind.terms === undefined ? [] : [kind.terms]),
    )
    .run();
  if (result.meta.changes === 0) {
    // Another request got there first.
    const latest = answer(kind, await readRow(env, kind, s.accountId));
    return refusal(latest) ?? Response.json(latest);
  }
  // After the answer, so a slow or broken webhook never holds or fails it.
  // Both kinds go to the one channel; the message says which.
  ctx.waitUntil(notify(env, kind, s.accountId, login, signals, t));
  return Response.json(answer(kind, { status: "pending", requested_at: t, decided_at: null, flagged: 0, github: 1 }), { status: 201 });
}

/// 409 with the account's access, when it may not ask now: it has asked
/// already, has access, or was declined less than the cooldown ago.
function refusal(current: Access): Response | null {
  const why =
    current.status === "pending"
      ? "already pending"
      : current.status === "granted"
        ? "already granted"
        : current.status === "declined" && current.retry_at! > now()
          ? "declined recently"
          : null;
  return why ? Response.json({ error: why, ...current }, { status: 409 }) : null;
}

// Only cloud environments have terms, so the two answers below name them.

/// 400 for an app from before the terms, which shows none and sends none.
function termsMissing(): Response {
  return error(400, "Update Arakun to ask. Asking now means agreeing to the terms for cloud environments, which this version does not show.");
}

/// 409 with the version in force, when the app showed another one.
function termsChanged(kind: AccessKind, sent: unknown, current: Access): Response | null {
  if (kind.terms === undefined || sent === kind.terms) return null;
  return Response.json({ error: "The terms for cloud environments changed. Read them again, then ask.", ...current }, { status: 409 });
}

async function readRow(env: Env, kind: AccessKind, accountId: number): Promise<Row> {
  // One row even without a request, so access is read in the same query.
  const row = await env.DB.prepare(
    `SELECT r.status, r.requested_at, r.decided_at,
            ${kind.access("?1")} AS flagged,
            ${GITHUB_ID_OF("?1")} IS NOT NULL AS github
     FROM (SELECT ?1 AS account_id) me LEFT JOIN ${kind.table} r ON r.account_id = me.account_id`,
  )
    .bind(accountId)
    .first<Row>();
  return row!;
}

/// The status an account sees. Access wins over the row both ways: a flag
/// granted by hand without a request is "granted", and a granted row whose
/// flag was revoked is "none".
function answer(kind: AccessKind, row: Row): Access {
  const terms = kind.terms === undefined ? {} : { terms: kind.terms };
  return { ...status(row), ...terms };
}

function status(row: Row): Access {
  const github = row.github === 1;
  const times = { requested_at: row.requested_at, decided_at: row.decided_at, retry_at: null, github };
  if (row.flagged) return { status: "granted", ...times };
  if (row.status === null || row.status === "granted") return { status: "none", requested_at: null, decided_at: null, retry_at: null, github };
  if (row.status === "declined") return { status: "declined", ...times, retry_at: retryAt(row.decided_at!) };
  return { status: row.status, ...times };
}

/// Whether the account has a GitHub account linked.
export async function hasGitHub(env: Env, accountId: number): Promise<boolean> {
  return (await githubIdOf(env, accountId)) !== null;
}

/// The 403 for an account without a linked GitHub account.
export function githubRequired(): Response {
  return error(403, GITHUB_REQUIRED);
}

function retryAt(decidedAt: number): number {
  return decidedAt + DECLINE_COOLDOWN_DAYS * DAY;
}

/// GitHub's public profile of the account's GitHub user, by its numeric ID,
/// which stays when the login changes; none for an account without one. Asked with the app's credentials when there are some, so
/// it counts against the app's limit rather than the Worker's shared IP. Any
/// failure gives null signals: the request does not depend on GitHub.
export async function githubSignals(githubId: number | null, env: Env): Promise<Signals> {
  const none: Signals = { login: null, created_at: null, public_repos: null, followers: null, following: null };
  if (githubId === null) return none;
  const headers: Record<string, string> =
    env.GITHUB_CLIENT_ID && env.GITHUB_CLIENT_SECRET
      ? githubHeaders(env.GITHUB_CLIENT_ID, env.GITHUB_CLIENT_SECRET)
      : { Accept: "application/vnd.github+json", "User-Agent": "arakun-teams", "X-GitHub-Api-Version": "2022-11-28" };
  let body: unknown;
  try {
    const res = await fetch(`https://api.github.com/user/${githubId}`, {
      // A followed redirect would carry the credentials to wherever it points.
      redirect: "manual",
      headers,
      signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS),
    });
    if (!res.ok) {
      await discard(res);
      return none;
    }
    body = await res.json();
  } catch {
    return none;
  }
  // An answer about another account is no answer.
  if (!isObject(body) || body["id"] !== githubId) return none;
  const created = typeof body["created_at"] === "string" ? Date.parse(body["created_at"]) : NaN;
  return {
    login: typeof body["login"] === "string" && GITHUB_LOGIN.test(body["login"]) ? body["login"] : null,
    created_at: Number.isFinite(created) ? Math.floor(created / 1000) : null,
    public_repos: count(body["public_repos"]),
    followers: count(body["followers"]),
    following: count(body["following"]),
  };
}

function count(v: unknown): number | null {
  return typeof v === "number" && Number.isSafeInteger(v) && v >= 0 ? v : null;
}

/// Whole days from the account's creation on GitHub to `at`, or null.
export function accountAgeDays(createdAt: number | null, at: number): number | null {
  return createdAt === null ? null : Math.max(0, Math.floor((at - createdAt) / DAY));
}

/// Tells the operators in Discord about a new request: through the webhook
/// connected in the admin panel, or else CLOUD_REQUESTS_WEBHOOK. Only public facts
/// about the account: no email, no reason (the user wrote it, and it could ping
/// or link anything), no token.
async function notify(env: Env, kind: AccessKind, accountId: number, login: string, signals: Signals, at: number): Promise<void> {
  // An account made by email sign-in has its address for a login, which
  // stays when GitHub does not answer: the channel gets no address.
  const name = GITHUB_LOGIN.test(login) ? login : null;
  const connected = await alertDiscord(env, "access", {
    title: `${kind.name[0]!.toUpperCase()}${kind.name.slice(1)} request from ${name ?? NO_LOGIN}`,
    page: `/${kind.key}`,
    account: profileFields(accountId, signals, at),
    decide: [
      { id: `access.grant:${kind.key}:${accountId}`, label: "Approve", main: true },
      { id: `access.decline:${kind.key}:${accountId}`, label: "Decline" },
    ],
  });
  if (connected || !env.CLOUD_REQUESTS_WEBHOOK) return;
  const who = name === null ? NO_LOGIN : `\`${name}\``;
  await postToWebhook(env.CLOUD_REQUESTS_WEBHOOK, "cloud requests", [`New ${kind.name} request from ${who} (account ${accountId})`, ...profileLines(login, signals, at)]);
}

/// What a post calls an account whose login is an address or missing.
export const NO_LOGIN = "an account without a GitHub login";

/// The facts a Discord alert shows about an account.
export function profileFields(accountId: number, signals: Signals, at: number): { name: string; value: string }[] {
  const age = accountAgeDays(signals.created_at, at);
  return [
    { name: "Account", value: String(accountId) },
    { name: "GitHub age", value: age === null ? "Unknown" : `${age.toLocaleString("en-US")} ${age === 1 ? "day" : "days"}` },
    { name: "Public repos", value: signals.public_repos?.toLocaleString("en-US") ?? "Unknown" },
    { name: "Followers", value: signals.followers?.toLocaleString("en-US") ?? "Unknown" },
  ];
}

/// The public GitHub facts a webhook message shows about an account.
export function profileLines(login: string, signals: Signals, at: number): string[] {
  const age = accountAgeDays(signals.created_at, at);
  return [
    `account age: ${age === null ? "unknown" : `${age} days`}`,
    `public repos: ${signals.public_repos ?? "unknown"}`,
    `followers: ${signals.followers ?? "unknown"}`,
    // An account made by email sign-in has its address for a login.
    GITHUB_LOGIN.test(login) ? `<https://github.com/${login}>` : "no GitHub account",
  ];
}

/// Posts lines to a Discord webhook, with no mentions. Failures are logged by
/// `name`, never with the URL, which is itself a secret.
export async function postToWebhook(webhook: string, name: string, lines: string[]): Promise<void> {
  try {
    const res = await fetch(webhook, {
      method: "POST",
      redirect: "manual",
      headers: { "Content-Type": "application/json" },
      // No mentions: nothing in the message may ping anyone.
      body: JSON.stringify({ content: lines.join("\n"), allowed_mentions: { parse: [] } }),
      signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS),
    });
    await discard(res);
    if (!res.ok) log.warn("the access request webhook answered an error", { webhook: name, status: res.status });
  } catch {
    log.warn("the access request webhook could not be reached", { webhook: name });
  }
}

// The operator's side, behind the admin door.
//
//   GET /admin/<kind>/requests[?status=pending|granted|declined]
//       → [request], pending first (oldest first), then the decided ones, newest decision first
//   PUT /admin/<kind>/requests/<account_id>/grant    { by? } → request, and the kind's flag
//   PUT /admin/<kind>/requests/<account_id>/decline  { by? } → request; it may ask again at retry_at
//
// <kind> is `cloud`, `teams` or `artifacts`.

/// What the operator sees about one request, its table as `req`: TEAMS_ACCESS
/// uses `r` inside. `flagged` is the kind's flag,
/// `access` whether the account has access by any way.
function requestColumns(kind: AccessKind): string {
  return `req.account_id, ${GITHUB_ID_OF("req.account_id")} AS github_id, u.login, req.status, req.reason, req.requested_at, req.decided_at, req.decided_by,
  req.gh_login, req.gh_created_at, req.gh_public_repos, req.gh_followers, req.gh_following, ${kind.terms === undefined ? "NULL" : "req.terms_version"} AS terms_version,
  ${hasFlag(kind.flag)("req.account_id")} AS flagged,
  ${kind.access("req.account_id")} AS access,
  u.blocked_at IS NOT NULL AS blocked
  FROM ${kind.table} req JOIN accounts u ON u.id = req.account_id`;
}

interface RequestRow {
  account_id: number;
  github_id: number | null;
  login: string;
  status: (typeof STATUSES)[number];
  reason: string | null;
  requested_at: number;
  decided_at: number | null;
  decided_by: string | null;
  gh_login: string;
  gh_created_at: number | null;
  gh_public_repos: number | null;
  gh_followers: number | null;
  gh_following: number | null;
  terms_version: string | null;
  flagged: number;
  access: number;
  blocked: number;
}

export type RequestJson = ReturnType<typeof requestJson>;

function requestJson(r: RequestRow) {
  return {
    account_id: r.account_id,
    // The linked GitHub user, for the avatar; null without one.
    github_id: r.github_id,
    login: r.login,
    status: r.status,
    reason: r.reason,
    requested_at: r.requested_at,
    decided_at: r.decided_at,
    decided_by: r.decided_by,
    retry_at: r.status === "declined" ? retryAt(r.decided_at!) : null,
    has_flag: r.flagged === 1,
    // The flag, or for Teams a team that took the account in.
    has_access: r.access === 1,
    blocked: r.blocked === 1,
    // The version of the terms the account agreed to by asking; null when it
    // asked before there were any, or for a kind without terms.
    terms: r.terms_version,
    // As GitHub said when the account asked.
    github: {
      login: r.gh_login,
      created_at: r.gh_created_at,
      age_days: accountAgeDays(r.gh_created_at, r.requested_at),
      public_repos: r.gh_public_repos,
      followers: r.gh_followers,
      following: r.gh_following,
    },
  };
}

/// The request as GET /admin/<kind>/requests lists it, or null.
export async function requestFor(env: Env, kind: AccessKind, accountId: number): Promise<RequestJson | null> {
  const row = await env.DB.prepare(`SELECT ${requestColumns(kind)} WHERE req.account_id = ?1`).bind(accountId).first<RequestRow>();
  return row ? requestJson(row) : null;
}

export async function listRequests(env: Env, kind: AccessKind, url: URL): Promise<Response> {
  const status = url.searchParams.get("status");
  if (status !== null && !(STATUSES as readonly string[]).includes(status)) {
    return error(400, `status must be one of ${STATUSES.join(", ")}`);
  }
  const rows = await env.DB.prepare(
    `SELECT ${requestColumns(kind)}
     WHERE ?1 IS NULL OR req.status = ?1
     ORDER BY req.status = 'pending' DESC,
              CASE WHEN req.status = 'pending' THEN req.requested_at END ASC,
              req.decided_at DESC, req.account_id
     LIMIT ?2`,
  )
    .bind(status, MAX_LIST)
    .all<RequestRow>();
  return Response.json(rows.results.map(requestJson));
}

/// Grant sets the request and the kind's flag together, the flag as the flag
/// route does; granting a declined request is how the operator changes their
/// mind. Decline takes only a pending request.
export async function decideRequest(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  kind: AccessKind,
  idText: string,
  decision: "grant" | "decline",
  op: Operator,
): Promise<Response> {
  const id = NUMERIC_ID.test(idText) ? Number(idText) : NaN;
  if (!Number.isSafeInteger(id)) return error(400, "the account ID must be a positive integer");
  const body = request.headers.get("Content-Length") === "0" || !request.body ? {} : await jsonBody(request, MAX_BODY);
  if (!isObject(body)) return error(400, 'expected {"by": "..."} or no body');
  const by = body["by"];
  if (by !== undefined && by !== null && (typeof by !== "string" || by.length > MAX_BY)) {
    return error(400, `by must be text of at most ${MAX_BY} characters`);
  }
  if (!(await decideAccess(env, ctx, kind, id, decision, by ?? null, op))) {
    const row = await env.DB.prepare(`SELECT status FROM ${kind.table} WHERE account_id = ?`).bind(id).first<{ status: string }>();
    if (!row) return error(404, "no request from this account");
    if (decision === "decline") return error(409, `the request is ${row.status}, not pending`);
  }
  return Response.json(await requestFor(env, kind, id));
}

/// Makes and logs the decision, and says whether it changed anything. With
/// `pendingOnly`, a grant too takes only a pending request: a card in Discord
/// can be older than a decision made since.
export async function decideAccess(
  env: Env,
  ctx: ExecutionContext,
  kind: AccessKind,
  id: number,
  decision: "grant" | "decline",
  by: string | null,
  op: Operator,
  pendingOnly = false,
): Promise<boolean> {
  const db = env.DB;
  const t = now();
  if (decision === "grant") {
    const [flagged, updated] = await db.batch([
      // The flag first, while the row still says whether it was pending.
      db
        .prepare(
          `INSERT INTO user_flags (account_id, flag, granted_at)
           SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM ${kind.table} WHERE account_id = ?1${pendingOnly ? " AND status = 'pending'" : ""})
           ON CONFLICT DO NOTHING`,
        )
        .bind(id, kind.flag, t),
      // A second grant changes nothing: it keeps the time of the first, and
      // the log gets no second entry.
      db
        .prepare(
          `UPDATE ${kind.table} SET status = 'granted', decided_at = ?2, decided_by = ?3
           WHERE account_id = ?1 AND status ${pendingOnly ? "= 'pending'" : "!= 'granted'"}`,
        )
        .bind(id, t, by),
    ]);
    // A grant that only restores a revoked flag is a change too.
    if (updated!.meta.changes === 0 && flagged!.meta.changes === 0) return false;
  } else {
    // Only a pending request: a granted one is ended by revoking the flag.
    const updated = await db
      .prepare(`UPDATE ${kind.table} SET status = 'declined', decided_at = ?2, decided_by = ?3 WHERE account_id = ?1 AND status = 'pending'`)
      .bind(id, t, by)
      .run();
    if (updated.meta.changes === 0) return false;
  }
  await record(env, ctx, op, `${kind.key}.${decision}`, id);
  return true;
}
