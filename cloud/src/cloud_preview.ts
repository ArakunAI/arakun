// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Previews: the owner opens a web server that runs in a cloud machine, at
// `<port>-<label>.<PREVIEW_HOST>` (docs/adr/0011). Nobody else can.
//
// The app asks the account host for a link with a ticket, which works once and
// for a minute. The preview's host trades it for a cookie of its own, good for
// that port of that machine while the sign-in that asked for it lasts. The
// machine's object keeps only hashes of both.
//
// What runs there is an agent's, so it is not trusted: it never sees the
// preview's cookie, and it cannot set one for a wider domain in its answers.
// Its server sees requests for `localhost:<port>`, as on the owner's own
// computer: development servers refuse hosts they do not know.

import { cookie } from "./auth";
import { CLOUD_FLAG } from "./access_requests";
import { b64url, hex, now, sha256, type Env } from "./util";

export const PREVIEW_COOKIE = "__Host-arakun_preview";
/// Where a ticket is traded. The server in the machine never gets this path.
export const OPEN_PATH = "/.arakun/open";
export const TICKET_MS = 60_000;
export const OPEN_MS = 12 * 60 * 60 * 1000;
/// How long a preview goes by the last look at its sign-in.
const CHECKED_MS = 60_000;
/// The tickets and open previews a machine keeps; the oldest goes first.
const MAX_KEPT = 50;
/// The machine's own server (machine/entrypoint.sh).
const OWN_PORT = 7474;

const SECRET = /^[A-Za-z0-9_-]{43}$/;

/// A port a preview may open: not a system one, and not Arakun's own.
export function isPort(v: unknown): v is number {
  return typeof v === "number" && Number.isInteger(v) && v >= 1024 && v <= 65535 && v !== OWN_PORT;
}

export interface Target {
  label: string;
  port: number;
}

/// The machine and port a host names, or null for any other host.
export function previewOf(hostname: string, env: Pick<Env, "PREVIEW_HOST">): Target | null {
  if (!env.PREVIEW_HOST || !hostname.endsWith(`.${env.PREVIEW_HOST}`)) return null;
  const m = /^(\d{4,5})-([a-z2-7]{16})$/.exec(hostname.slice(0, -env.PREVIEW_HOST.length - 1));
  const port = Number(m?.[1]);
  return m && isPort(port) && String(port) === m[1] ? { label: m[2]!, port } : null;
}

export function linkTo(host: string, { label, port }: Target, ticket: string): string {
  return `https://${port}-${label}.${host}${OPEN_PATH}?ticket=${ticket}`;
}

/// A request to a preview's host. One with neither a ticket nor a cookie does
/// not reach the machine's object.
export async function previewFetch(request: Request, env: Env, target: Target): Promise<Response> {
  const url = new URL(request.url);
  const given = url.pathname === OPEN_PATH ? url.searchParams.get("ticket") : cookie(request, PREVIEW_COOKIE);
  if (!env.CLOUD_MACHINE || !given || !SECRET.test(given)) return closed();
  // Previews are one site to a browser, so it sends the cookie when a page of
  // another machine asks. Only this machine's own pages may.
  const origin = request.headers.get("Origin");
  if (origin !== null && !(URL.canParse(origin) && previewOf(new URL(origin).hostname, env)?.label === target.label)) return closed();
  return env.CLOUD_MACHINE.getByName(target.label).fetch(request);
}

interface Kept {
  kind: "ticket" | "open";
  port: number;
  /// The public id of the account's session that asked for it.
  session: string;
  until: number;
}
type Store = Pick<DurableObjectStorage, "get" | "put">;

/// A machine's tickets and open previews, in its object.
export class Previews {
  /// When each sign-in was last seen to hold, in memory only.
  private readonly checked = new Map<string, number>();

  constructor(
    private readonly storage: Store,
    private readonly env: Env,
  ) {}

  private async keep(entry: Kept): Promise<string> {
    const secret = b64url(crypto.getRandomValues(new Uint8Array(32)));
    const hash = hex(await sha256(secret));
    const kept = await this.kept();
    kept[hash] = entry;
    const last = Object.entries(kept).sort(([, a], [, b]) => a.until - b.until).slice(-MAX_KEPT);
    await this.storage.put("previews", Object.fromEntries(last));
    return secret;
  }

  private async kept(): Promise<Record<string, Kept>> {
    const all = (await this.storage.get<Record<string, Kept>>("previews")) ?? {};
    return Object.fromEntries(Object.entries(all).filter(([, k]) => k.until > Date.now()));
  }

  ticket(port: number, session: string): Promise<string> {
    return this.keep({ kind: "ticket", port, session, until: Date.now() + TICKET_MS });
  }

  /// The secret of an open preview for a ticket, which is then used up.
  async trade(ticket: string, port: number, accountId: number): Promise<string | null> {
    const hash = hex(await sha256(ticket));
    const kept = await this.kept();
    const had = kept[hash];
    if (had?.kind !== "ticket" || had.port !== port) return null;
    delete kept[hash];
    await this.storage.put("previews", kept);
    if (!(await this.holds(had.session, accountId))) return null;
    return this.keep({ kind: "open", port, session: had.session, until: Date.now() + OPEN_MS });
  }

  async allows(secret: string, port: number, accountId: number): Promise<boolean> {
    const had = (await this.kept())[hex(await sha256(secret))];
    return had?.kind === "open" && had.port === port && (await this.holds(had.session, accountId));
  }

  /// Whether the sign-in still lasts and its account may use cloud machines.
  private async holds(session: string, accountId: number): Promise<boolean> {
    if ((this.checked.get(session) ?? 0) > Date.now() - CHECKED_MS) return true;
    const row = await this.env.DB.prepare(
      `SELECT 1 FROM sessions s JOIN accounts a ON a.id = s.account_id JOIN user_flags f ON f.account_id = a.id AND f.flag = ?3
       WHERE s.id = ?1 AND s.account_id = ?2 AND s.expires_at > ?4 AND a.blocked_at IS NULL`,
    )
      .bind(session, accountId, CLOUD_FLAG, now())
      .first();
    if (row) this.checked.set(session, Date.now());
    else this.checked.delete(session);
    return row !== null;
  }
}

/// The request as the server in the machine gets it.
export function inward(request: Request, port: number): Request {
  const url = new URL(request.url);
  const at = `http://localhost:${port}`;
  const headers = new Headers(request.headers);
  for (const name of [...headers.keys()]) if (name.startsWith("cf-") || name.startsWith("x-forwarded-") || name === "x-real-ip") headers.delete(name);
  if (headers.get("Origin") === url.origin) headers.set("Origin", at);
  const cookies = (headers.get("Cookie") ?? "").split(/;\s*/).filter((c) => c !== "" && !c.startsWith(`${PREVIEW_COOKIE}=`));
  if (cookies.length > 0) headers.set("Cookie", cookies.join("; "));
  else headers.delete("Cookie");
  return new Request(at + url.pathname + url.search, new Request(request, { headers, redirect: "manual" }));
}

/// Its answer as the browser gets it.
export function outward(res: Response, port: number): Response {
  if (res.webSocket) return res;
  const out = new Response(res.body, res);
  const cookies = out.headers.getSetCookie();
  out.headers.delete("Set-Cookie");
  for (const c of cookies) {
    // One with a domain would reach Arakun's other hosts.
    if (!/;\s*domain\s*=/i.test(c) && !c.trimStart().startsWith(`${PREVIEW_COOKIE}=`)) out.headers.append("Set-Cookie", c);
  }
  const to = out.headers.get("Location");
  if (to) out.headers.set("Location", to.replace(new RegExp(`^https?://(?:localhost|127\\.0\\.0\\.1|0\\.0\\.0\\.0):${port}(?=[/?#]|$)`), "") || "/");
  out.headers.set("X-Robots-Tag", "noindex");
  return out;
}

export function opened(secret: string): Response {
  return new Response(null, {
    status: 302,
    headers: {
      Location: "/",
      "Set-Cookie": `${PREVIEW_COOKIE}=${secret}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=${OPEN_MS / 1000}`,
      "Cache-Control": "no-store",
      "Referrer-Policy": "no-referrer",
    },
  });
}

function page(status: number, title: string, text: string): Response {
  return new Response(
    `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>${title}</title><style>body{font:16px/1.5 system-ui;max-width:34rem;margin:20vh auto;padding:0 1rem;color-scheme:light dark}</style><h1>${title}</h1><p>${text}</p></html>`,
    { status, headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", "X-Robots-Tag": "noindex" } },
  );
}

export const closed = () => page(401, "This preview is not open", "Open it again from Arakun. Only the owner of the cloud environment can.");
export const asleep = () => page(503, "The cloud environment is asleep", "Wake it in Arakun, start the server again, then reload this page.");
export const silent = (port: number) =>
  page(502, `Nothing answers on port ${port}`, `Check that the server runs and listens on 0.0.0.0, not only on 127.0.0.1 or localhost. Many have a flag for it, such as --host 0.0.0.0.`);
