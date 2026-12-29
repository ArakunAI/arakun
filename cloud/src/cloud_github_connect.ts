// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Connecting GitHub in the setup of a cloud environment: whether the account
// has the Arakun Cloud GitHub App installed somewhere, and the way there.
//
//   GET  /cloud/github           → { connected }
//   POST /cloud/github/connect   → { url }: the install link, good for an hour
//   GET  /cloud/github/installed → a page: the app's Setup URL, where GitHub
//                                  sends the browser after an install
//
// Without the app's settings the first two answer 503, and the desktop app
// leaves the step out.
//
// An installation on the owner's own GitHub account is found by asking GitHub
// for it. One on an organization is not: the app may not read who is in it. So
// the link carries a one-time `state`, which GitHub hands back to the Setup
// URL with the installation's ID. Anyone can write an ID in that address, so
// it is kept only once the owner's GitHub user is seen to have write access
// to a repository the installation is on.
//
// What is kept says that the step is done and nothing more: no token is given
// for it (cloud_github.ts checks each repository on its own).

import { session } from "./auth";
import { CLOUD_FLAG, githubRequired } from "./access_requests";
import { API, appConfigured, appFetch, appJwt, bearer, githubUserOf, installUrl, revoke, WRITES } from "./cloud_github";
import { b64url, error, hex, now, sha256, type Env } from "./util";
import { report } from "./telemetry";

/// How long a link works: a person may have to ask which repositories to pick.
export const STATE_SECONDS = 3600;
const STATE = /^[A-Za-z0-9_-]{43}$/;
/// How many of an installation's repositories are tried for the owner's
/// access. Whoever installs the app is an admin of all they picked, so the
/// first one answers as a rule.
const TRIED_REPOS = 5;

/// An installation of the app, as GitHub's App API answers it.
interface Installation {
  id: number;
  account?: { id?: number; login?: string } | null;
  suspended_at?: string | null;
}

/// The answer for a /cloud/github route, or null when the path is not one.
export async function cloudGitHub(request: Request, env: Env, url: URL): Promise<Response | null> {
  const path = url.pathname;
  if (path === "/cloud/github/installed") return request.method === "GET" ? installed(env, url) : error(404, "not found");
  const connect = path === "/cloud/github/connect";
  if (!connect && path !== "/cloud/github") return null;
  if (request.method !== (connect ? "POST" : "GET")) return error(404, "not found");
  if (!appConfigured(env)) return error(503, "the GitHub App is not set up here");
  const s = await session(request, env, { flag: CLOUD_FLAG });
  if (!s) return error(401, "not signed in");
  if (s.blocked) return error(403, "blocked");
  if (!s.flagged) return error(403, "this account has no access to cloud machines; ask for it at /cloud/access");
  // A key of its own: asking takes nothing from the account's starts.
  if (!(await env.CLOUD_MACHINE_LIMIT.limit({ key: `github:${s.accountId}` })).success) return error(429, "Asked too often. Try again in a minute.");
  const user = await githubUserOf(env, s.accountId);
  if (user === null) return githubRequired();
  if (connect) return Response.json({ url: await linkFor(env, s.accountId) });
  try {
    return Response.json({ connected: await isConnected(env, s.accountId, user, s.login) });
  } catch (e) {
    report("could not ask GitHub for an installation", e);
    return error(502, "could not reach GitHub");
  }
}

/// A new install link for the account. The one before it stops working.
async function linkFor(env: Env, accountId: number): Promise<string> {
  const state = b64url(crypto.getRandomValues(new Uint8Array(32)));
  await env.DB.prepare(
    `INSERT INTO cloud_github (account_id, state_hash, state_until) VALUES (?1, ?2, ?3)
     ON CONFLICT (account_id) DO UPDATE SET state_hash = ?2, state_until = ?3`,
  )
    .bind(accountId, hex(await sha256(state)), now() + STATE_SECONDS)
    .run();
  return `${installUrl(env)}?state=${state}`;
}

/// Whether the app is installed for the account: the installation it came
/// back from, or one on its own GitHub account.
async function isConnected(env: Env, accountId: number, user: number, login: string): Promise<boolean> {
  const jwt = await appJwt(env);
  const kept = await env.DB.prepare("SELECT installation_id FROM cloud_github WHERE account_id = ?").bind(accountId).first<number | null>("installation_id");
  if (kept) {
    if (works(await installation(`/app/installations/${kept}`, jwt))) return true;
    // Removed or suspended on GitHub since.
    await env.DB.prepare("UPDATE cloud_github SET installation_id = NULL WHERE account_id = ? AND installation_id = ?").bind(accountId, kept).run();
  }
  const own = await installation(`/users/${encodeURIComponent(login)}/installation`, jwt);
  // By ID: the login may be another person's since the last sign-in.
  return works(own) && own.account?.id === user;
}

function works(found: Installation | null): found is Installation {
  return found !== null && !found.suspended_at;
}

/// What GitHub's App API says of one installation; null when there is none.
async function installation(path: string, jwt: string): Promise<Installation | null> {
  const res = await appFetch(`${API}${path}`, { headers: bearer(jwt) });
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`GitHub answered ${res.status} for an installation`);
  return res.json<Installation>();
}

/// GET /cloud/github/installed. The browser that comes here may not be signed
/// in to Arakun, so the state says whose install it is.
async function installed(env: Env, url: URL): Promise<Response> {
  // Only an owner of the organization can install it: GitHub asked them.
  if (url.searchParams.get("setup_action") === "request") return page(REQUESTED);
  const state = url.searchParams.get("state") ?? "";
  const id = Number(url.searchParams.get("installation_id"));
  if (!appConfigured(env) || !STATE.test(state) || !Number.isSafeInteger(id) || id <= 0) return page(BACK);
  // Used up before GitHub is asked anything, so one link asks once.
  const accountId = await env.DB.prepare("UPDATE cloud_github SET state_hash = NULL, state_until = NULL WHERE state_hash = ? AND state_until > ? RETURNING account_id")
    .bind(hex(await sha256(state)), now())
    .first<number>("account_id");
  if (accountId === null) return page(BACK);
  try {
    const user = await githubUserOf(env, accountId);
    if (user === null || !(await mayUse(env, id, user))) return page(NO_ACCESS);
  } catch (e) {
    report("could not check a GitHub installation", e);
    return page(UNCHECKED);
  }
  await env.DB.prepare("UPDATE cloud_github SET installation_id = ? WHERE account_id = ?").bind(id, accountId).run();
  return page(CONNECTED);
}

/// Whether the installation is on the GitHub user's own account, or on a
/// repository that user can write to.
async function mayUse(env: Env, id: number, user: number): Promise<boolean> {
  const jwt = await appJwt(env);
  const found = await installation(`/app/installations/${id}`, jwt);
  if (!works(found)) return false;
  if (found.account?.id === user) return true;
  const made = await appFetch(`${API}/app/installations/${id}/access_tokens`, {
    method: "POST",
    headers: { ...bearer(jwt), "Content-Type": "application/json" },
    body: JSON.stringify({ permissions: { metadata: "read" } }),
  });
  if (!made.ok) throw new Error(`GitHub answered ${made.status} to a token for an installation`);
  const { token } = await made.json<{ token: string }>();
  try {
    const [who, on] = await Promise.all([
      asked<{ login: string }>(`/user/${user}`, token),
      asked<{ repositories: { full_name: string }[] }>(`/installation/repositories?per_page=${TRIED_REPOS}`, token),
    ]);
    const may = await Promise.all(on.repositories.map((r) => writes(r.full_name, who.login, token)));
    return may.includes(true);
  } finally {
    await revoke(token);
  }
}

async function asked<T>(path: string, token: string): Promise<T> {
  const res = await appFetch(`${API}${path}`, { headers: bearer(token) });
  if (!res.ok) throw new Error(`GitHub answered ${res.status} while an installation was checked`);
  return res.json<T>();
}

/// Whether the user can write to a repository. Reading is no sign of it being
/// theirs: GitHub answers "read" for anyone on a public one.
async function writes(repo: string, login: string, token: string): Promise<boolean> {
  const res = await appFetch(`${API}/repos/${repo}/collaborators/${encodeURIComponent(login)}/permission`, { headers: bearer(token) });
  if (res.status === 404) return false;
  if (!res.ok) throw new Error(`GitHub answered ${res.status} for a permission`);
  return WRITES.has((await res.json<{ permission?: string }>()).permission ?? "");
}

const CONNECTED = "GitHub is connected. You can close this page and go back to Arakun.";
const BACK = "You can close this page and go back to Arakun.";
const REQUESTED = "GitHub asked an owner of the organization to approve the Arakun Cloud app. Until they do, choose Skip in Arakun.";
const NO_ACCESS = "Arakun did not connect this: your GitHub account cannot write to the repositories the app is on. Choose a repository you can write to.";
const UNCHECKED = "Arakun could not check the install with GitHub. Choose Connect GitHub in Arakun again.";

/// A page with one of the lines above, never with text from the request.
function page(line: string): Response {
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Arakun</title><style>body{font:16px/1.5 system-ui;display:grid;place-items:center;min-height:90vh;margin:0 24px;color-scheme:light dark}p{max-width:60ch}</style><p>${line}</p></html>`,
    {
      headers: {
        "Content-Type": "text/html; charset=utf-8",
        "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        "Cache-Control": "no-store",
        // The address holds the state.
        "Referrer-Policy": "no-referrer",
        "X-Robots-Tag": "noindex",
      },
    },
  );
}
