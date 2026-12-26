// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// What a cloud machine can reach (docs/adr/0006): the web, through here, and
// nothing else. The container starts without the internet, and Cloudflare
// hands its HTTP on port 80 and HTTPS on port 443 to `CloudEgress`, which
// passes them on to any host and keeps the names of the hosts for KEPT_DAYS.
// github.com and api.github.com go to cloud_github.ts instead. A request to
// Anthropic's or OpenAI's API that carries the machine's placeholder gets the
// owner's key here (cloud_model.ts), and one with a placeholder of its keychain
// the secret, at the secret's hosts (cloud_keychain.ts). The owner may allow only the hosts of a
// list (cloud_hosts.ts).
//
// TLS ends here with a certificate Cloudflare makes for each start. The
// entrypoint adds it to the system's store, where git, curl and Python look;
// `startCommand` tells the tools with a list of their own.
// `arakun-server` reads the store from MIN_SERVER on, so a machine with an
// older one on its disk keeps the open network until it has updated.

import { WorkerEntrypoint } from "cloudflare:workers";
import { HOLD } from "./cloud_copy";
import { allows, listOf, notAllowed } from "./cloud_hosts";
import { fill, headersToFill, isLocked } from "./cloud_keychain";
import { noKey, wantsKey, withKey } from "./cloud_model";
import { SERVER_VERSION } from "./machine_versions";
import { guardClass, report } from "./telemetry";
import { accountHosts, DAY, now, type Env } from "./util";

/// The first release of `arakun-server` that trusts the system's certificates.
export const MIN_SERVER = "v0.49.0";
/// How long the names of the hosts are kept.
export const KEPT_DAYS = 30;
/// The most hosts kept for a machine and a day, so an agent that makes names
/// up cannot fill the table.
export const MAX_HOSTS = 1000;

/// Whether a machine with this server can run with its network closed.
export function trustsStore(version: string | null | undefined): boolean {
  if (!version || !SERVER_VERSION.test(version)) return false;
  const [a, b] = [version, MIN_SERVER].map((v) => v.slice(1).split(".").map(Number)) as [number[], number[]];
  const i = a.findIndex((n, i) => n !== b[i]);
  return i === -1 || a[i]! > b[i]!;
}

const STORE = "/etc/ssl/certs/ca-certificates.crt";
/// For what brings a list of certificates of its own. machine/update runs npm
/// with an environment of its own, so an npm that comes first on its PATH sets
/// Node's variable. Every agent and terminal starts through sudo, which gives
/// them Python's and OpenSSL's from a file.
const TRUST = [
  `printf '#!/bin/sh\\nexport NODE_EXTRA_CA_CERTS=${STORE}\\nexec /usr/local/bin/npm "$@"\\n' >/usr/local/sbin/npm`,
  "chmod 755 /usr/local/sbin/npm",
  `printf 'REQUESTS_CA_BUNDLE=${STORE}\\nSSL_CERT_FILE=${STORE}\\n' >/etc/arakun-ca.env`,
  "echo 'Defaults:arakun env_file=/etc/arakun-ca.env' >/etc/sudoers.d/arakun-ca",
  "chmod 440 /etc/sudoers.d/arakun-ca",
];

/// Answers that come through the Worker have no length, which git and curl can
/// read but libgit2's HTTP client, Cargo's default, cannot: every git dependency
/// would fail. Cargo reads this file for any project on the disk, and a
/// project's own setting wins.
const CARGO = "mkdir -p /.cargo && printf '[net]\\ngit-fetch-with-cli = true\\n' >/.cargo/config.toml";

/// The container's start command: Cargo fetches with git; with the network
/// closed, the tools trust the store first; with a copy to put back, the server
/// waits for it.
export function startCommand(closed: boolean, held: boolean): string[] {
  return ["/bin/sh", "-c", [CARGO, ...(closed ? TRUST : []), ...(held ? [HOLD] : []), "exec /opt/arakun/bin/entrypoint.sh"].join("; ")];
}

interface EgressProps {
  label: string;
  /// The host the machine's server signs in to and dials.
  base: string;
}

/// Gets every web request of a cloud machine except those to GitHub.
export class CloudEgress extends WorkerEntrypoint<Env, EgressProps> {
  override async fetch(request: Request): Promise<Response> {
    const { label, base } = this.ctx.props;
    const host = new URL(request.url).hostname;
    const own = host === base || accountHosts(this.env).includes(host);
    const send = own ? (r: Request) => this.ctx.exports.default.fetch(asMachine(r, label)) : (r: Request) => fetch(r, { redirect: "manual" });
    try {
      const machine = this.env.CLOUD_MACHINE!.getByName(label);
      const list = own ? null : await listOf(label, () => machine.onlyHosts());
      if (list && !allows(list, host)) return notAllowed(host);
      this.ctx.waitUntil(noteHost(this.env, label, host));
      const provider = wantsKey(request);
      if (provider) {
        const key = await machine.modelKey(provider);
        if (!key) return noKey(provider);
        request = withKey(request, provider, key);
      }
      const headers = own ? null : headersToFill(request);
      if (headers) {
        const values = await machine.keychainValues(host);
        if (!values) return isLocked();
        request = fill(request, headers, values);
      }
      if (request.headers.get("Upgrade")?.toLowerCase() === "websocket") return await bridge(request, send);
      return await send(request);
    } catch (e) {
      return new Response(`Arakun Cloud could not reach ${host}: ${e instanceof Error ? e.message : String(e)}\n`, { status: 502 });
    }
  }
}

guardClass(CloudEgress, "cloud egress");

/// A request to this Worker itself, which a fetch from here does not reach.
/// Cloudflare did not see it come in, so what it would have said of the client
/// is the container's own word: it goes, and the machine is the client the rate
/// limits count.
export function asMachine(request: Request, label: string): Request {
  const headers = new Headers(request.headers);
  for (const name of [...headers.keys()]) if (name.startsWith("cf-") || name.startsWith("x-forwarded-") || name === "x-real-ip") headers.delete(name);
  headers.set("CF-Connecting-IP", `cloud-${label}`);
  return new Request(request, { headers });
}

/// Codes a peer may send in a close frame (RFC 6455, 7.4.1).
const sendable = (code: number) => (code >= 1000 && code <= 1014 && ![1004, 1005, 1006].includes(code)) || (code >= 3000 && code <= 4999);

function pipe(from: WebSocket, to: WebSocket): void {
  const end = (code: number, reason: string) => {
    try {
      if (sendable(code)) to.close(code, reason);
      else to.close();
    } catch {
      // Closed already.
    }
  };
  from.addEventListener("message", (e) => {
    try {
      to.send(e.data as string | ArrayBuffer);
    } catch {
      from.close(1011, "the other side is gone");
    }
  });
  from.addEventListener("close", (e) => end(e.code, e.reason));
  from.addEventListener("error", () => end(1011, "connection lost"));
}

/// Passes a WebSocket on. The runtime does not hand a socket it fetched back to
/// a container, so this holds both ends and copies between them.
async function bridge(request: Request, send: (r: Request) => Promise<Response>): Promise<Response> {
  const headers = new Headers(request.headers);
  // The handshake with the other side is the runtime's own.
  for (const h of ["Sec-WebSocket-Key", "Sec-WebSocket-Version", "Sec-WebSocket-Extensions", "Connection"]) headers.delete(h);
  headers.set("Upgrade", "websocket");
  const res = await send(new Request(request.url, { headers }));
  const far = res.webSocket;
  if (!far) return res;
  const { 0: near, 1: ours } = new WebSocketPair();
  pipe(far, ours);
  pipe(ours, far);
  ours.accept();
  far.accept();
  const protocol = res.headers.get("Sec-WebSocket-Protocol");
  return new Response(null, { status: 101, webSocket: near, headers: protocol ? { "Sec-WebSocket-Protocol": protocol } : {} });
}

const today = () => Math.floor(now() / DAY);
/// What this isolate wrote already, by machine and day, so a busy machine
/// writes each host about once and not at every request.
const noted = new Map<string, Set<string>>();

/// Keeps that the machine reached `host` today. Never throws.
export async function noteHost(env: Env, label: string, host: string): Promise<void> {
  const day = today();
  const key = `${label}/${day}`;
  let hosts = noted.get(key);
  if (!hosts) {
    if (noted.size >= 1000) noted.clear();
    noted.set(key, (hosts = new Set()));
  }
  if (hosts.has(host) || hosts.size >= MAX_HOSTS) return;
  hosts.add(host);
  try {
    await env.DB.prepare(
      `INSERT OR IGNORE INTO cloud_hosts (label, day, host)
       SELECT ?1, ?2, ?3 WHERE (SELECT COUNT(*) FROM cloud_hosts WHERE label = ?1 AND day = ?2) < ${MAX_HOSTS}`,
    )
      .bind(label, day, host.slice(0, 253))
      .run();
  } catch (e) {
    hosts.delete(host);
    report("cloud egress: could not keep a host", e, { label });
  }
}

/// The hosts a machine reached, the latest day first: `day` as YYYY-MM-DD.
export async function hostsOf(env: Env, label: string): Promise<{ day: string; hosts: string[] }[]> {
  const rows = await env.DB.prepare("SELECT day, host FROM cloud_hosts WHERE label = ? ORDER BY day DESC, host").bind(label).all<{ day: number; host: string }>();
  const days = new Map<number, string[]>();
  for (const { day, host } of rows.results) days.set(day, [...(days.get(day) ?? []), host]);
  return [...days].map(([day, hosts]) => ({ day: new Date(day * DAY * 1000).toISOString().slice(0, 10), hosts }));
}

/// The daily run: removes what is past KEPT_DAYS, and what a request that was
/// still under way wrote for a machine that is gone.
export async function sweepHosts(env: Env): Promise<void> {
  await env.DB.prepare("DELETE FROM cloud_hosts WHERE day <= ? OR label NOT IN (SELECT label FROM cloud_machines)")
    .bind(today() - KEPT_DAYS)
    .run();
}
