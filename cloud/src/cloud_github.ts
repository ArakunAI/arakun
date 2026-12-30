// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// GitHub access for a cloud machine, through the Arakun Cloud GitHub App (not
// the OAuth App used for sign-in). The owner installs the app on chosen
// repositories or on a whole account.
//
// No token goes into the container. The machine's object has every HTTPS
// connection to github.com handed to `GitHubGit` below (outbound
// interception); Cloudflare ends TLS there with a CA made for that one start,
// which the image trusts (machine/entrypoint.sh). For git's smart HTTP, the
// entrypoint adds an installation token for the one repository in the URL and
// passes the request on. Other github.com requests go on as they came.
//
// api.github.com (the `gh` CLI) comes here the same way. A request about one
// repository, a REST path under `/repos/<owner>/<repo>` or a GraphQL document
// that names it in `repository(owner:, name:)`, gets a token for that
// repository; anything else goes on with no token. The container's own
// `Authorization` never reaches GitHub. A GraphQL mutation that names no
// repository (gh's `createPullRequest` and `addComment` name node IDs) is for
// the repository the machine's last API request named, within RECENT_REPO_MS:
// gh asks for it by name just before. GitHub holds a token to its one
// repository and its permissions, so a wrong guess here fails there and never
// gives more.
//
// A token is for one repository and lasts an hour. git's reads, or with a push
// writes, the repository's contents and nothing else. The API's reads
// pull requests, issues, checks and Actions too, and with a change writes pull
// requests and issues; it never writes contents, Actions or workflows, so the
// API cannot merge, push or rerun a workflow. The machine's object keeps
// tokens in memory, never on disk, so a snapshot holds none.
//
// A fetch with no token to give (the app is not on the repository, or the
// owner cannot read it) goes on without one, as it did before: a public
// repository, such as a dependency, still clones. Only when GitHub answers 401,
// a private repository, does git get the refusal, with the install link.
//
// The app being installed is not enough: anyone may install it anywhere, so
// the owner's own GitHub account must be able to read the repository, and to
// write to it for a push. The agent never gets more than its owner has.

import { noteHost } from "./cloud_egress";
import { WorkerEntrypoint } from "cloudflare:workers";
import { releaseFile } from "./cloud_release";
import { b64url, type Env } from "./util";
import { guardClass, report } from "./telemetry";

/// What git, or the API, asks for at a repository: its owner and name as
/// written in the request, and whether it writes (a push, or an API change).
/// `api`: the token is for api.github.com (API_READ or API_WRITE), not git's.
export interface GitRequest {
  owner: string;
  repo: string;
  push: boolean;
  api?: boolean;
}

/// A repository an API request names.
export interface RepoName {
  owner: string;
  repo: string;
}

/// An API request about a repository: the one it names, null when it names
/// none (a GraphQL mutation by node IDs), or `unclear` when it names more than
/// one or one that cannot be read. `write`: anything but a read.
export interface ApiRequest {
  target: RepoName | null | "unclear";
  write: boolean;
}

/// A token for one repository, or why there is none. `anonymous`: a fetch that
/// goes on without a token, refused only if GitHub wants one.
export type Access = { token: string; expiresAt: number } | { refused: string; anonymous?: boolean };

/// Props the machine's object hands the entrypoint with each intercept.
export interface GitProps {
  label: string;
}

/// The hosts whose HTTPS traffic the machine's object hands to `GitHubGit`.
export const GITHUB_HOST = "github.com";
export const API_HOST = "api.github.com";
/// How long an API request that names no repository is taken to be about the
/// last one named.
export const RECENT_REPO_MS = 5 * 60 * 1000;
/// How long the Worker waits for each of its own calls to the GitHub App API.
export const GITHUB_TIMEOUT_MS = 10_000;
/// A token is used again while it has longer than this to live: a clone or a
/// push of a large repository takes minutes.
export const TOKEN_MARGIN_MS = 10 * 60 * 1000;
/// How long a fetch with no token is let go on without asking GitHub again.
/// Short, so a repository the owner installs the app on just now gets a token
/// soon; long enough that one clone asks once.
export const ANONYMOUS_MS = 2 * 60 * 1000;

export const API = "https://api.github.com";
const USER_AGENT = "arakun-cloud";
/// The Accept and version GitHub's REST API asks for.
const API_HEADERS = { Accept: "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28", "User-Agent": USER_AGENT };

/// What an API token may do: read for a read, and for a change also write
/// pull requests and issues. All but API_NEEDED are left out where the
/// installation lacks them (see `apiPermissions`).
export const API_READ: Readonly<Record<string, string>> = {
  metadata: "read",
  contents: "read",
  pull_requests: "read",
  issues: "read",
  checks: "read",
  actions: "read",
  statuses: "read",
};
export const API_WRITE: Readonly<Record<string, string>> = { ...API_READ, pull_requests: "write", issues: "write" };
/// What opening a pull request takes. Without one of these there is no token.
const API_NEEDED = new Set(["metadata", "contents", "pull_requests"]);

const OWNER = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$/;
const REPO = /^[A-Za-z0-9._-]{1,100}$/;

/// A repository's owner and name as GitHub takes them, or null.
function repoName(owner: unknown, repo: unknown): RepoName | null {
  if (typeof owner !== "string" || typeof repo !== "string") return null;
  const name = repo.replace(/\.git$/, "");
  if (!OWNER.test(owner) || !REPO.test(name) || name === "." || name === "..") return null;
  return { owner, repo: name };
}

/// The parts of a git smart-HTTP request: `/<owner>/<repo>[.git]/info/refs`
/// with a `service`, `git-upload-pack` (fetch) or `git-receive-pack` (push).
/// Null for anything else on github.com.
export function parseGitRequest(url: URL): GitRequest | null {
  const m = /^\/([A-Za-z0-9](?:[A-Za-z0-9-]{0,38}))\/([A-Za-z0-9._-]{1,100})\/(info\/refs|git-upload-pack|git-receive-pack)$/.exec(url.pathname);
  if (!m) return null;
  const named = repoName(m[1], m[2]);
  if (!named) return null;
  let service = m[3]!;
  if (service === "info/refs") {
    service = url.searchParams.get("service") ?? "";
    if (service !== "git-upload-pack" && service !== "git-receive-pack") return null;
  }
  return { ...named, push: service === "git-receive-pack" };
}

/// What an api.github.com request is about, or null for one about no
/// repository, which goes on with no token. `body`: a GraphQL request's.
export function parseApiRequest(method: string, url: URL, body?: string): ApiRequest | null {
  const write = method !== "GET" && method !== "HEAD";
  if (url.pathname === "/graphql") {
    if (method !== "POST") return null;
    let doc: unknown;
    try {
      doc = JSON.parse(body ?? "");
    } catch {
      return { target: "unclear", write: true };
    }
    if (typeof doc !== "object" || doc === null || typeof (doc as { query?: unknown }).query !== "string") return { target: "unclear", write: true };
    const { query, variables } = doc as { query: string; variables?: unknown };
    return graphqlRequest(query, typeof variables === "object" && variables !== null ? (variables as Record<string, unknown>) : {});
  }
  const m = /^\/repos\/([^/]+)\/([^/]+)(?:\/|$)/.exec(url.pathname);
  if (!m) return null;
  let named: RepoName | null = null;
  try {
    named = repoName(decodeURIComponent(m[1]!), decodeURIComponent(m[2]!));
  } catch {
    // A malformed escape: unclear, as a name GitHub would not take.
  }
  return { target: named ?? "unclear", write };
}

/// A GraphQL token: a name, a `$variable`, a string's value, or punctuation
/// and numbers as they are.
type Token = { kind: "name" | "var" | "string" | "other"; value: string };

/// The tokens of a GraphQL document, without comments, whitespace and commas.
export function graphqlTokens(src: string): Token[] {
  const out: Token[] = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i]!;
    if (c === "#") {
      while (i < src.length && src[i] !== "\n" && src[i] !== "\r") i++;
    } else if (/[\s,\uFEFF]/.test(c)) {
      i++;
    } else if (src.startsWith('"""', i)) {
      let j = i + 3;
      let value = "";
      while (j < src.length && !src.startsWith('"""', j)) {
        if (src.startsWith('\\"""', j)) {
          value += '"""';
          j += 4;
        } else value += src[j++];
      }
      out.push({ kind: "string", value });
      i = j + 3;
    } else if (c === '"') {
      let j = i + 1;
      while (j < src.length && src[j] !== '"' && src[j] !== "\n") j += src[j] === "\\" ? 2 : 1;
      let value: string;
      try {
        value = JSON.parse(src.slice(i, j + 1)) as string;
      } catch {
        // Not a string JSON reads (an escape GraphQL has and JSON not): a value nothing matches.
        value = "\u0000";
      }
      out.push({ kind: "string", value });
      i = j + 1;
    } else if (/[A-Za-z_]/.test(c) || (c === "$" && /[A-Za-z_]/.test(src[i + 1] ?? ""))) {
      let j = i + 1;
      while (j < src.length && /\w/.test(src[j]!)) j++;
      out.push(c === "$" ? { kind: "var", value: src.slice(i + 1, j) } : { kind: "name", value: src.slice(i, j) });
      i = j;
    } else {
      out.push({ kind: "other", value: c });
      i++;
    }
  }
  return out;
}

function isPunct(t: Token | undefined, value: string): boolean {
  return t?.kind === "other" && t.value === value;
}

/// Which repository a GraphQL document is about, from its
/// `repository(owner:, name:)` fields, and whether it is a mutation. The word
/// `mutation` anywhere outside strings and comments counts: taking a read for
/// a change only asks more of the owner, and the other way GitHub refuses it.
export function graphqlRequest(query: string, variables: Record<string, unknown>): ApiRequest {
  const toks = graphqlTokens(query);
  const write = toks.some((t) => t.kind === "name" && t.value === "mutation");
  const found = new Map<string, RepoName>();
  for (let i = 0; i < toks.length; i++) {
    if (toks[i]!.kind !== "name" || toks[i]!.value !== "repository" || !isPunct(toks[i + 1], "(")) continue;
    const args = new Map<string, unknown>();
    let depth = 0;
    let j = i + 1;
    for (; j < toks.length; j++) {
      const t = toks[j]!;
      if (t.kind === "other" && "([{".includes(t.value)) depth++;
      else if (t.kind === "other" && ")]}".includes(t.value)) {
        if (--depth === 0) break;
      } else if (depth === 1 && t.kind === "name" && isPunct(toks[j + 1], ":")) {
        const v = toks[j + 2];
        // A literal, a variable, or something else (a list, an object): not a name.
        args.set(t.value, v?.kind === "string" ? v.value : v?.kind === "var" ? variables[v.value] : undefined);
        j++;
      }
    }
    const named = repoName(args.get("owner"), args.get("name"));
    if (!named) return { target: "unclear", write };
    const key = `${named.owner}/${named.repo}`.toLowerCase();
    if (!found.has(key)) found.set(key, named);
    i = j;
  }
  if (found.size > 1) return { target: "unclear", write };
  return { target: found.values().next().value ?? null, write };
}

/// Whether this Worker has a GitHub App to give machines access with.
export function appConfigured(env: Env): boolean {
  return !!env.GITHUB_APP_ID && !!env.GITHUB_APP_PRIVATE_KEY && !!env.GITHUB_APP_SLUG;
}

/// Where the owner installs the app, or picks more repositories for it.
export function installUrl(env: Env): string {
  return `https://github.com/apps/${encodeURIComponent(env.GITHUB_APP_SLUG ?? "")}/installations/new`;
}

/// Where the owner accepts the permissions the app asks for on one installation.
export function installationUrl(account: { login?: string; type?: string } | undefined, id: number): string {
  return account?.type === "Organization" && account.login
    ? `https://github.com/organizations/${encodeURIComponent(account.login)}/settings/installations/${id}`
    : `https://github.com/settings/installations/${id}`;
}

/// The permissions to ask for an API token with, from what the installation
/// has; null when it lacks one of API_NEEDED. GitHub refuses a token that asks
/// for more than the installation has, so the others go in at the level it has,
/// and a request that needs a missing one is refused by GitHub itself.
export function apiPermissions(granted: Record<string, string>, write: boolean): Record<string, string> | null {
  const want: Record<string, string> = {};
  for (const [k, level] of Object.entries(write ? API_WRITE : API_READ)) {
    const has = granted[k];
    if (has === "write" || has === level) want[k] = level;
    else if (API_NEEDED.has(k)) return null;
    else if (has) want[k] = has;
  }
  return want;
}

/// What git shows the owner when a repository is refused: the body of a
/// text/plain error, which git prints as `remote:` lines.
export function notInstalled(env: Env, owner: string, repo: string): string {
  return `Arakun Cloud has no access to ${owner}/${repo}: the Arakun Cloud GitHub App is not installed on it.\nInstall it on this repository: ${installUrl(env)}\n`;
}

/// The DER length of `n` bytes.
function derLength(n: number): number[] {
  if (n < 0x80) return [n];
  const bytes: number[] = [];
  for (let v = n; v > 0; v >>= 8) bytes.unshift(v & 0xff);
  return [0x80 | bytes.length, ...bytes];
}

/// A PKCS#1 RSA key (what GitHub hands out, `BEGIN RSA PRIVATE KEY`) as the
/// PKCS#8 WebCrypto takes: the same key in an envelope that names RSA.
export function pkcs1ToPkcs8(pkcs1: Uint8Array): Uint8Array {
  // INTEGER 0, then SEQUENCE { OID rsaEncryption, NULL }.
  const head = [0x02, 0x01, 0x00, 0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
  const octets = [0x04, ...derLength(pkcs1.length)];
  const body = head.length + octets.length + pkcs1.length;
  return Uint8Array.from([0x30, ...derLength(body), ...head, ...octets, ...pkcs1]);
}

/// The app's private key from its PEM, PKCS#1 or PKCS#8.
export async function importAppKey(pem: string): Promise<CryptoKey> {
  const m = /-----BEGIN (RSA )?PRIVATE KEY-----([\s\S]+?)-----END (?:RSA )?PRIVATE KEY-----/.exec(pem);
  if (!m) throw new Error("GITHUB_APP_PRIVATE_KEY is not a PEM private key");
  const der = Uint8Array.from(atob(m[2]!.replace(/\s+/g, "")), (c) => c.charCodeAt(0));
  const pkcs8 = m[1] ? pkcs1ToPkcs8(der) : der;
  return crypto.subtle.importKey("pkcs8", pkcs8, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["sign"]);
}

/// The app's own JWT, good for nine minutes (GitHub takes at most ten), from
/// a minute back in case GitHub's clock is behind ours.
export async function appJwt(env: Env, nowSec = Math.floor(Date.now() / 1000)): Promise<string> {
  const key = await importAppKey(env.GITHUB_APP_PRIVATE_KEY ?? "");
  const enc = new TextEncoder();
  const part = (v: unknown) => b64url(enc.encode(JSON.stringify(v)));
  const unsigned = `${part({ alg: "RS256", typ: "JWT" })}.${part({ iat: nowSec - 60, exp: nowSec + 9 * 60, iss: env.GITHUB_APP_ID })}`;
  const sig = new Uint8Array(await crypto.subtle.sign("RSASSA-PKCS1-v1_5", key, enc.encode(unsigned)));
  return `${unsigned}.${b64url(sig)}`;
}

/// The owner's GitHub user ID, or null when the account has no GitHub
/// identity (one that signs in by email only).
export async function githubUserOf(env: Env, accountId: number): Promise<number | null> {
  const row = await env.DB.prepare("SELECT subject FROM identities WHERE account_id = ? AND provider = 'github'").bind(accountId).first<{ subject: string }>();
  const id = row ? Number(row.subject) : NaN;
  return Number.isSafeInteger(id) && id > 0 ? id : null;
}

/// A call to the GitHub App API that gives up after GITHUB_TIMEOUT_MS.
export function appFetch(url: string, init: RequestInit = {}): Promise<Response> {
  return fetch(url, { ...init, signal: AbortSignal.timeout(GITHUB_TIMEOUT_MS) });
}

export function bearer(token: string): Record<string, string> {
  return { ...API_HEADERS, Authorization: `Bearer ${token}` };
}

/// The permission levels that may push, as GitHub's `permission` field names them.
export const WRITES = new Set(["admin", "maintain", "write"]);

/// A token for one repository on behalf of the owner's GitHub user, or the
/// reason there is none. Asks GitHub four times: where the app is installed,
/// for the token, the user's login, and what that user may do there.
export async function mintToken(env: Env, githubUser: number, req: GitRequest): Promise<Access> {
  const where = `${encodeURIComponent(req.owner)}/${encodeURIComponent(req.repo)}`;
  const jwt = await appJwt(env);
  const inst = await appFetch(`${API}/repos/${where}/installation`, { headers: bearer(jwt) });
  if (inst.status === 404) return { refused: notInstalled(env, req.owner, req.repo), anonymous: !req.push };
  if (!inst.ok) throw new Error(`GitHub answered ${inst.status} for the installation of ${req.owner}/${req.repo}`);
  const { id, account, permissions: granted } = await inst.json<{ id: number; account?: { login?: string; type?: string }; permissions?: Record<string, string> }>();
  let permissions: Record<string, string> | null = { contents: req.push ? "write" : "read", metadata: "read" };
  if (req.api) {
    permissions = apiPermissions(granted ?? {}, req.push);
    if (!permissions) {
      return {
        refused: `Arakun Cloud cannot use the GitHub API on ${req.owner}/${req.repo} yet: the Arakun Cloud GitHub App there asks for permissions that were not accepted.\nAccept them in the app's settings: ${installationUrl(account, id)}\n`,
      };
    }
  }
  const made = await appFetch(`${API}/app/installations/${id}/access_tokens`, {
    method: "POST",
    headers: { ...bearer(jwt), "Content-Type": "application/json" },
    body: JSON.stringify({ repositories: [req.repo], permissions }),
  });
  // 422: the installation covers some of the account's repositories, not this one.
  if (made.status === 422 || made.status === 404) return { refused: notInstalled(env, req.owner, req.repo), anonymous: !req.push };
  if (!made.ok) throw new Error(`GitHub answered ${made.status} to a token for ${req.owner}/${req.repo}`);
  const { token, expires_at } = await made.json<{ token: string; expires_at: string }>();
  // The login may have changed since sign-in; the ID does not.
  const user = await appFetch(`${API}/user/${githubUser}`, { headers: bearer(token) });
  if (!user.ok) throw new Error(`GitHub answered ${user.status} for user ${githubUser}`);
  const { login } = await user.json<{ login: string }>();
  const perm = await appFetch(`${API}/repos/${where}/collaborators/${encodeURIComponent(login)}/permission`, { headers: bearer(token) });
  const level = perm.ok ? (await perm.json<{ permission?: string }>()).permission ?? "none" : "none";
  if (req.push ? !WRITES.has(level) : level === "none") {
    await revoke(token);
    return {
      refused: `Arakun Cloud will not ${req.push ? (req.api ? "change" : "push to") : "read"} ${req.owner}/${req.repo}: your GitHub account ${login} ${req.push ? "cannot write to it" : "has no access to it"}.\n`,
      anonymous: !req.push,
    };
  }
  return { token, expiresAt: Date.parse(expires_at) };
}

/// Ends a token we made and will not use.
export async function revoke(token: string): Promise<void> {
  try {
    await appFetch(`${API}/installation/token`, { method: "DELETE", headers: bearer(token) });
  } catch (e) {
    report("could not revoke an unused installation token", e);
  }
}

/// The tokens one machine holds, in memory only, by repository and access,
/// and the fetches that go on without one for a short while.
export class TokenCache {
  private readonly tokens = new Map<string, { access: Access; until: number }>();

  private static key(req: GitRequest): string {
    // GitHub's names are not case-sensitive.
    return `${req.owner}/${req.repo}:${req.api ? "api-" : ""}${req.push ? "w" : "r"}`.toLowerCase();
  }

  get(req: GitRequest, nowMs = Date.now()): Access | null {
    const k = TokenCache.key(req);
    const t = this.tokens.get(k);
    if (t && t.until > nowMs) return t.access;
    this.tokens.delete(k);
    return null;
  }

  put(req: GitRequest, token: string, expiresAt: number): void {
    this.tokens.set(TokenCache.key(req), { access: { token, expiresAt }, until: expiresAt - TOKEN_MARGIN_MS });
  }

  /// A fetch that goes on without a token, and what git hears if GitHub wants one.
  putAnonymous(req: GitRequest, refused: string, nowMs = Date.now()): void {
    this.tokens.set(TokenCache.key(req), { access: { refused, anonymous: true }, until: nowMs + ANONYMOUS_MS });
  }

  /// Forgets a token GitHub no longer takes.
  drop(token: string): void {
    for (const [k, { access }] of this.tokens) if ("token" in access && access.token === token) this.tokens.delete(k);
  }

  clear(): void {
    this.tokens.clear();
  }
}

/// `user:password` for git over HTTPS, as GitHub takes an installation token.
export function basicAuth(token: string): string {
  return `Basic ${btoa(`x-access-token:${token}`)}`;
}

function refusal(status: number, text: string): Response {
  return new Response(text, { status, headers: { "Content-Type": "text/plain; charset=utf-8" } });
}

/// An API refusal as GitHub words its own, so gh prints the message.
function apiRefusal(status: number, text: string): Response {
  return Response.json({ message: text.trim() }, { status });
}

/// What gh hears for a GraphQL request it cannot be told the repository of.
export const UNCLEAR_REPO =
  "Arakun Cloud cannot tell which repository this request is for: it names more than one, or one that is not a GitHub name. Ask about one repository at a time.\n";
/// What gh hears for a change that names no repository, with none named just before.
export const NO_RECENT_REPO =
  "Arakun Cloud cannot tell which repository this request is for. Run gh in the repository's folder, or name it with --repo.\n";

/// Gets every HTTPS request a cloud machine makes to github.com and
/// api.github.com. The machine's object makes one per container start with
/// the machine's label as props.
///
/// GitHub ends a token before its hour when the app is removed from the
/// account, also when it is installed again right after. So one it answers 401
/// to is dropped, and the request goes once more with a new one, unless it has
/// a body that was sent on unread. git starts a fetch or push with a request
/// that has none.
export class GitHubGit extends WorkerEntrypoint<Env, GitProps> {
  override async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    // The intercept matched the TLS name; the URL comes from the Host header,
    // which the container writes. Credentials go to GitHub's hosts only.
    const host = url.hostname;
    if (url.protocol !== "https:" || (host !== GITHUB_HOST && host !== API_HOST) || (url.port !== "" && url.port !== "443")) {
      return refusal(421, `Arakun Cloud: this connection is for ${GITHUB_HOST} and ${API_HOST} only.\n`);
    }
    this.ctx.waitUntil(noteHost(this.env, this.ctx.props.label, host));
    if (host === API_HOST) {
      // A GraphQL request is read here to find its repository, then sent as read.
      const body = url.pathname === "/graphql" && request.method === "POST" ? await request.text() : undefined;
      return this.api(request, url, body);
    }
    const git = parseGitRequest(url);
    if (!git) return (await releaseFile(this.env, this.ctx, request)) ?? fetch(request, { redirect: "manual" });
    return this.git(request, git);
  }

  /// A git request, with a token for its repository or with none. `again`:
  /// whether it may go once more after a 401.
  private async git(request: Request, git: GitRequest, again = true): Promise<Response> {
    const ns = this.env.CLOUD_MACHINE;
    if (!ns) return refusal(503, "Arakun Cloud: cloud machines are not set up here.\n");
    let access: Access;
    try {
      access = await ns.getByName(this.ctx.props.label).gitAccess(git);
    } catch (e) {
      report("cloud machine: no GitHub token for the repository", e, { label: this.ctx.props.label, repository: `${git.owner}/${git.repo}` });
      return refusal(502, `Arakun Cloud could not get access to ${git.owner}/${git.repo} from GitHub. Try again in a minute.\n`);
    }
    const headers = new Headers(request.headers);
    if ("refused" in access) {
      // 403, not 401: on 401 git asks for a password no one is there to type.
      if (!access.anonymous) return refusal(403, access.refused);
      headers.delete("Authorization");
      const res = await fetch(new Request(request, { headers, redirect: "manual" }));
      return res.status === 401 ? refusal(403, access.refused) : res;
    }
    headers.set("Authorization", basicAuth(access.token));
    // A redirect (a renamed repository) goes back to git without the token.
    const res = await fetch(new Request(request, { headers, redirect: "manual" }));
    if (res.status !== 401) return res;
    await ns.getByName(this.ctx.props.label).dropToken(access.token);
    return again && request.body === null ? this.git(request, git, false) : res;
  }

  /// An api.github.com request: with a token for the repository it is about,
  /// or with none. The container's own `Authorization` (gh's dummy token)
  /// never goes on. `body`: a GraphQL request's. `again`: as for `git`.
  private async api(request: Request, url: URL, body: string | undefined, again = true): Promise<Response> {
    const headers = new Headers(request.headers);
    headers.delete("Authorization");
    const send = (h: Headers) =>
      fetch(body === undefined ? new Request(request, { headers: h, redirect: "manual" }) : new Request(url, { method: request.method, headers: h, body, redirect: "manual" }));
    const what = parseApiRequest(request.method, url, body);
    if (!what) return send(headers);
    if (what.target === "unclear") return apiRefusal(403, UNCLEAR_REPO);
    const ns = this.env.CLOUD_MACHINE;
    if (!ns) return apiRefusal(503, "Arakun Cloud: cloud machines are not set up here.");
    let access: Access;
    try {
      access = await ns.getByName(this.ctx.props.label).apiAccess(what.target, what.write);
    } catch (e) {
      report("cloud machine: no GitHub API token", e, { label: this.ctx.props.label });
      return apiRefusal(502, "Arakun Cloud could not get access to the repository from GitHub. Try again in a minute.");
    }
    if ("refused" in access) {
      if (!access.anonymous) return apiRefusal(403, access.refused);
      const res = await send(headers);
      return res.status === 401 ? apiRefusal(403, access.refused) : res;
    }
    headers.set("Authorization", `Bearer ${access.token}`);
    const res = await send(headers);
    if (res.status !== 401) return res;
    await ns.getByName(this.ctx.props.label).dropToken(access.token);
    return again && (body !== undefined || request.body === null) ? this.api(request, url, body, false) : res;
  }
}

guardClass(GitHubGit, "cloud git");
