// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Reports about a shared artifact, from the Report button in the bar above it.
//
//   POST /artifacts/report  { id, reason, note? } → 202
//
// The page is on the artifacts Worker (cloud/artifacts), which passes the
// report on. It needs no sign-in, so each client IP gets a few a minute, on
// the feedback limit with a key of its own.
//
// An operator sees a shared artifact only here: nothing lists the ones nobody
// reported. The routes are behind the admin door (admin.ts):
//
//   GET /admin/artifacts/reports                    → { reports, open }, open ones first, then the newest
//   PUT /admin/artifacts/shares/<id>/reports/close  → 204; marks every open report of the artifact decided
//
// Removing the artifact (artifact_shares.ts) takes its reports with it.

import { record, type Operator } from "./admin_log";
import { SHARE_ID, removeShare, shareOrigin } from "./artifact_shares";
import { alertDiscord } from "./discord_alerts";
import { report as reportError } from "./telemetry";
import { error, isObject, jsonBody, now, type Env } from "./util";

/// What the Report dialog offers (cloud/artifacts/src/api.ts), and how a post
/// in Discord says it.
const REASONS = {
  misleading: "misleading",
  harmful: "harmful or illegal",
  private: "private information",
  copied: "copied work",
  other: "something else",
} as const;
export const MAX_NOTE = 500;
const MAX_BODY = 4096;
/// The operator's list stops here.
const MAX_LIST = 200;
const NO_SHARE = "no such shared artifact";

/// The answer for POST /artifacts/report, or null for another route.
export async function artifactReports(request: Request, env: Env, url: URL, ctx: ExecutionContext): Promise<Response | null> {
  if (url.pathname !== "/artifacts/report" || request.method !== "POST") return null;
  const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
  try {
    if (!(await env.FEEDBACK_LIMIT.limit({ key: `artifact-report:${ip}` })).success) return error(429, "too many requests, try again in a minute");
  } catch (e) {
    reportError("artifact report limit failed", e);
    return error(503, "the server could not check the request: try again");
  }
  const body = await jsonBody(request, MAX_BODY);
  if (!isObject(body)) return error(400, "expected a JSON object");
  const { id, reason } = body;
  if (typeof id !== "string" || !SHARE_ID.test(id)) return error(404, NO_SHARE);
  if (typeof reason !== "string" || !Object.hasOwn(REASONS, reason)) return error(400, `reason must be one of ${Object.keys(REASONS).join(", ")}`);
  const given = body["note"] ?? "";
  const note = typeof given === "string" ? given.trim() : null;
  if (note === null || Array.from(note).length > MAX_NOTE) return error(400, `note must be text of at most ${MAX_NOTE} characters`);
  // Checked in the statement that writes, so a share removed meanwhile is a 404.
  const report = await env.DB.prepare(
    `INSERT INTO artifact_reports (share_id, reason, note, created_at)
     SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM artifact_shares WHERE id = ?1) RETURNING id`,
  )
    .bind(id, reason, note || null, now())
    .first<number>("id");
  if (report === null) return error(404, NO_SHARE);
  ctx.waitUntil(tellOperators(env, id, report, REASONS[reason as keyof typeof REASONS]));
  return Response.json({ ok: true }, { status: 202 });
}

/// Only the first open report of an artifact is posted: many reports of one
/// cannot flood the channel. The post has no title, note or link of it: those
/// are a person's words and page.
async function tellOperators(env: Env, id: string, report: number, reason: string): Promise<void> {
  const open = await env.DB.prepare("SELECT COUNT(*) AS every, MIN(id) FILTER (WHERE share_id = ?) AS first FROM artifact_reports WHERE closed_at IS NULL")
    .bind(id)
    .first<{ every: number; first: number | null }>();
  if (open?.first !== report) return;
  await alertDiscord(env, "artifacts", {
    title: "Shared artifact reported",
    text: `Reason: ${reason}\nOpen reports: ${open.every}`,
    page: "/artifact-reports",
    decide: [
      { id: `artifact.close:${id}`, label: "Close reports", main: true },
      { id: `artifact.remove:${id}`, label: "Remove artifact" },
    ],
  });
}

const CLOSE_PATH = /^\/admin\/artifacts\/shares\/([^/]+)\/reports\/close$/;

/// The operator's side, called from admin.ts. Null when the path is not one.
export async function adminArtifactReports(request: Request, env: Env, url: URL, ctx: ExecutionContext, op: Operator): Promise<Response | null> {
  if (url.pathname === "/admin/artifacts/reports" && request.method === "GET") return list(env);
  const close = CLOSE_PATH.exec(url.pathname);
  if (close && request.method === "PUT") {
    return (await closeArtifactReports(env, ctx, op, close[1]!)) > 0 ? new Response(null, { status: 204 }) : error(404, "no open report of this artifact");
  }
  return null;
}

async function list(env: Env): Promise<Response> {
  const base = shareOrigin(env) ?? "";
  const { results } = await env.DB.prepare(
    `SELECT r.id, r.share_id, r.reason, r.note, r.created_at, r.closed_at, r.closed_by, s.title, s.account_id, u.login
     FROM artifact_reports r JOIN artifact_shares s ON s.id = r.share_id JOIN accounts u ON u.id = s.account_id
     ORDER BY r.closed_at IS NOT NULL, r.created_at DESC, r.id DESC LIMIT ?`,
  )
    .bind(MAX_LIST)
    .all<{ share_id: string }>();
  // Counted apart: the list stops at MAX_LIST, and the panel's counts must not.
  const open = await env.DB.prepare("SELECT COUNT(*) AS n FROM artifact_reports WHERE closed_at IS NULL").first<number>("n");
  return Response.json({ reports: results.map((r) => ({ ...r, url: `${base}/${r.share_id}` })), open: open ?? 0 });
}

/// Closes every open report of an artifact, and answers how many there were.
export async function closeArtifactReports(env: Env, ctx: ExecutionContext, op: Operator, id: string): Promise<number> {
  const closed = await env.DB.prepare("UPDATE artifact_reports SET closed_at = ?, closed_by = ? WHERE share_id = ? AND closed_at IS NULL")
    .bind(now(), op.login, id)
    .run();
  const reports = closed.meta.changes;
  if (reports === 0) return 0;
  const owner = await env.DB.prepare("SELECT account_id FROM artifact_shares WHERE id = ?").bind(id).first<number>("account_id");
  await record(env, ctx, op, "artifacts.report.close", owner, { share_id: id, reports });
  return reports;
}

/// Removes a reported artifact, and says whether it did: not when it is gone
/// already or its reports were decided.
export async function removeReported(env: Env, ctx: ExecutionContext, op: Operator, id: string): Promise<boolean> {
  const open = await env.DB.prepare("SELECT 1 FROM artifact_reports WHERE share_id = ? AND closed_at IS NULL").bind(id).first();
  return open !== null && (await removeShare(env, ctx, op, id));
}
