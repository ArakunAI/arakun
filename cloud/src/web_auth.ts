// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Sign-in for the phone page, with GitHub's web flow: a redirect to GitHub,
// and back with a one-time code. The code is traded for a user access token,
// and from there it is the app's sign-in (`verifyAndRevoke`, `newSession`):
// the token is checked, read for the email, revoked, and a session of ours
// goes into a cookie. The page never sees a GitHub token.
//
// The `state` ties the callback to the browser that started it. Without it,
// a foreign page could send a victim's browser to the callback with the
// attacker's code and sign the victim in as the attacker.
//
// The desktop app signs in through the same callback, since the OAuth App has
// one. It opens GitHub itself, with a `state` that names the port it listens
// on, and the callback passes the code on to that port of the browser's own
// computer. The app checks the `state` and trades the code with the PKCE
// verifier only it has (`POST /auth/github`), so the code alone is worth
// nothing to whoever sees it on the way.

import { CALLBACK, cookie, exchangeCode, githubIdentity, MAX_CODE, MAX_SESSION_DAYS, newSession, SESSION_COOKIE, SESSION_TOKEN, signInAllowed, verifyAndRevoke } from "./auth";
import { recheckAccount } from "./machines";
import { DAY, b64url, discard, hex, sha256, type Env } from "./util";
import { report } from "./telemetry";

/// `__Host-`, as the session cookie: a sibling host under the same domain
/// cannot plant a state of its own and sign the browser in to its account.
/// The prefix needs `Path=/`, so every request carries it for the ten minutes
/// it lives.
const OAUTH_COOKIE = "__Host-arakun_oauth";
/// Ten minutes to get through GitHub's page.
const OAUTH_SECONDS = 600;
/// The `state` of the app's sign-in: the port it listens on, and 32 random
/// bytes in base64url that it checks when the code comes back.
const APP_STATE = /^app\.([1-9]\d{3,4})\.[A-Za-z0-9_-]{43}$/;

/// The browser comes to both routes by itself, so every failure sends it back
/// to the page, which says the sign-in failed: JSON would be shown as it is.
const FAILED = "/?sign_in=failed";

/// Not counted against the sign-in limit: it asks nothing of GitHub or D1.
/// The callback counts, so one sign-in counts once.
export async function webAuthStart(request: Request, env: Env): Promise<Response> {
  if (!env.GITHUB_CLIENT_ID || !env.GITHUB_CLIENT_SECRET) return redirect(FAILED);
  const state = b64url(crypto.getRandomValues(new Uint8Array(32)));
  const url = new URL("https://github.com/login/oauth/authorize");
  url.searchParams.set("client_id", env.GITHUB_CLIENT_ID);
  url.searchParams.set("state", state);
  url.searchParams.set("scope", "user:email");
  url.searchParams.set("redirect_uri", `${new URL(request.url).origin}${CALLBACK}`);
  const res = new Response(null, { status: 302, headers: { Location: url.toString() } });
  // Lax, so the cookie comes back with GitHub's redirect, a top-level GET.
  res.headers.append("Set-Cookie", `${OAUTH_COOKIE}=${state}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=${OAUTH_SECONDS}`);
  return res;
}

export async function webAuthCallback(request: Request, env: Env): Promise<Response> {
  const app = toApp(new URL(request.url).searchParams);
  if (app) return app;
  // The state cookie is single use: every outcome clears it.
  const done = (res: Response): Response => {
    res.headers.append("Set-Cookie", `${OAUTH_COOKIE}=; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=0`);
    return res;
  };
  // What the page learns on a failure is only that it failed: no answer of
  // GitHub, and nothing the request sent, goes back.
  const failed = () => done(redirect(FAILED));
  try {
    return await callback(request, env, done, failed);
  } catch (e) {
    // The router would answer 500 for a throw, without the cookie cleared.
    report("GitHub sign-in callback failed", e);
    return failed();
  }
}

async function callback(request: Request, env: Env, done: (res: Response) => Response, failed: () => Response): Promise<Response> {
  const url = new URL(request.url);
  // A stale or doubled callback (the back button, a second tab) ends here.
  if (!(await sameState(url.searchParams.get("state"), cookie(request, OAUTH_COOKIE)))) return failed();
  if (!(await signInAllowed(request, env))) return failed();
  if (!env.GITHUB_CLIENT_ID || !env.GITHUB_CLIENT_SECRET) return failed();

  // No code when the user refused on GitHub's page.
  const code = url.searchParams.get("code");
  if (!code || code.length > MAX_CODE) return failed();
  const got = await exchangeCode({ code, redirectUri: `${url.origin}${CALLBACK}` }, env.GITHUB_CLIENT_ID, env.GITHUB_CLIENT_SECRET);
  if (!("token" in got)) return failed();
  const user = await verifyAndRevoke(got.token, env);
  if (user instanceof Response) {
    await discard(user);
    return failed();
  }

  const made = await newSession(env, githubIdentity(user), platform(request.headers.get("User-Agent") ?? ""), "phone");
  // After the new session, which is what tells us the account: a sign-in by a
  // GitHub user with no account yet has no old session of it to end.
  await endReplacedSession(request, env, made.account_id, made.session);
  return done(withSessionCookie(redirect("/"), made.session));
}

/// The page that takes the browser on to the app on this computer, for a
/// `state` of the app's sign-in; null for any other. A page rather than a
/// redirect: GitHub's own page may only send its form to our host, and a
/// browser can hold every redirect after it to that. The link is for a
/// browser that does not go on by itself.
function toApp(query: URLSearchParams): Response | null {
  const state = query.get("state") ?? "";
  const port = Number(APP_STATE.exec(state)?.[1] ?? 0);
  if (port < 1024 || port > 65535) return null;
  const code = query.get("code");
  const refusal = query.get("error") ?? "";
  const to = new URL(`http://127.0.0.1:${port}/callback`);
  if (code && code.length <= MAX_CODE) to.searchParams.set("code", code);
  else to.searchParams.set("error", /^[a-z_]{1,64}$/.test(refusal) ? refusal : "failed");
  to.searchParams.set("state", state);
  const href = to.toString().replaceAll("&", "&amp;");
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta http-equiv="refresh" content="0;url=${href}"><title>Arakun</title><style>body{font:16px/1.5 system-ui;display:grid;place-items:center;min-height:90vh;margin:0;color-scheme:light dark}a{color:inherit}</style><p>Going back to Arakun. <a href="${href}">Continue</a> if nothing happens.</p></html>`,
    {
      headers: {
        "Content-Type": "text/html; charset=utf-8",
        "Content-Security-Policy": "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        // The address holds the code.
        "Referrer-Policy": "no-referrer",
        "X-Robots-Tag": "noindex",
      },
    },
  );
}

/// The answer with the session's cookie. The session's row says when it ends,
/// and use renews it. The cookie lives as long as a session can at most, so
/// the browser does not drop it first and leave a row behind that nobody can
/// use.
export function withSessionCookie(res: Response, session: string): Response {
  res.headers.append("Set-Cookie", `${SESSION_COOKIE}=${session}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=${MAX_SESSION_DAYS * DAY}`);
  return res;
}

/// A browser that signs in again over a session cookie it still holds: that
/// session's row goes, or it would stay listed as a signed-in device no
/// browser can use. Only a session of the account signing in: one of
/// another account is not this sign-in's to end.
export async function endReplacedSession(request: Request, env: Env, accountId: number, current: string): Promise<void> {
  const old = cookie(request, SESSION_COOKIE);
  if (!old || old === current || !SESSION_TOKEN.test(old)) return;
  const result = await env.DB.prepare("DELETE FROM sessions WHERE token_hash = ? AND account_id = ?").bind(hex(await sha256(old)), accountId).run();
  if (result.meta.changes > 0) await recheckAccount(env, accountId);
}

function redirect(location: string): Response {
  return new Response(null, { status: 302, headers: { Location: location } });
}

/// Both present and equal. Compared as SHA-256 hashes, which are all one
/// length and leave nothing to time.
async function sameState(state: string | null, saved: string | null): Promise<boolean> {
  if (!state || !saved) return false;
  const [a, b] = await Promise.all([sha256(state), sha256(saved)]);
  return hex(a) === hex(b);
}

/// A name for the signed-in device from the browser's User-Agent. The mobile
/// systems are asked first: their agents also say "Mac OS X" or "Linux".
export function platform(userAgent: string): string {
  for (const [pattern, name] of [
    [/iPhone/, "iPhone"],
    [/iPad/, "iPad"],
    [/Android/, "Android"],
    [/Mac/, "Mac"],
    [/Windows/, "Windows"],
    [/Linux/, "Linux"],
  ] as const) {
    if (pattern.test(userAgent)) return name;
  }
  return "Browser";
}
