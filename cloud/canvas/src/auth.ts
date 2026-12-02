// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * Who is calling. The Arakun app and `arakun canvas` send the user's Arakun session as
 * `Authorization: Bearer <token>`, the same token they use with app.arakun.dev. A Verifier
 * turns it into an account id:
 *
 * - Production: AccountWorkerVerifier asks Arakun's account Worker (ACCOUNT_ORIGIN) GET /me,
 *   which answers {github_id, login, flags, …} for a live session and 401 otherwise.
 * - Development and tests: StaticVerifier maps fixed tokens (DEV_TOKENS="token:account,…",
 *   or "token:account:canvas" for an account with the flag).
 *   It is never used when DEPLOY_ENV is "production" or ACCOUNT_ORIGIN is set.
 *
 * Being verified is not enough: the account must not be blocked, and must have the `canvas`
 * flag on the account Worker or be on this backend's D1 allowlist (index.ts).
 */

/** The account Worker's flag that lets an account in (granted by an operator). */
export const CANVAS_FLAG = "canvas";

export interface Account {
  id: string;
  login?: string;
  /** The account Worker's flags for it; none from fixed tokens. */
  flags?: string[];
  /** An operator blocked it: /me still answers for its session, so the caller refuses it. */
  blocked?: boolean;
}

export interface Verifier {
  /** The account for a token, null when the token is not a live session. Throws when unsure. */
  verify(token: string): Promise<Account | null>;
}

export class AccountWorkerVerifier implements Verifier {
  constructor(
    private origin: string,
    private fetcher: typeof fetch = (input, init) => fetch(input, init),
  ) {}

  async verify(token: string): Promise<Account | null> {
    const res = await this.fetcher(new URL("/me", this.origin), {
      headers: { authorization: `Bearer ${token}`, accept: "application/json" },
    });
    if (res.status === 401 || res.status === 403) return null;
    if (!res.ok) throw new Error(`account Worker answered ${res.status}`);
    const me = (await res.json()) as {
      github_id?: unknown;
      login?: unknown;
      flags?: unknown;
      blocked?: unknown;
    };
    if (typeof me.github_id !== "number" && typeof me.github_id !== "string")
      throw new Error("account Worker answered without github_id");
    const flags = Array.isArray(me.flags)
      ? me.flags.filter((f): f is string => typeof f === "string")
      : [];
    return {
      id: String(me.github_id),
      ...(typeof me.login === "string" ? { login: me.login } : {}),
      flags,
      ...(me.blocked === true ? { blocked: true } : {}),
    };
  }
}

/** `token:account` pairs, comma separated; `token:account:flag+flag` gives the account flags. */
export class StaticVerifier implements Verifier {
  private tokens: Map<string, Account>;
  constructor(spec: string) {
    this.tokens = new Map();
    for (const entry of spec.split(",")) {
      const [token, id, flags, ...rest] = entry.trim().split(":");
      if (!token || !id || rest.length) continue;
      this.tokens.set(token, flags ? { id, flags: flags.split("+").filter(Boolean) } : { id });
    }
  }
  async verify(token: string): Promise<Account | null> {
    return this.tokens.get(token) ?? null;
  }
}

/** Refuses everyone: what an unconfigured deployment gets. */
const nobody: Verifier = { verify: async () => null };

export function verifierFor(
  env: Pick<Env, "DEPLOY_ENV" | "ACCOUNT_ORIGIN"> & { DEV_TOKENS?: string; ACCOUNT?: Fetcher },
): Verifier {
  // On the same zone a Worker can't fetch another Worker's route over the public
  // internet, so production reaches the account Worker through a service binding.
  if (env.ACCOUNT_ORIGIN && env.ACCOUNT) {
    const account = env.ACCOUNT;
    return new AccountWorkerVerifier(env.ACCOUNT_ORIGIN, (input, init) =>
      account.fetch(input, init),
    );
  }
  if (env.ACCOUNT_ORIGIN) return new AccountWorkerVerifier(env.ACCOUNT_ORIGIN);
  if (env.DEPLOY_ENV !== "production" && env.DEV_TOKENS) return new StaticVerifier(env.DEV_TOKENS);
  return nobody;
}

/**
 * Tokens that are not a live session are remembered briefly per isolate, keyed by their hash,
 * so a client retrying a dead one does not ask the account Worker each time. Live ones are
 * checked on every request: a sign-out or a block on the account Worker counts at once.
 */
const CACHE_MS = 60_000;
const CACHE_MAX = 200;
const cache = new Map<string, number>();

async function sha256(s: string): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export async function verifyCached(v: Verifier, token: string): Promise<Account | null> {
  const key = await sha256(token);
  const until = cache.get(key);
  if (until !== undefined && until > Date.now()) return null;
  const account = await v.verify(token);
  if (account) return account;
  if (cache.size >= CACHE_MAX) cache.clear();
  cache.set(key, Date.now() + CACHE_MS);
  return null;
}

export function bearer(request: Request): string | null {
  const h = request.headers.get("authorization");
  const m = h && /^Bearer\s+(\S+)$/i.exec(h);
  return m?.[1] ?? null;
}
