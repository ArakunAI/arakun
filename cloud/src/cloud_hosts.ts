// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// "Only these hosts": an owner may limit a closed machine (cloud_egress.ts) to
// a list. Off by default (docs/adr/0006). It narrows where an agent can send
// what it reads; it does not seal the machine, as GitHub and npm stay allowed
// and both take uploads.

/// The most hosts on a list.
export const MAX_ALLOWED = 100;
/// How long the Worker goes by a list it read, so a change takes at most this
/// long and a busy machine does not ask its object at every request.
const FRESH_MS = 5_000;

/// Always allowed, and shown to the owner: what a machine needs to start, to
/// update and to run its agents. The account's own hosts are too.
export const ALWAYS: readonly string[] = [
  // GitHub, and the release a machine downloads.
  "github.com",
  "api.github.com",
  "release-assets.githubusercontent.com",
  // The adapters, and their signatures.
  "registry.npmjs.org",
  "tuf-repo-cdn.sigstore.dev",
  // The helper of the copies (cloud_copy.ts).
  "auth.docker.io",
  "registry-1.docker.io",
  "production.cloudfront.docker.com",
  "production.cloudflare.docker.com",
  // Claude Code and Codex, with a key or a plan.
  "api.anthropic.com",
  "claude.ai",
  "platform.claude.com",
  "console.anthropic.com",
  "api.openai.com",
  "auth.openai.com",
  "chatgpt.com",
];

const NAME = /^(?:\*\.)?(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z][a-z0-9-]{0,61}[a-z0-9]$/;

/// The list in a request's body, null to allow every host, or what is wrong.
export function parseHosts(given: unknown): string[] | null | { wrong: string } {
  if (given === null) return null;
  if (!Array.isArray(given)) return { wrong: 'expected {"hosts": ["example.com", "*.example.com"]} or {"hosts": null}' };
  if (given.length > MAX_ALLOWED) return { wrong: `a list holds at most ${MAX_ALLOWED} hosts` };
  const hosts = new Set<string>();
  for (const h of given) {
    const host = typeof h === "string" ? h.trim().toLowerCase() : "";
    // `*.com` would allow nearly everything.
    if (host.length > 253 || !NAME.test(host) || (host.startsWith("*.") && host.split(".").length < 3)) {
      return { wrong: `${JSON.stringify(h)} is not a host, such as example.com or *.example.com` };
    }
    hosts.add(host);
  }
  return [...hosts];
}

/// Whether `list` allows a host. `*.example.com` is every name below
/// example.com, and not example.com.
export function allows(list: readonly string[], host: string): boolean {
  return list.some((h) => (h.startsWith("*.") ? host.endsWith(h.slice(1)) : host === h));
}

const read = new Map<string, { list: string[] | null; until: number }>();

/// The machine's whole list, or null when every host is allowed.
export async function listOf(label: string, ask: () => Promise<string[] | null>, nowMs = Date.now()): Promise<string[] | null> {
  const had = read.get(label);
  if (had && had.until > nowMs) return had.list;
  const list = await ask();
  if (read.size >= 1000) read.clear();
  read.set(label, { list, until: nowMs + FRESH_MS });
  return list;
}

/// What a program in the machine reads when a host is not on the list.
export function notAllowed(host: string): Response {
  return new Response(`Arakun Cloud: ${host} is not on this cloud environment's list of hosts. Its owner can add it.\n`, {
    status: 403,
    headers: { "Content-Type": "text/plain; charset=utf-8" },
  });
}
