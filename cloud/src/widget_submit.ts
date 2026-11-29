// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Publish a widget: an author sends a GitHub repository and a tag, and the
// Worker lists that version as Not verified. A person at Arakun reviews it in
// the admin panel (widgets.ts, the admin routes).
//
//   POST /widgets/submit  { repository: "https://github.com/<owner>/<repo>", tag: "v0.1.0" }
//                         → 201 { id, version, commit, hash, state: "not_verified", repository, tag }
//   GET  /widgets/mine    → { widgets: [{ id, name, repository, pulled, versions: [{ version, tag,
//                           commit, hash, state, reason, submitted_at, reviewed_at }] }] }
//
// `state` in /mine is "not_verified", "verified", "rejected" or "pulled";
// `reason` is the operator's for a rejected or pulled version, else null.
// Versions are newest first. Errors are { error } with the status: 400 for a
// request or files the app would refuse, 401 not signed in, 403 blocked, no
// GitHub identity or not the repository's owner, 404 no such public
// repository or tag, 409 a version that is listed already or an id that
// belongs to another repository, 429 too many submissions, 502 GitHub failed,
// 503 GitHub's rate limit (with Retry-After).
//
// Both need a session. A submission asks GitHub a few times (the repository,
// the tag, the files), so each account gets a few a minute.
//
// The checks are the app's: widget_manifest.ts has the manifest rules and the
// file hash, and the files are read as the app downloads them
// (`store::download` in core/src/widget/store.rs): each allowed name from
// raw.githubusercontent.com at the commit, the optional ones when present.

import { GITHUB_TIMEOUT_MS, githubHeaders, githubIdOf, session } from "./auth";
import { MAX_FILES, OPTIONAL, REQUIRED, filesHash, isVersion, parseManifest } from "./widget_manifest";
import { GITHUB_LOGIN, discard, error, isObject, jsonBody, now, type Env } from "./util";

const MAX_BODY = 4096;
const REPOSITORY = /^https:\/\/github\.com\/([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))\/([A-Za-z0-9_.-]{1,100}?)(?:\.git)?\/?$/;
const API = "https://api.github.com";
const RAW = "https://raw.githubusercontent.com";
/// Annotated tags may point at other tags; a few hops is plenty.
const MAX_TAG_HOPS = 4;

/// The answer for /widgets/submit or /widgets/mine, or null for another path.
export async function widgetSubmissions(request: Request, env: Env, route: string): Promise<Response | null> {
  if (route === "POST /widgets/submit") return submit(request, env);
  if (route === "GET /widgets/mine") return mine(request, env);
  return null;
}

/// GitHub answered with its rate limit, or failed. Turned into 503 or 502.
class GitHubTrouble extends Error {
  constructor(
    public status: 502 | 503,
    message: string,
    public retryAfter: number | null = null,
  ) {
    super(message);
  }
}

/// A request or its files that the app would refuse: the status and the
/// words the author reads.
class Refusal extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

function headers(env: Env): Record<string, string> {
  return env.GITHUB_CLIENT_ID && env.GITHUB_CLIENT_SECRET
    ? githubHeaders(env.GITHUB_CLIENT_ID, env.GITHUB_CLIENT_SECRET)
    : { Accept: "application/vnd.github+json", "User-Agent": "arakun-teams", "X-GitHub-Api-Version": "2022-11-28" };
}

/// GitHub's rate limit, when the answer is one: seconds until it resets.
function rateLimited(res: Response): number | null {
  if (res.status !== 403 && res.status !== 429) return null;
  const retry = Number(res.headers.get("Retry-After"));
  if (Number.isFinite(retry) && retry > 0) return retry;
  if (res.headers.get("X-RateLimit-Remaining") === "0") {
    const reset = Number(res.headers.get("X-RateLimit-Reset"));
    return Number.isFinite(reset) ? Math.max(1, reset - now()) : 60;
  }
  return res.status === 429 ? 60 : null;
}

/// One call to GitHub's API with the app's credentials. The body, null for a
/// 404, or a status the caller decides about.
async function github(env: Env, path: string): Promise<{ status: number; body: unknown }> {
  let res: Response;
  try {
    // A followed redirect would carry the credentials to wherever it points.
    res = await fetch(`${API}${path}`, { redirect: "manual", headers: headers(env), signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS) });
  } catch {
    throw new GitHubTrouble(502, "GitHub did not answer: try again");
  }
  const wait = rateLimited(res);
  if (wait !== null) {
    await discard(res);
    throw new GitHubTrouble(503, `GitHub's rate limit is used up: try again in ${Math.ceil(wait / 60)} min`, wait);
  }
  if (res.status !== 200) {
    await discard(res);
    if (res.status >= 500) throw new GitHubTrouble(502, `GitHub answered ${res.status}: try again`);
    return { status: res.status, body: null };
  }
  try {
    return { status: 200, body: await res.json() };
  } catch {
    throw new GitHubTrouble(502, "GitHub sent an answer that can't be read");
  }
}

interface Repo {
  fullName: string;
  ownerId: number;
  ownerLogin: string;
  ownerType: string;
}

async function repository(env: Env, owner: string, name: string): Promise<Repo> {
  const { status, body } = await github(env, `/repos/${encodeURIComponent(owner)}/${encodeURIComponent(name)}`);
  if (status === 301) throw new Refusal(400, "the repository has moved: send its new address");
  if (status !== 200 || !isObject(body)) throw new Refusal(404, `no public repository ${owner}/${name} on GitHub`);
  const o = body["owner"];
  if (body["private"] !== false || !isObject(o)) throw new Refusal(404, `no public repository ${owner}/${name} on GitHub`);
  const fullName = body["full_name"];
  if (typeof fullName !== "string" || !/^[A-Za-z0-9-]{1,39}\/[A-Za-z0-9_.-]{1,100}$/.test(fullName)) throw new GitHubTrouble(502, "GitHub sent an answer that can't be read");
  const [id, login, type] = [o["id"], o["login"], o["type"]];
  if (typeof id !== "number" || typeof login !== "string" || !GITHUB_LOGIN.test(login) || typeof type !== "string") {
    throw new GitHubTrouble(502, "GitHub sent an answer that can't be read");
  }
  return { fullName, ownerId: id, ownerLogin: login, ownerType: type };
}

/// The commit a tag names, through annotated tags.
async function tagCommit(env: Env, fullName: string, tag: string): Promise<string> {
  const { status, body } = await github(env, `/repos/${fullName}/git/ref/tags/${encodeURIComponent(tag)}`);
  if (status !== 200 || !isObject(body)) throw new Refusal(404, `${fullName} has no tag ${tag}`);
  let object = body["object"];
  for (let hop = 0; hop < MAX_TAG_HOPS; hop++) {
    if (!isObject(object) || typeof object["sha"] !== "string" || !/^[0-9a-f]{40}$/.test(object["sha"])) break;
    if (object["type"] === "commit") return object["sha"];
    if (object["type"] !== "tag") break;
    const next = await github(env, `/repos/${fullName}/git/tags/${object["sha"]}`);
    if (next.status !== 200 || !isObject(next.body)) break;
    object = next.body["object"];
  }
  throw new Refusal(400, `the tag ${tag} does not name a commit`);
}

/// How the account stands to the repository: its GitHub identity owns it, or
/// it is a public member of the organization that does. GitHub tells
/// nobody else who may push without the person's own token, so a
/// collaborator can't submit; the reviewer confirms the author for Verified.
async function relation(env: Env, repo: Repo, githubId: number): Promise<"owner" | "member" | null> {
  if (repo.ownerType === "User") return repo.ownerId === githubId ? "owner" : null;
  if (repo.ownerType !== "Organization") return null;
  const user = await github(env, `/user/${githubId}`);
  const login = isObject(user.body) && user.body["id"] === githubId ? user.body["login"] : null;
  if (typeof login !== "string" || !GITHUB_LOGIN.test(login)) return null;
  const member = await github(env, `/orgs/${encodeURIComponent(repo.ownerLogin)}/public_members/${encodeURIComponent(login)}`);
  // GitHub answers 204 for a public member; github() takes only 200 as a body.
  return member.status === 204 ? "member" : null;
}

/// The widget's files at the commit, as the app downloads them. Raw files
/// need no credentials, so none are sent.
async function download(fullName: string, commit: string): Promise<Map<string, Uint8Array>> {
  const files = new Map<string, Uint8Array>();
  let size = 0;
  for (const name of [...REQUIRED, ...OPTIONAL] as string[]) {
    let res: Response;
    try {
      res = await fetch(`${RAW}/${fullName}/${commit}/${name}`, { redirect: "manual", signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS) });
    } catch {
      throw new GitHubTrouble(502, `GitHub did not send ${name}: try again`);
    }
    if (res.status === 404) {
      await discard(res);
      if ((OPTIONAL as readonly string[]).includes(name)) continue;
      throw new Refusal(400, `${name} is missing`);
    }
    const wait = rateLimited(res);
    if (wait !== null) {
      await discard(res);
      throw new GitHubTrouble(503, `GitHub's rate limit is used up: try again in ${Math.ceil(wait / 60)} min`, wait);
    }
    if (res.status !== 200 || !res.body) {
      await discard(res);
      throw new GitHubTrouble(502, `${name}: GitHub answered ${res.status}`);
    }
    const reader = res.body.getReader();
    const chunks: Uint8Array[] = [];
    let length = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      length += value.byteLength;
      if (size + length > MAX_FILES) {
        await reader.cancel().catch(() => {});
        throw new Refusal(400, "The files take more than 512 KB; a widget may take 512 KB");
      }
      chunks.push(value);
    }
    const bytes = new Uint8Array(length);
    let at = 0;
    for (const c of chunks) {
      bytes.set(c, at);
      at += c.byteLength;
    }
    size += length;
    files.set(name, bytes);
  }
  return files;
}

function text(files: Map<string, Uint8Array>, name: string): string {
  try {
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(files.get(name)!);
  } catch {
    throw new Refusal(400, `${name} is not UTF-8 text`);
  }
}

async function submit(request: Request, env: Env): Promise<Response> {
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  if (s.blocked) return error(403, "blocked");
  try {
    if (!(await env.WIDGET_SUBMIT_LIMIT.limit({ key: String(s.accountId) })).success) return error(429, "too many submissions, try again in a minute");
  } catch (e) {
    console.error("widget submit limit failed:", e);
    return error(503, "the server could not check the request: try again");
  }
  const body = await jsonBody(request, MAX_BODY);
  if (!isObject(body)) return error(400, "expected { repository, tag }");
  const { repository: repoUrl, tag } = body;
  const match = typeof repoUrl === "string" ? REPOSITORY.exec(repoUrl.trim()) : null;
  if (!match || match[2] === "." || match[2] === "..") return error(400, "repository must be https://github.com/<owner>/<repo>");
  if (typeof tag !== "string" || tag.length > 100 || !isVersion(tag.startsWith("v") ? tag.slice(1) : tag)) {
    return error(400, "tag must be the version's tag, such as v0.1.0");
  }
  const version = tag.startsWith("v") ? tag.slice(1) : tag;
  const githubId = await githubIdOf(env, s.accountId);
  if (githubId === null) return error(403, "link a GitHub account to this account to publish widgets");

  try {
    const repo = await repository(env, match[1]!, match[2]!);
    const how = await relation(env, repo, githubId);
    if (!how) throw new Refusal(403, `only ${repo.ownerLogin}, or a public member of that organization, can publish ${repo.fullName}`);
    const commit = await tagCommit(env, repo.fullName, tag);
    const files = await download(repo.fullName, commit);
    const [toml, script, sample] = REQUIRED.map((n) => text(files, n)) as [string, string, string];
    const parsed = parseManifest(toml);
    if (!parsed.ok) throw new Refusal(400, parsed.error);
    const m = parsed.manifest;
    if (m.widget.version !== version) throw new Refusal(400, `widget.toml says version ${m.widget.version}, but the tag is ${tag}`);
    const [author] = m.widget.id.split("/") as [string];
    if (author !== repo.ownerLogin.toLowerCase()) {
      throw new Refusal(400, `the id must start with ${repo.ownerLogin.toLowerCase()}/, the repository's owner`);
    }
    try {
      JSON.parse(sample);
    } catch {
      throw new Refusal(400, "sample.json is not JSON");
    }
    if (!/\bfn\s+view\s*\(/.test(script) || !/\bfn\s+refresh\s*\(/.test(script)) {
      throw new Refusal(400, "main.rhai must have fn refresh(state) and fn view(state, size)");
    }
    const hash = await filesHash(files);
    const repositoryUrl = `https://github.com/${repo.fullName}`;
    const id = m.widget.id;

    const db = env.DB;
    const [listing, existing] = await db.batch([
      db.prepare("SELECT repository, pulled_reason FROM widgets WHERE id = ?").bind(id),
      db.prepare("SELECT state, pulled_reason FROM widget_versions WHERE widget_id = ? AND version = ?").bind(id, version),
    ]);
    const w = listing!.results[0] as { repository: string; pulled_reason: string | null } | undefined;
    if (w && w.repository.toLowerCase() !== repositoryUrl.toLowerCase()) throw new Refusal(409, `${id} belongs to another repository`);
    if (w?.pulled_reason) throw new Refusal(403, `${id} is pulled: ${w.pulled_reason}`);
    const v = existing!.results[0] as { state: string; pulled_reason: string | null } | undefined;
    if (v && (v.state !== "rejected" || v.pulled_reason)) throw new Refusal(409, `${id} ${version} is listed already: give the new version a new number`);

    const sizes = Object.fromEntries([...files].map(([n, b]) => [n, b.byteLength]));
    const t = now();
    const results = await db.batch([
      db
        .prepare(
          `INSERT INTO widgets (id, name, about, license, repository, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
           ON CONFLICT (id) DO UPDATE SET name = ?2, about = ?3, license = ?4, repository = ?5, updated_at = ?6`,
        )
        .bind(id, m.widget.name, m.widget.about, m.widget.license, repositoryUrl, t),
      // A rejected version may be sent again, fixed; any other is final, so
      // an install pinned to it never meets other files.
      db
        .prepare(
          `INSERT INTO widget_versions
             (widget_id, version, commit_sha, published_at, hash, files, signature, state, reason, submitted_by, author_login, author_relation, tag, sizes,
              reviewed_by, reviewed_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 'not_verified', NULL, ?7, ?8, ?9, ?10, ?11, NULL, NULL)
           ON CONFLICT (widget_id, version) DO UPDATE SET
             commit_sha = ?3, published_at = ?4, hash = ?5, files = ?6, signature = NULL, state = 'not_verified', reason = NULL,
             submitted_by = ?7, author_login = ?8, author_relation = ?9, tag = ?10, sizes = ?11, reviewed_by = NULL, reviewed_at = NULL
           WHERE widget_versions.state = 'rejected' AND widget_versions.pulled_reason IS NULL`,
        )
        .bind(id, version, commit, t, hash, JSON.stringify({ "widget.toml": toml, "main.rhai": script, "sample.json": sample }), s.accountId, repo.ownerLogin, how, tag, JSON.stringify(sizes)),
    ]);
    if (results[1]!.meta.changes === 0) throw new Refusal(409, `${id} ${version} is listed already: give the new version a new number`);
    return Response.json({ id, version, commit, hash, state: "not_verified", repository: repositoryUrl, tag }, { status: 201 });
  } catch (e) {
    if (e instanceof Refusal) return error(e.status, e.message);
    if (e instanceof GitHubTrouble) {
      const res = error(e.status, e.message);
      if (e.retryAfter !== null) res.headers.set("Retry-After", String(e.retryAfter));
      return res;
    }
    throw e;
  }
}

interface MineRow {
  widget_id: string;
  name: string;
  repository: string;
  widget_pulled: string | null;
  version: string;
  tag: string | null;
  commit_sha: string;
  hash: string;
  state: "not_verified" | "verified" | "rejected";
  reason: string | null;
  pulled_reason: string | null;
  published_at: number;
  reviewed_at: number | null;
}

/// The versions this account submitted, by widget, newest first.
async function mine(request: Request, env: Env): Promise<Response> {
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  const { results } = await env.DB.prepare(
    `SELECT v.widget_id, w.name, w.repository, w.pulled_reason AS widget_pulled, v.version, v.tag, v.commit_sha, v.hash, v.state, v.reason,
            v.pulled_reason, v.published_at, v.reviewed_at
     FROM widget_versions v JOIN widgets w ON w.id = v.widget_id
     WHERE v.submitted_by = ?
     ORDER BY v.widget_id, v.published_at DESC, v.version DESC
     LIMIT 500`,
  )
    .bind(s.accountId)
    .all<MineRow>();
  const widgets = new Map<string, { id: string; name: string; repository: string; pulled: string | null; versions: unknown[] }>();
  for (const r of results) {
    let w = widgets.get(r.widget_id);
    if (!w) {
      w = { id: r.widget_id, name: r.name, repository: r.repository, pulled: r.widget_pulled, versions: [] };
      widgets.set(r.widget_id, w);
    }
    const pulled = r.pulled_reason ?? r.widget_pulled;
    w.versions.push({
      version: r.version,
      tag: r.tag,
      commit: r.commit_sha,
      hash: r.hash,
      state: pulled ? "pulled" : r.state,
      reason: pulled ?? (r.state === "rejected" ? r.reason : null),
      submitted_at: r.published_at,
      reviewed_at: r.reviewed_at,
    });
  }
  return Response.json({ widgets: [...widgets.values()] });
}
