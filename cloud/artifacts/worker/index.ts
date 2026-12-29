// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The artifact share server. A shared artifact is one HTML page that someone
// made with Arakun and shared by link; the cloud Worker stored it in the R2
// bucket under a random ID (../../src/artifact_shares.ts).
//
//   GET /api/shares/<id>  → { id, title, size, created_at }, or 404
//   GET /raw/<id>         → the page itself, sandboxed
//   POST /api/report      → passes a report about a page to the cloud Worker
//                           (../../src/artifact_reports.ts), with its answer
//   GET anything else     → the React page, which frames /raw/<id> at /<id>
//
// With CANONICAL_HOST set, any other host answers 301 to the same path and
// query there, so a link on artifacts.arakun.dev keeps working after links
// moved to artifacts.arakun.ai (docs/adr/0008).
//
// Anyone with a link may read; nothing is written here. The ID is the only
// key: 120 random bits, so a link cannot be guessed, and nothing lists them.
//
// A shared page is script we did not write, on a host under arakun.dev. So it
// is always served with a `sandbox` policy that leaves out
// `allow-same-origin`: the browser gives it an origin of its own that matches
// nothing. It cannot read or set a cookie for arakun.dev, reach this host's
// storage, or call another Arakun host as a page of ours. That holds when the
// page is opened by itself at /raw/<id> too, not only inside the frame. Its
// requests come from the origin `null`, so it cannot report in a visitor's name.

import { guarded, nameService, report, requestFields } from "../../src/telemetry";
import { SANDBOX } from "./sandbox";

nameService("arakun-artifacts");

/// The ID in a link, as the cloud Worker makes it (`newShareId`).
const SHARE_ID = /^[a-z2-7]{24}$/;

export { SANDBOX };

export function rawPolicy(): string {
  return [`sandbox ${SANDBOX}`, "form-action 'none'", "base-uri 'none'", "frame-ancestors 'self'"].join("; ");
}

/// The policy of our own page: its script and style, the frame with the shared
/// page, and nothing else.
export function pagePolicy(): string {
  return [
    "default-src 'self'",
    "script-src 'self'",
    "connect-src 'self'",
    "img-src 'self' data:",
    "style-src 'self' 'unsafe-inline'",
    "font-src 'self'",
    "frame-src 'self'",
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "form-action 'none'",
  ].join("; ");
}

/// On every answer: no sniffing, no referrer that would hand the link to
/// another site, and no search engine keeping a link meant for a few people.
const COMMON = { "X-Content-Type-Options": "nosniff", "Referrer-Policy": "no-referrer", "X-Robots-Tag": "noindex" };

function json(body: unknown, status = 200): Response {
  return Response.json(body, { status, headers: { ...COMMON, "Cache-Control": "no-store" } });
}

function error(status: number, message: string): Response {
  return json({ error: message }, status);
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    return guarded("request failed", () => answer(request, env), requestFields(request));
  },
} satisfies ExportedHandler<Env>;

async function answer(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  const { pathname } = url;
  const canonical = env.CANONICAL_HOST?.toLowerCase();
  if (request.method === "POST" && pathname === "/api/report" && (!canonical || url.hostname === canonical)) return passReport(request, env, url);
  if (request.method !== "GET" && request.method !== "HEAD") return error(405, "method not allowed");
  if (canonical && url.hostname !== canonical) return moved(url, canonical);
  const about = /^\/api\/shares\/([^/]+)$/.exec(pathname);
  if (about) return describe(env, about[1]!);
  if (pathname.startsWith("/api/")) return error(404, "not found");
  const raw = /^\/raw\/([^/]+)$/.exec(pathname);
  if (raw) return page(request, env, raw[1]!);
  if (pathname.startsWith("/raw/")) return error(404, "not found");
  return app(request, env);
}

/// A report from our own page, on to the cloud Worker, which checks it,
/// its size too, and keeps it. The visitor's address goes with it, for the limit there; no
/// cookie and no other header does.
async function passReport(request: Request, env: Env, url: URL): Promise<Response> {
  if (request.headers.get("Origin") !== url.origin) return error(403, "the request comes from another origin");
  const headers = new Headers({ "Content-Type": "application/json" });
  const ip = request.headers.get("CF-Connecting-IP");
  if (ip) headers.set("CF-Connecting-IP", ip);
  try {
    const res = await env.CLOUD.fetch(`${env.CLOUD_ORIGIN}/artifacts/report`, { method: "POST", headers, body: request.body, redirect: "manual" });
    return json(await res.json(), res.status);
  } catch (e) {
    report("the cloud did not take a report", e, requestFields(request));
    return error(502, "the report could not be sent");
  }
}

/// The same path and query on the canonical host. Kept by caches and
/// browsers: the old host will not serve a page again.
function moved(url: URL, host: string): Response {
  const to = new URL(url);
  to.protocol = "https:";
  to.hostname = host;
  to.port = "";
  return new Response(null, { status: 301, headers: { ...COMMON, Location: to.href } });
}

/// What the frame around a shared page shows about it.
async function describe(env: Env, id: string): Promise<Response> {
  const object = SHARE_ID.test(id) ? await env.ARTIFACTS.head(id) : null;
  if (!object) return error(404, "no such shared artifact");
  return json({ id, title: title(object), size: object.size, created_at: createdAt(object) });
}

/// The title the cloud Worker kept with the page, encoded.
function title(object: R2Object): string {
  try {
    return decodeURIComponent(object.customMetadata?.["title"] ?? "") || "Untitled";
  } catch {
    return "Untitled";
  }
}

function createdAt(object: R2Object): number {
  const at = Number(object.customMetadata?.["created_at"]);
  return Number.isSafeInteger(at) && at > 0 ? at : Math.floor(object.uploaded.getTime() / 1000);
}

/// The shared page itself. Always HTML and always sandboxed, whatever was
/// stored. Not kept by a cache without asking again: a removed share must stop
/// showing.
async function page(request: Request, env: Env, id: string): Promise<Response> {
  const head = request.method === "HEAD";
  // With `onlyIf`, a page the browser already has comes back without a body.
  const object = !SHARE_ID.test(id) ? null : head ? await env.ARTIFACTS.head(id) : await env.ARTIFACTS.get(id, { onlyIf: request.headers });
  if (!object) {
    return new Response("This shared artifact does not exist, or was removed.\n", {
      status: 404,
      headers: { ...COMMON, "Content-Type": "text/plain; charset=utf-8", "Cache-Control": "no-store" },
    });
  }
  const headers = new Headers({
    ...COMMON,
    "Content-Type": "text/html; charset=utf-8",
    "Content-Security-Policy": rawPolicy(),
    "Cache-Control": "no-cache",
    ETag: object.httpEtag,
  });
  if (head) return new Response(null, { headers });
  const body = (object as R2ObjectBody).body as ReadableStream | undefined;
  if (!body) return new Response(null, { status: 304, headers });
  return new Response(body, { headers });
}

/// Our own page from the assets, with its policy.
async function app(request: Request, env: Env): Promise<Response> {
  const res = await env.ASSETS.fetch(request);
  const out = new Response(res.body, res);
  out.headers.set("Content-Security-Policy", pagePolicy());
  for (const [name, value] of Object.entries(COMMON)) out.headers.set(name, value);
  return out;
}
