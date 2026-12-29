// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The record of what the operator changed: one row per change, kept by
// `record()` and read at GET /admin/log. Nothing here edits or deletes a row.
//
//   GET /admin/log?account_id=&before=&limit=  → { entries, next }, newest first
//
// The operator's name comes from two headers that the admin panel sets after
// it has checked who is signed in. A call with the secret alone has none.
//
// With STAFF_WEBHOOK set, each row is also posted to that Discord webhook, so
// staff see changes as they happen without opening the panel.

import { postToWebhook } from "./access_requests";
import { VERSION, WIDGET_ID } from "./widgets";
import { NUMERIC_ID, GITHUB_LOGIN, error, now, type Env } from "./util";

export type LogAction =
  | "account.create"
  | "account.delete"
  | "flag.grant"
  | "flag.revoke"
  | "sessions.close"
  | "block"
  | "unblock"
  | "plan.set"
  | "notice.create"
  | "notice.delete"
  | "cloud.grant"
  | "cloud.decline"
  | "teams.grant"
  | "teams.decline"
  | "artifacts.grant"
  | "artifacts.decline"
  | "artifacts.share.remove"
  | "artifacts.report.close"
  | "cloud.machine.sleep"
  | "cloud.stop_all"
  | "cloud.resume_all"
  | "cloud.hold"
  | "cloud.release"
  | "beta.admit"
  | "beta.decline"
  | "beta.invite"
  | "operator.totp.add"
  | "operator.totp.replace"
  | "operator.totp.reset"
  | "widget.list"
  | "widget.pull"
  | "widget.unpull"
  | "widget.report.close"
  | "alerts.connect"
  | "alerts.disconnect"
  | "alerts.kinds"
  | "alerts.operator.link"
  | "alerts.operator.unlink";

export interface Operator {
  id: number | null;
  login: string | null;
  /// Set for a change made with a button in Discord (discord_actions.ts).
  via?: "discord";
}

const DEFAULT_LIMIT = 50;
const MAX_LIMIT = 100;

/// An email address as Cloudflare Access names an operator, kept short for
/// the log.
const EMAIL = /^[^\s@"<>]{1,64}@[A-Za-z0-9.-]{1,190}$/;

/// From X-Arakun-Operator-Email, which the admin panel sets from the operator's
/// Cloudflare Access sign-in, or else X-Arakun-Operator-Id and
/// X-Arakun-Operator-Login, for a call by hand. Both or neither: a name without
/// its ID, or the reverse, could name the wrong person.
export function operator(request: Request): Operator {
  const email = request.headers.get("X-Arakun-Operator-Email") ?? "";
  if (EMAIL.test(email)) return { id: null, login: email };
  const idText = request.headers.get("X-Arakun-Operator-Id") ?? "";
  const login = request.headers.get("X-Arakun-Operator-Login") ?? "";
  const id = NUMERIC_ID.test(idText) ? Number(idText) : NaN;
  if (!Number.isSafeInteger(id) || !GITHUB_LOGIN.test(login))
    return { id: null, login: null };
  return { id, login };
}

export type Detail = Record<string, string | number | null>;

/// Writes one row. Call it after the change succeeded; if the write fails it
/// throws, and the router answers 500 for a change that did happen. The post
/// to the staff channel goes out after the answer, so a slow or broken webhook
/// never holds or fails the change.
export async function record(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  action: LogAction,
  accountId: number | null,
  detail?: Detail,
): Promise<void> {
  const noted = op.via ? { ...detail, via: op.via } : detail;
  await logRow(env.DB, op, action, accountId, noted).run();
  announce(env, ctx, op, action, accountId, noted);
}

/// The insert of one row, for a change that puts it in its own batch: the row
/// is written only where `where` holds, which may name the account as ?1, so
/// it goes in with the change or not at all.
export function logRow(
  db: D1Database,
  op: Operator,
  action: LogAction,
  accountId: number | null,
  detail?: Detail,
  where = "1",
): D1PreparedStatement {
  return db
    .prepare(
      `INSERT INTO admin_log (at, operator_id, operator_login, action, account_id, detail)
       SELECT ?2, ?3, ?4, ?5, ?1, ?6 WHERE ${where}`,
    )
    .bind(
      accountId,
      now(),
      op.id,
      op.login,
      action,
      detail ? JSON.stringify(detail) : null,
    );
}

/// Posts a row written by `logRow` to the staff channel, after the answer.
export function announce(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  action: LogAction,
  accountId: number | null,
  detail?: Detail,
): void {
  const webhook = env.STAFF_WEBHOOK;
  if (webhook)
    ctx.waitUntil(
      notifyStaff(env, webhook, op, action, accountId, detail ?? {}),
    );
}

async function notifyStaff(
  env: Env,
  webhook: string,
  op: Operator,
  action: LogAction,
  accountId: number | null,
  detail: Detail,
): Promise<void> {
  let login: string | null = null;
  if (accountId !== null) {
    try {
      const row = await env.DB.prepare(
        "SELECT login FROM accounts WHERE id = ?",
      )
        .bind(accountId)
        .first<{ login: string | null }>();
      login = row?.login ?? null;
    } catch {
      // The post still names the account by its ID.
    }
  }
  await postToWebhook(webhook, "staff", [
    staffMessage(op, action, accountId, login, detail),
  ]);
}

/// An operator signed in with Access is named by their email; the staff
/// channel gets only the part before the @, and only in plain characters.
function operatorName(login: string): string {
  const at = login.indexOf("@");
  if (at < 0) return login;
  const local = login.slice(0, at);
  return /^[A-Za-z0-9._-]{1,64}$/.test(local) ? local : "an operator";
}

/// What the staff channel reads for one change. Only names in the shapes the
/// routes accept (GitHub logins, flags, plans, widget IDs) and numbers go in:
/// never a reason or a notice's text, which are free text and could ping or
/// link anything, and never an email address.
export function staffMessage(
  op: Operator,
  action: LogAction,
  accountId: number | null,
  login: string | null,
  detail: Detail,
): string {
  const who =
    op.login === null
      ? "Someone with the admin secret"
      : `**${operatorName(op.login)}**`;
  const account =
    accountId === null
      ? "everyone"
      : login !== null && GITHUB_LOGIN.test(login)
        ? `\`${login}\` (account ${accountId})`
        : `account ${accountId}`;
  const count = (key: string): string => {
    const value = detail[key];
    return typeof value === "number" ? String(value) : "?";
  };
  // An operator may have no account yet; the row then keeps only their GitHub ID.
  const operatorAccount =
    accountId === null ? `GitHub ID ${count("github_id")}` : account;
  const name = (key: string, shape: RegExp = SAFE_NAME): string => {
    const value = detail[key];
    return typeof value === "string" && shape.test(value)
      ? `\`${value}\``
      : "?";
  };
  const why = (key: string): string =>
    detail[key] ? " (the reason is in the admin panel)" : "";
  const widget = (): string => {
    const version = detail["version"];
    return typeof version === "string"
      ? `${name("id", WIDGET_ID)} ${name("version", VERSION)}`
      : name("id", WIDGET_ID);
  };
  const what = ((): string => {
    switch (action) {
      case "account.create":
        return `made an account for GitHub ID ${count("github_id")}`;
      case "account.delete":
        return `deleted ${account} and all it had`;
      case "flag.grant":
        return `granted the ${name("flag")} flag to ${account}`;
      case "flag.revoke":
        return `took the ${name("flag")} flag from ${account}`;
      case "sessions.close":
        return `signed ${account} out everywhere (${count("closed")} sessions)`;
      case "block":
        return `blocked ${account}${why("reason")}`;
      case "unblock":
        return `unblocked ${account}`;
      case "plan.set":
        return `put ${account} on the ${name("plan")} plan`;
      case "notice.create":
        return `sent a notice to ${account}`;
      case "notice.delete":
        return `took back a notice to ${account}`;
      case "cloud.grant":
        return `granted cloud access to ${account}`;
      case "cloud.decline":
        return `declined the cloud access request of ${account}`;
      case "teams.grant":
        return `granted Teams access to ${account}`;
      case "teams.decline":
        return `declined the Teams access request of ${account}`;
      case "artifacts.grant":
        return `granted artifact sharing to ${account}`;
      case "artifacts.decline":
        return `declined the artifact sharing request of ${account}`;
      case "artifacts.share.remove":
        return `removed a shared artifact of ${account}`;
      case "artifacts.report.close":
        return `closed the reports of a shared artifact of ${account}`;
      case "cloud.machine.sleep":
        return `put the cloud machine ${name("label", MACHINE_LABEL)} of ${account} to sleep`;
      case "cloud.stop_all":
        return `stopped every cloud machine (${count("machines")} stopped)${why("reason")}`;
      case "cloud.resume_all":
        return "let cloud machines wake again";
      case "cloud.hold":
        return `stopped the cloud machines of ${account} (${count("machines")} stopped)${why("reason")}`;
      case "cloud.release":
        return `let the cloud machines of ${account} wake again`;
      case "beta.admit":
        return `admitted ${account} to the ${platformName(detail["platform"])} beta`;
      case "beta.decline":
        return `declined the ${platformName(detail["platform"])} beta sign-up of ${account}`;
      case "beta.invite":
        return `sent ${account} the ${platformName(detail["platform"])} beta invite again`;
      case "operator.totp.add":
        return `set up a sign-in code for ${operatorAccount}`;
      case "operator.totp.replace":
        return `replaced the sign-in code of ${operatorAccount}`;
      case "operator.totp.reset":
        return `reset the sign-in code of ${operatorAccount}`;
      case "widget.list":
        return `listed the widget ${widget()}${detail["signed"] ? ", signed" : ""}`;
      case "widget.pull":
        return `pulled the widget ${widget()}${why("reason")}`;
      case "widget.unpull":
        return `put the widget ${widget()} back`;
      case "widget.report.close":
        return "closed a widget report";
      case "alerts.connect":
        return `connected the Discord alerts to a ${detail["to"] === "channel" ? "channel" : "webhook"}`;
      case "alerts.disconnect":
        return "disconnected the Discord alerts";
      case "alerts.kinds":
        return "changed which alerts Discord gets";
      case "alerts.operator.link":
        return "linked their Discord account";
      case "alerts.operator.unlink":
        return "removed an operator's linked Discord account";
    }
  })();
  return `${who} ${what}${detail["via"] === "discord" ? ", in Discord" : ""}`;
}

/// A flag or plan: the routes only take this shape.
const SAFE_NAME = /^[a-z][a-z0-9_]{0,31}$/;
const MACHINE_LABEL = /^[a-z2-7]{16}$/;

function platformName(platform: unknown): string {
  return platform === "ios"
    ? "iOS"
    : platform === "android"
      ? "Android"
      : "phone app";
}

interface Row {
  id: number;
  at: number;
  operator_id: number | null;
  operator_login: string | null;
  action: string;
  account_id: number | null;
  login: string | null;
  detail: string | null;
}

export async function listLog(env: Env, url: URL): Promise<Response> {
  const query = url.searchParams;
  const limit = query.has("limit")
    ? positive(query.get("limit")!)
    : DEFAULT_LIMIT;
  const before = query.has("before")
    ? positive(query.get("before")!)
    : Number.MAX_SAFE_INTEGER;
  const account = query.has("account_id")
    ? positive(query.get("account_id")!)
    : undefined;
  if (limit === null || limit > MAX_LIMIT)
    return error(400, `limit must be 1 to ${MAX_LIMIT}`);
  if (before === null) return error(400, "before must be an entry ID");
  if (account === null)
    return error(400, "account_id must be a positive integer");

  // One more than asked, to know whether another page follows.
  const rows = await env.DB.prepare(
    `SELECT l.id, l.at, l.operator_id, l.operator_login, l.action, l.account_id, u.login, l.detail
     FROM admin_log l LEFT JOIN accounts u ON u.id = l.account_id
     WHERE l.id < ?1 AND (?2 IS NULL OR l.account_id = ?2)
     ORDER BY l.id DESC LIMIT ?3`,
  )
    .bind(before, account ?? null, limit + 1)
    .all<Row>();
  const page = rows.results.slice(0, limit);
  return Response.json({
    entries: page.map((row) => ({
      ...row,
      detail: row.detail === null ? null : (JSON.parse(row.detail) as unknown),
    })),
    next: rows.results.length > limit ? page[page.length - 1]!.id : null,
  });
}

/// A positive integer from a query value, or null.
function positive(text: string): number | null {
  const n = NUMERIC_ID.test(text) ? Number(text) : NaN;
  return Number.isSafeInteger(n) ? n : null;
}
