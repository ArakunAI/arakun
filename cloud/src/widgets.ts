// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The community widget index the Marketplace lists, and the reports people
// send from it. The format and the rules are in
// docs/superpowers/specs/2026-11-27-community-widgets-design.md.
//
//   GET  /widgets             → { widgets: [listing with its versions, newest first] }
//   POST /widgets/report      { id, version, reason } → 202
//   POST /widgets/installed   { id } → 204, counts an install
//   POST /widgets/submit, GET /widgets/mine → an author's submissions (widget_submit.ts)
//
// The index is public and needs no sign-in, like the Marketplace. An author
// submits a version, which is listed at once as Not verified; a person at
// Arakun reviews it, approves (signs) or rejects it, and decides each report,
// through the admin routes at the bottom (see admin.ts). A rejected version
// leaves the index. The app checks the signature itself: the Worker never
// says "verified".
//
// A report and an install count need no sign-in either, so each client IP
// gets a few a minute, on the feedback limit with keys of their own.

import { record, type Operator } from "./admin_log";
import { parseSecretKey, sign, verify } from "./minisign";
import { needLines, parseManifest } from "./widget_manifest";
import { widgetSubmissions } from "./widget_submit";
import { GITHUB_ID_OF, error, isObject, jsonBody, now, type Env } from "./util";

/// `<author>/<name>`, as `manifest::check_id` in the app takes it.
export const WIDGET_ID = /^[a-z0-9][a-z0-9-]{0,38}\/[a-z0-9][a-z0-9-]{0,63}$/;
/// Semver without build metadata, as `manifest::check_version` takes it.
export const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.-]+)?$/;
const COMMIT = /^[0-9a-f]{40}$/;
const HASH = /^[0-9a-f]{64}$/;
const REPOSITORY = /^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
/// What the Report menu in the app offers.
export const REASONS = ["misleading", "harmful", "broken", "copied", "other"] as const;
/// The files the index carries for the needs and the preview.
export const FILES = ["widget.toml", "main.rhai", "sample.json"] as const;
/// The app refuses widget files over 512 KB in all; these three are less.
const MAX_FILES = 512 * 1024;
const MAX_TEXT = 500;
const MAX_SIGNATURE = 1024;
const MAX_BODY = 4096;
const MAX_LISTING = MAX_FILES * 2 + 16 * 1024;

interface ListingRow {
  id: string;
  name: string;
  about: string;
  license: string;
  repository: string;
  installs: number;
  pulled_reason: string | null;
}

interface VersionRow {
  widget_id: string;
  version: string;
  commit_sha: string;
  published_at: number;
  hash: string;
  files: string;
  signature: string | null;
  pulled_reason: string | null;
}

/// The answer for a public /widgets route, or null when the path is not one.
export async function widgets(request: Request, env: Env, url: URL): Promise<Response | null> {
  const route = `${request.method} ${url.pathname}`;
  if (route === "GET /widgets") return index(env);
  if (route === "POST /widgets/report") return report(request, env);
  if (route === "POST /widgets/installed") return installed(request, env);
  const submission = await widgetSubmissions(request, env, route);
  if (submission) return submission;
  if (url.pathname === "/widgets" || url.pathname.startsWith("/widgets/")) return error(404, "not found");
  return null;
}

/// Every listing with its versions, newest first. Only the newest version
/// that is not pulled carries its files: the Marketplace shows that one.
/// A pulled version stays in, with its reason, so the app stops it.
async function index(env: Env): Promise<Response> {
  const db = env.DB;
  const [listings, versions] = await db.batch([
    db.prepare("SELECT id, name, about, license, repository, installs, pulled_reason FROM widgets ORDER BY installs DESC, id"),
    // A rejected version was refused a listing; a pulled one stays, so the
    // app stops it.
    db.prepare("SELECT * FROM widget_versions WHERE state != 'rejected' ORDER BY widget_id, published_at DESC, version DESC"),
  ]);
  const byWidget = new Map<string, VersionRow[]>();
  for (const v of versions!.results as unknown as VersionRow[]) {
    const list = byWidget.get(v.widget_id) ?? [];
    list.push(v);
    byWidget.set(v.widget_id, list);
  }
  const out = (listings!.results as unknown as ListingRow[]).flatMap((w) => {
    const vs = byWidget.get(w.id) ?? [];
    if (vs.length === 0) return [];
    const current = w.pulled_reason ? undefined : vs.find((v) => !v.pulled_reason);
    return [
      {
        id: w.id,
        name: w.name,
        author: w.id.split("/")[0],
        about: w.about,
        license: w.license,
        repository: w.repository,
        installs: w.installs,
        pulled: w.pulled_reason,
        versions: vs.map((v) => ({
          version: v.version,
          commit: v.commit_sha,
          date: v.published_at,
          hash: v.hash,
          signature: v.signature,
          pulled: v.pulled_reason,
        })),
        files: current ? { version: current.version, ...(JSON.parse(current.files) as Record<string, string>) } : null,
      },
    ];
  });
  return Response.json({ widgets: out });
}

/// One client IP's turn on the feedback limit, under a key of its own.
async function limited(request: Request, env: Env, what: string): Promise<Response | null> {
  const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
  try {
    if ((await env.FEEDBACK_LIMIT.limit({ key: `${what}:${ip}` })).success) return null;
  } catch (e) {
    console.error(`${what} limit failed:`, e);
    return error(503, "the server could not check the request: try again");
  }
  return error(429, "too many requests, try again in a minute");
}

async function report(request: Request, env: Env): Promise<Response> {
  const stop = await limited(request, env, "widget-report");
  if (stop) return stop;
  const body = await jsonBody(request, MAX_BODY);
  if (!isObject(body)) return error(400, "expected a JSON object");
  const { id, version, reason } = body;
  if (typeof id !== "string" || !WIDGET_ID.test(id)) return error(400, "id must be <author>/<name>");
  if (typeof version !== "string" || !VERSION.test(version)) return error(400, "version must be a version");
  if (typeof reason !== "string" || !(REASONS as readonly string[]).includes(reason)) {
    return error(400, `reason must be one of ${REASONS.join(", ")}`);
  }
  const known = await env.DB.prepare("SELECT 1 FROM widget_versions WHERE widget_id = ? AND version = ?").bind(id, version).first();
  if (!known) return error(404, "no such widget version");
  await env.DB.prepare("INSERT INTO widget_reports (widget_id, version, reason, created_at) VALUES (?, ?, ?, ?)")
    .bind(id, version, reason, now())
    .run();
  return Response.json({ ok: true }, { status: 202 });
}

async function installed(request: Request, env: Env): Promise<Response> {
  const stop = await limited(request, env, "widget-install");
  if (stop) return stop;
  const body = await jsonBody(request, MAX_BODY);
  if (!isObject(body) || typeof body["id"] !== "string" || !WIDGET_ID.test(body["id"])) {
    return error(400, "expected { id: <author>/<name> }");
  }
  const result = await env.DB.prepare("UPDATE widgets SET installs = installs + 1 WHERE id = ?").bind(body["id"]).run();
  if (result.meta.changes === 0) return error(404, "no such widget");
  return new Response(null, { status: 204 });
}

// The operator's side, called from admin.ts:
//
//   PUT    /admin/widgets/<author>/<name>/<version>       → lists a version, { name, about, license, repository, commit, hash, files, signature? }
//   PUT    /admin/widgets/<author>/<name>[/<version>]/pull → pulls it, { reason }
//   DELETE /admin/widgets/<author>/<name>[/<version>]/pull → lists it again
//   GET    /admin/widgets/reports                         → reports, open ones first
//   PUT    /admin/widgets/reports/<id>/close              → marks one decided
//   GET    /admin/widgets/versions?state=                 → versions with what the reviewer reads (Review below)
//   PUT    /admin/widgets/<author>/<name>/<version>/approve → signs it with the widget key: Verified
//   PUT    /admin/widgets/<author>/<name>/<version>/reject  → refuses it, back to the author, { reason }
//
// `state` is "pending" (the default: Not verified and not pulled, oldest
// first: the review queue), "verified", "rejected", "pulled" or "all" (newest
// first). Approve and reject answer the version as the list shows it.
//
// Approve signs `arakun-widget-v1\n<id>\n<version>\n<commit>\n<hash>\n`, what
// the app checks (`signed_text` in src/extensions_view/widget_index.rs), with
// the minisign key in the Worker secret WIDGET_SIGNING_KEY. The commit and
// the hash are the ones the Worker read from GitHub, so an operator can't
// sign anything else. Without the secret, approve answers 503.

const VERSION_PATH = /^\/admin\/widgets\/([^/]+\/[^/]+)\/([^/]+)$/;
const DECIDE_PATH = /^\/admin\/widgets\/([^/]+\/[^/]+)\/([^/]+)\/(approve|reject)$/;
const PULL_PATH = /^\/admin\/widgets\/([^/]+\/[^/]+?)(?:\/([^/]+))?\/pull$/;
const CLOSE_PATH = /^\/admin\/widgets\/reports\/([1-9][0-9]{0,15})\/close$/;

/// The answer for an /admin/widgets route, or null when the path is not one.
/// The caller has checked the admin secret.
export async function adminWidgets(request: Request, env: Env, url: URL, op: Operator): Promise<Response | null> {
  const path = url.pathname;
  if (!path.startsWith("/admin/widgets/")) return null;
  if (path === "/admin/widgets/reports" && request.method === "GET") return listReports(env);
  if (path === "/admin/widgets/versions" && request.method === "GET") return listVersions(env, url);
  const close = CLOSE_PATH.exec(path);
  if (close && request.method === "PUT") return closeReport(env, op, Number(close[1]));
  const pull = PULL_PATH.exec(path);
  if (pull && (request.method === "PUT" || request.method === "DELETE")) {
    return setPulled(request, env, op, pull[1]!, pull[2] ?? null);
  }
  const decide = DECIDE_PATH.exec(path);
  if (decide && request.method === "PUT") {
    return decide[3] === "approve" ? approve(env, op, decide[1]!, decide[2]!) : reject(request, env, op, decide[1]!, decide[2]!);
  }
  const version = VERSION_PATH.exec(path);
  if (version && request.method === "PUT") return listVersion(request, env, op, version[1]!, version[2]!);
  return error(404, "not found");
}

function text(v: unknown, max: number): string | null {
  if (typeof v !== "string") return null;
  const t = v.trim();
  return t.length > 0 && t.length <= max ? t : null;
}

/// Adds a version, or replaces one, as when it is signed after review. The
/// listing takes the newest name, about, license and repository.
async function listVersion(request: Request, env: Env, op: Operator, id: string, version: string): Promise<Response> {
  if (!WIDGET_ID.test(id)) return error(400, "the id must be <author>/<name>");
  if (!VERSION.test(version)) return error(400, "the version must be semver, such as 0.4.1");
  const body = await jsonBody(request, MAX_LISTING);
  if (!isObject(body)) return error(400, "expected a JSON object");
  const name = text(body["name"], 100);
  const about = text(body["about"], MAX_TEXT);
  const license = text(body["license"], 100);
  if (!name || !about || !license) return error(400, "name, about and license must be short text");
  const repository = body["repository"];
  if (typeof repository !== "string" || !REPOSITORY.test(repository)) return error(400, "repository must be https://github.com/<owner>/<name>");
  const commit = body["commit"];
  if (typeof commit !== "string" || !COMMIT.test(commit)) return error(400, "commit must be a full commit");
  const hash = body["hash"];
  if (typeof hash !== "string" || !HASH.test(hash)) return error(400, "hash must be the SHA-256 of the files, in lowercase hex");
  const files = body["files"];
  if (!isObject(files)) return error(400, `files must have ${FILES.join(", ")}`);
  let size = 0;
  const kept: Record<string, string> = {};
  for (const f of FILES) {
    const t = files[f];
    if (typeof t !== "string") return error(400, `files must have ${FILES.join(", ")}`);
    size += t.length;
    kept[f] = t;
  }
  if (size > MAX_FILES) return error(400, "the files take more than 512 KB");
  const signature = body["signature"] ?? null;
  if (signature !== null && (typeof signature !== "string" || signature.length > MAX_SIGNATURE)) {
    return error(400, "signature must be a minisign signature");
  }
  const db = env.DB;
  const t = now();
  await db.batch([
    db
      .prepare(
        `INSERT INTO widgets (id, name, about, license, repository, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (id) DO UPDATE SET name = ?2, about = ?3, license = ?4, repository = ?5, updated_at = ?6`,
      )
      .bind(id, name, about, license, repository, t),
    db
      .prepare(
        `INSERT INTO widget_versions (widget_id, version, commit_sha, published_at, hash, files, signature, state, reviewed_by, reviewed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (widget_id, version) DO UPDATE SET commit_sha = ?3, hash = ?5, files = ?6, signature = ?7, state = ?8, reason = NULL,
           reviewed_by = ?9, reviewed_at = ?10`,
      )
      .bind(
        id,
        version,
        commit,
        t,
        hash,
        JSON.stringify(kept),
        signature,
        signature === null ? "not_verified" : "verified",
        signature === null ? null : op.login,
        signature === null ? null : t,
      ),
  ]);
  await record(env, op, "widget.list", null, { id, version, signed: signature === null ? 0 : 1 });
  return Response.json({ id, version, verified: signature !== null });
}

async function setPulled(request: Request, env: Env, op: Operator, id: string, version: string | null): Promise<Response> {
  if (!WIDGET_ID.test(id)) return error(400, "the id must be <author>/<name>");
  let reason: string | null = null;
  if (request.method === "PUT") {
    const body = await jsonBody(request, MAX_BODY);
    reason = isObject(body) ? text(body["reason"], MAX_TEXT) : null;
    if (!reason) return error(400, `expected { reason } of at most ${MAX_TEXT} characters`);
  }
  const result = version
    ? await env.DB.prepare("UPDATE widget_versions SET pulled_reason = ?1, pulled_by = ?2, pulled_at = ?3 WHERE widget_id = ?4 AND version = ?5")
        .bind(reason, reason ? op.login : null, reason ? now() : null, id, version)
        .run()
    : await env.DB.prepare("UPDATE widgets SET pulled_reason = ? WHERE id = ?").bind(reason, id).run();
  if (result.meta.changes === 0) return error(404, "no such widget");
  await record(env, op, reason ? "widget.pull" : "widget.unpull", null, { id, version, reason });
  return new Response(null, { status: 204 });
}

async function listReports(env: Env): Promise<Response> {
  const { results } = await env.DB.prepare(
    "SELECT id, widget_id, version, reason, created_at, closed_at, closed_by FROM widget_reports ORDER BY closed_at IS NOT NULL, created_at DESC LIMIT 200",
  ).all();
  return Response.json({ reports: results });
}

async function closeReport(env: Env, op: Operator, id: number): Promise<Response> {
  const result = await env.DB.prepare("UPDATE widget_reports SET closed_at = ?, closed_by = ? WHERE id = ? AND closed_at IS NULL")
    .bind(now(), op.login, id)
    .run();
  if (result.meta.changes === 0) return error(404, "no such open report");
  await record(env, op, "widget.report.close", null, { report: id });
  return new Response(null, { status: 204 });
}

// Review: what the admin panel's Widgets screen shows for each version.

interface ReviewRow {
  widget_id: string;
  version: string;
  name: string;
  repository: string;
  widget_pulled: string | null;
  commit_sha: string;
  hash: string;
  files: string;
  sizes: string | null;
  state: "not_verified" | "verified" | "rejected";
  reason: string | null;
  pulled_reason: string | null;
  published_at: number;
  submitted_by: number | null;
  account_login: string | null;
  github_id: number | null;
  author_login: string | null;
  author_relation: string | null;
  tag: string | null;
  reviewed_by: string | null;
  reviewed_at: number | null;
  pulled_by: string | null;
  pulled_at: number | null;
}

/// Each version carries its files, so a page is short.
const REVIEW_PAGE = 50;
const REVIEW_STATES = ["pending", "verified", "rejected", "pulled", "all"] as const;
const REVIEW_SELECT = `SELECT v.widget_id, v.version, w.name, w.repository, w.pulled_reason AS widget_pulled, v.commit_sha, v.hash, v.files, v.sizes,
    v.state, v.reason, v.pulled_reason, v.published_at, v.submitted_by, a.login AS account_login, ${GITHUB_ID_OF("v.submitted_by")} AS github_id,
    v.author_login, v.author_relation, v.tag, v.reviewed_by, v.reviewed_at, v.pulled_by, v.pulled_at
  FROM widget_versions v JOIN widgets w ON w.id = v.widget_id LEFT JOIN accounts a ON a.id = v.submitted_by`;

function review(r: ReviewRow) {
  const files = JSON.parse(r.files) as Record<string, string>;
  const parsed = parseManifest(files["widget.toml"] ?? "");
  return {
    id: r.widget_id,
    version: r.version,
    name: r.name,
    repository: r.repository,
    tag: r.tag,
    commit: r.commit_sha,
    hash: r.hash,
    state: r.state,
    reason: r.reason,
    pulled: r.pulled_reason ?? r.widget_pulled,
    submitted_at: r.published_at,
    account_id: r.submitted_by,
    account_login: r.account_login,
    github_id: r.github_id,
    author_login: r.author_login,
    author_relation: r.author_relation,
    reviewed_by: r.reviewed_by,
    reviewed_at: r.reviewed_at,
    pulled_by: r.pulled_by,
    pulled_at: r.pulled_at,
    sizes: r.sizes === null ? null : (JSON.parse(r.sizes) as Record<string, number>),
    // An operator's listing was never checked: say so rather than guess.
    needs: parsed.ok ? needLines(parsed.manifest.needs) : null,
    manifest_error: parsed.ok ? null : parsed.error,
    files,
  };
}

async function listVersions(env: Env, url: URL): Promise<Response> {
  const state = url.searchParams.get("state") ?? "pending";
  if (!(REVIEW_STATES as readonly string[]).includes(state)) return error(400, `state must be one of ${REVIEW_STATES.join(", ")}`);
  const where = {
    pending: "v.state = 'not_verified' AND v.pulled_reason IS NULL AND w.pulled_reason IS NULL",
    verified: "v.state = 'verified' AND v.pulled_reason IS NULL AND w.pulled_reason IS NULL",
    rejected: "v.state = 'rejected' AND v.pulled_reason IS NULL AND w.pulled_reason IS NULL",
    pulled: "(v.pulled_reason IS NOT NULL OR w.pulled_reason IS NOT NULL)",
    all: "1 = 1",
  }[state as (typeof REVIEW_STATES)[number]];
  // The queue is first come, first reviewed; the rest are newest first.
  const order = state === "pending" ? "v.published_at, v.widget_id, v.version" : "v.published_at DESC, v.widget_id, v.version";
  const { results } = await env.DB.prepare(`${REVIEW_SELECT} WHERE ${where} ORDER BY ${order} LIMIT ${REVIEW_PAGE}`).all<ReviewRow>();
  return Response.json(results.map(review));
}

async function reviewed(env: Env, id: string, version: string): Promise<ReviewRow | null> {
  return env.DB.prepare(`${REVIEW_SELECT} WHERE v.widget_id = ? AND v.version = ?`).bind(id, version).first<ReviewRow>();
}

/// What the app checks a signature over (`signed_text` in widget_index.rs).
export function signedText(id: string, version: string, commit: string, hash: string): string {
  return `arakun-widget-v1\n${id}\n${version}\n${commit}\n${hash}\n`;
}

async function approve(env: Env, op: Operator, id: string, version: string): Promise<Response> {
  if (!WIDGET_ID.test(id) || !VERSION.test(version)) return error(404, "no such widget version");
  const row = await reviewed(env, id, version);
  if (!row) return error(404, "no such widget version");
  if (row.pulled_reason || row.widget_pulled) return error(409, "it is pulled: list it again before approving it");
  if (!env.WIDGET_SIGNING_KEY) return error(503, "the widget key is not set up (WIDGET_SIGNING_KEY)");
  let signature: string;
  try {
    const key = parseSecretKey(env.WIDGET_SIGNING_KEY);
    const message = new TextEncoder().encode(signedText(id, version, row.commit_sha, row.hash));
    signature = await sign(key, message, `arakun widget ${id} ${version}`);
    // A key whose halves don't match signs what no app accepts.
    if (!(await verify(key, message, signature))) throw new Error("the widget key's halves do not match");
  } catch (e) {
    // The message says what is wrong with the key, never any of it.
    const why = e instanceof Error ? e.message : "the widget key can't be used";
    console.error("widget signing failed:", why);
    return error(503, why);
  }
  // Only the commit and hash that were signed: a version sent again since
  // keeps its own state.
  const result = await env.DB.prepare(
    `UPDATE widget_versions SET signature = ?1, state = 'verified', reason = NULL, reviewed_by = ?2, reviewed_at = ?3
     WHERE widget_id = ?4 AND version = ?5 AND commit_sha = ?6 AND hash = ?7 AND pulled_reason IS NULL`,
  )
    .bind(signature, op.login, now(), id, version, row.commit_sha, row.hash)
    .run();
  if (result.meta.changes === 0) return error(409, "the version changed while it was signed: look again");
  await record(env, op, "widget.approve", row.submitted_by, { id, version, commit: row.commit_sha });
  return Response.json(review((await reviewed(env, id, version))!));
}

async function reject(request: Request, env: Env, op: Operator, id: string, version: string): Promise<Response> {
  if (!WIDGET_ID.test(id) || !VERSION.test(version)) return error(404, "no such widget version");
  const body = await jsonBody(request, MAX_BODY);
  const reason = isObject(body) ? text(body["reason"], MAX_TEXT) : null;
  if (!reason) return error(400, `expected { reason } of at most ${MAX_TEXT} characters`);
  const result = await env.DB.prepare(
    `UPDATE widget_versions SET state = 'rejected', signature = NULL, reason = ?1, reviewed_by = ?2, reviewed_at = ?3
     WHERE widget_id = ?4 AND version = ?5`,
  )
    .bind(reason, op.login, now(), id, version)
    .run();
  if (result.meta.changes === 0) return error(404, "no such widget version");
  const row = (await reviewed(env, id, version))!;
  await record(env, op, "widget.reject", row.submitted_by, { id, version, reason });
  return Response.json(review(row));
}
