// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Artifacts shared by link. An artifact is one HTML page an agent made in
// Arakun; the app exports it as a single file and sends it here. The answer is
// a link with a random ID, `<ARTIFACTS_ORIGIN>/<id>`, that anyone can open
// without signing in.
//
//   POST   /artifacts/shares?title=<title>  the page as the body → 201 share
//          (408 when the page takes over two minutes to arrive, 409 when the
//          share was removed while it uploaded)
//   GET    /artifacts/shares                → { shares: [share], limit }, newest first
//   DELETE /artifacts/shares/<id>           → 204; the link stops working
//
// A share is { id, url, title, size, created_at }.
//
// This Worker knows the account, so it writes: the page into the R2 bucket
// ARTIFACTS under the ID, and a row in `artifact_shares` that says whose it
// is. The artifacts Worker (cloud/artifacts), on a host of its own, only reads
// the bucket. It has no database, no session and no secret, so a shared page,
// which is script we did not write, runs next to nothing worth taking.
//
// Sharing needs the `artifacts` flag, given by hand for now: an account asks
// at /artifacts/access (access_requests.ts). Later it comes with the paid
// plans. Without the flag the answer is a 403 whose `error` is
// ACCESS_REQUIRED, for the app to offer asking. Listing and removing need no
// flag: an account that lost it can still take its pages down.

import { record, type Operator } from "./admin_log";
import { ARTIFACTS_FLAG } from "./access_requests";
import { session } from "./auth";
import {
  BodyTimeout,
  NUMERIC_ID,
  bodyBytes,
  error,
  now,
  type Env,
} from "./util";
import { report } from "./telemetry";

/// The `error` of a refusal for want of the `artifacts` flag.
export const ACCESS_REQUIRED = "access required";
/// The largest page. The artifact kit alone is over 1 MB once written into
/// the page, and pictures are written in as base64.
export const MAX_PAGE = 10 * 1024 * 1024;
/// How many pages one account may have shared at a time.
export const MAX_SHARES = 100;
export const MAX_TITLE = 200;
/// How long the whole page has to arrive. 10 MB over a slow line takes a
/// while; a client that only trickles bytes is cut off.
export const UPLOAD_DEADLINE_MS = 120_000;
/// The operator's list stops here.
const MAX_LIST = 500;
const ALPHABET = "abcdefghijklmnopqrstuvwxyz234567";
/// The ID in a link, as cloud/artifacts/worker/index.ts takes it.
export const SHARE_ID = /^[a-z2-7]{24}$/;
const NOT_SET_UP = "sharing artifacts is not set up on this server";

interface ShareRow {
  id: string;
  title: string;
  size: number;
  created_at: number;
}

/// 24 characters of base32: 120 random bits, so a link cannot be guessed.
export function newShareId(): string {
  // 256 is a multiple of 32, so the low five bits are uniform.
  return Array.from(
    crypto.getRandomValues(new Uint8Array(24)),
    (b) => ALPHABET[b & 31],
  ).join("");
}

function shareJson(origin: string, r: ShareRow) {
  return {
    id: r.id,
    url: `${origin}/${r.id}`,
    title: r.title,
    size: r.size,
    created_at: r.created_at,
  };
}

/// The origin links start with, without a slash at the end, or null.
export function shareOrigin(env: Env): string | null {
  if (!env.ARTIFACTS_ORIGIN) return null;
  // A loop, not /\/+$/: that regex restarts at every slash of a long run.
  let end = env.ARTIFACTS_ORIGIN.length;
  while (end > 0 && env.ARTIFACTS_ORIGIN[end - 1] === "/") end--;
  return env.ARTIFACTS_ORIGIN.slice(0, end);
}

/// The answer for /artifacts/shares, or null when the path is not under it.
export async function artifactShares(
  request: Request,
  env: Env,
  url: URL,
): Promise<Response | null> {
  const { pathname } = url;
  if (pathname === "/artifacts/shares") {
    if (request.method === "POST") return share(request, env, url);
    if (request.method === "GET") return list(request, env);
    return error(404, "not found");
  }
  const one = /^\/artifacts\/shares\/([^/]+)$/.exec(pathname);
  if (one && request.method === "DELETE") return remove(request, env, one[1]!);
  if (pathname === "/artifacts" || pathname.startsWith("/artifacts/"))
    return error(404, "not found");
  return null;
}

/// The title as it is kept: one line, no control characters, at most
/// MAX_TITLE characters.
export function cleanTitle(text: string | null): string {
  const title = (text ?? "").replace(/[\u0000-\u001f\u007f]+/g, " ").trim();
  return Array.from(title).slice(0, MAX_TITLE).join("") || "Untitled";
}

async function share(request: Request, env: Env, url: URL): Promise<Response> {
  const s = await session(request, env, { flag: ARTIFACTS_FLAG });
  if (!s) return error(401, "not signed in");
  if (s.blocked) return error(403, "blocked");
  if (!s.flagged) return error(403, ACCESS_REQUIRED);
  const base = shareOrigin(env);
  if (!env.ARTIFACTS || !base) return error(503, NOT_SET_UP);
  let limited: boolean;
  try {
    limited = !(
      await env.ARTIFACT_SHARE_LIMIT.limit({ key: String(s.accountId) })
    ).success;
  } catch (e) {
    report("artifact share limit failed", e);
    return error(503, "the server could not check the request: try again");
  }
  if (limited) return error(429, "too many requests, try again in a minute");

  let page: Uint8Array<ArrayBuffer> | null;
  try {
    page = await bodyBytes(request, MAX_PAGE, UPLOAD_DEADLINE_MS);
  } catch (e) {
    if (e instanceof BodyTimeout)
      return error(408, "the upload took too long: try again");
    throw e;
  }
  if (page === null)
    return error(413, `the page is over ${MAX_PAGE / (1024 * 1024)} MB`);
  if (page.byteLength === 0) return error(400, "expected the page as the body");

  const row: ShareRow = {
    id: newShareId(),
    title: cleanTitle(url.searchParams.get("title")),
    size: page.byteLength,
    created_at: now(),
  };
  // The limit is checked in the statement that writes, so two uploads at once
  // cannot both take the last place. So is the session: deleting the account
  // ends its sessions first, so no share lands after it read what to remove.
  const inserted = await env.DB.prepare(
    `INSERT INTO artifact_shares (id, account_id, title, size, created_at)
     SELECT ?1, ?2, ?3, ?4, ?5
     WHERE (SELECT count(*) FROM artifact_shares WHERE account_id = ?2) < ?6
       AND EXISTS (SELECT 1 FROM sessions WHERE token_hash = ?7)`,
  )
    .bind(
      row.id,
      s.accountId,
      row.title,
      row.size,
      row.created_at,
      MAX_SHARES,
      s.hash,
    )
    .run();
  if (
    inserted.meta.changes === 0 &&
    !(await env.DB.prepare("SELECT 1 FROM sessions WHERE token_hash = ?")
      .bind(s.hash)
      .first())
  )
    return error(401, "not signed in");
  if (inserted.meta.changes === 0)
    return error(
      409,
      `you have ${MAX_SHARES} shared artifacts, which is the most: remove one first`,
    );
  try {
    await env.ARTIFACTS.put(row.id, page, {
      httpMetadata: { contentType: "text/html; charset=utf-8" },
      // Encoded: metadata travels as headers, which take no other characters.
      customMetadata: {
        title: encodeURIComponent(row.title),
        created_at: String(row.created_at),
      },
    });
  } catch (e) {
    // No row without its page: the link would show nothing and still count.
    await env.DB.prepare("DELETE FROM artifact_shares WHERE id = ?")
      .bind(row.id)
      .run();
    throw e;
  }
  // The row is listed from the moment it is written, so the account's phone
  // or an operator may have removed the share while the page was on its way.
  // Their delete found no page then, and this write would bring it back with
  // no row: open to anyone with the link, and in no list.
  const kept = await env.DB.prepare(
    "SELECT 1 FROM artifact_shares WHERE id = ?",
  )
    .bind(row.id)
    .first();
  if (!kept) {
    await env.ARTIFACTS.delete(row.id);
    return error(409, "the shared artifact was removed while it uploaded");
  }
  return Response.json(shareJson(base, row), { status: 201 });
}

async function list(request: Request, env: Env): Promise<Response> {
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  const base = shareOrigin(env);
  if (!base) return error(503, NOT_SET_UP);
  const rows = await env.DB.prepare(
    "SELECT id, title, size, created_at FROM artifact_shares WHERE account_id = ? ORDER BY created_at DESC, id",
  )
    .bind(s.accountId)
    .all<ShareRow>();
  return Response.json({
    shares: rows.results.map((r) => shareJson(base, r)),
    limit: MAX_SHARES,
  });
}

async function remove(
  request: Request,
  env: Env,
  id: string,
): Promise<Response> {
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  if (!env.ARTIFACTS) return error(503, NOT_SET_UP);
  // Another account's share is as absent as one that never was.
  const row = SHARE_ID.test(id)
    ? await env.DB.prepare(
        "SELECT 1 FROM artifact_shares WHERE id = ? AND account_id = ?",
      )
        .bind(id, s.accountId)
        .first()
    : null;
  if (!row) return error(404, "no such shared artifact");
  await drop(env.ARTIFACTS, env, id);
  return new Response(null, { status: 204 });
}

/// The page first, so the link is dead even if the row's delete fails; a
/// second try then finds the row and finishes. The page once more after the
/// row: an upload still on its way may have written it in between, and saw
/// the row there when it checked.
export async function drop(
  bucket: R2Bucket,
  env: Env,
  id: string,
): Promise<void> {
  await bucket.delete(id);
  await env.DB.prepare("DELETE FROM artifact_shares WHERE id = ?")
    .bind(id)
    .run();
  await bucket.delete(id);
}

// The operator's side, behind the admin door (admin.ts).
//
//   GET    /admin/artifacts/shares[?account_id=]  → [share with account_id and login], newest first
//   DELETE /admin/artifacts/shares/<id>           → 204; the link stops working
//
// Removing is how a page that should not be on our domain comes down. To stop
// the account sharing more, take its `artifacts` flag away or block it.

/// The answer for an admin route under /admin/artifacts/shares, or null.
export async function adminShares(
  request: Request,
  env: Env,
  url: URL,
  ctx: ExecutionContext,
  op: Operator,
): Promise<Response | null> {
  const { pathname } = url;
  if (pathname === "/admin/artifacts/shares" && request.method === "GET")
    return listAll(env, url);
  const one = /^\/admin\/artifacts\/shares\/([^/]+)$/.exec(pathname);
  if (one && request.method === "DELETE")
    return removeAny(env, ctx, op, one[1]!);
  return null;
}

async function listAll(env: Env, url: URL): Promise<Response> {
  const text = url.searchParams.get("account_id");
  const account =
    text === null ? null : NUMERIC_ID.test(text) ? Number(text) : NaN;
  if (account !== null && !Number.isSafeInteger(account))
    return error(400, "account_id must be a positive integer");
  const base = shareOrigin(env) ?? "";
  const rows = await env.DB.prepare(
    `SELECT a.id, a.title, a.size, a.created_at, a.account_id, u.login
     FROM artifact_shares a JOIN accounts u ON u.id = a.account_id
     WHERE ?1 IS NULL OR a.account_id = ?1
     ORDER BY a.created_at DESC, a.id LIMIT ?2`,
  )
    .bind(account, MAX_LIST)
    .all<ShareRow & { account_id: number; login: string }>();
  return Response.json(
    rows.results.map((r) => ({
      ...shareJson(base, r),
      account_id: r.account_id,
      login: r.login,
    })),
  );
}

async function removeAny(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  id: string,
): Promise<Response> {
  if (!env.ARTIFACTS) return error(503, NOT_SET_UP);
  const row = SHARE_ID.test(id)
    ? await env.DB.prepare(
        "SELECT account_id FROM artifact_shares WHERE id = ?",
      )
        .bind(id)
        .first<{ account_id: number }>()
    : null;
  if (!row) return error(404, "no such shared artifact");
  await drop(env.ARTIFACTS, env, id);
  await record(env, ctx, op, "artifacts.share.remove", row.account_id, {
    share_id: id,
  });
  return new Response(null, { status: 204 });
}
