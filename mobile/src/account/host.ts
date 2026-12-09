// Where the native app signs in, and where its session may go. The phone
// page needs none of this: the account host serves it, so it asks its own
// origin and its session is a cookie (src/lib/relay.js). The rules are the
// iOS app's (ios/ArakunKit/Sources/ArakunKit/Account.swift).

/**
 * The account host: sign-in, the account's computers, and the relay. Asked
 * by its arakun.dev name, as the desktop and the iOS app ask it, until
 * app.arakun.ai answers; `canonical` already stores and compares it as that.
 */
export const ACCOUNT_HOST = "https://app.arakun.dev";

/**
 * The GitHub OAuth App the default host checks tokens against: the desktop's,
 * in src/arakun_teams/api.rs. Another host names its own at `/auth/config`.
 */
export const GITHUB_CLIENT_ID = "Ov23lipgmMeATCa5aTr3";

const LOCAL = new Set(["localhost", "127.0.0.1", "::1", "[::1]"]);

/**
 * Whether a session may go to `url`. It rides in a header on every call, so
 * plain http only to this machine (`wrangler dev`), and never to an address
 * that names a user, which could hide where it goes.
 */
export function carriesSessions(url: string): boolean {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return false;
  }
  if (!u.hostname || u.username || u.password) return false;
  switch (u.protocol) {
    case "https:":
    case "wss:":
      return true;
    case "http:":
    case "ws:":
      return LOCAL.has(u.hostname.toLowerCase());
    default:
      return false;
  }
}

/** The names under arakun.dev that moved to arakun.ai, "" for the apex. A relay label host stays. */
const MOVED = new Set(["", "www", "app", "artifacts", "canvas", "teams", "doop"]);

/**
 * `origin`, an address or a bare host, in the form to compare and store by.
 * `x.arakun.dev` and `x.arakun.ai` are one server (docs/adr/0008), so a moved
 * name is given on arakun.ai; scheme and host are lower case, and a trailing
 * slash and port 443 go. A lookalike such as `app.arakun.dev.evil.com` keeps
 * its host.
 */
export function canonical(origin: string): string {
  let rest = origin.trim();
  let scheme = "";
  const sep = rest.indexOf("://");
  if (sep >= 0) {
    scheme = rest.slice(0, sep).toLowerCase();
    rest = rest.slice(sep + 3);
  }
  const end = rest.search(/[/?#]/);
  let authority = (end < 0 ? rest : rest.slice(0, end)).toLowerCase();
  let tail = end < 0 ? "" : rest.slice(end);
  if (tail.endsWith("/")) tail = tail.slice(0, -1);
  if (authority.endsWith(":443") && ["", "https", "wss"].includes(scheme)) authority = authority.slice(0, -4);

  // A name before `@` is a user, not the host.
  const at = authority.lastIndexOf("@") + 1;
  const user = authority.slice(0, at);
  let name = authority.slice(at);
  let port = "";
  const colon = name.lastIndexOf(":");
  if (colon >= 0 && !name.endsWith("]")) {
    port = name.slice(colon);
    name = name.slice(0, colon);
  }
  const dotted = `.${name}`;
  if (dotted.endsWith(".arakun.dev")) {
    const sub = dotted.slice(1, -".arakun.dev".length);
    if (MOVED.has(sub)) name = sub ? `${sub}.arakun.ai` : "arakun.ai";
  }
  return (scheme ? `${scheme}://` : "") + user + name + port + tail;
}

/** Whether `a` and `b` name the same server, either name of a moved host. */
export function sameServer(a: string, b: string): boolean {
  return canonical(a) === canonical(b);
}
