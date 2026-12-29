// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// iOS beta testers, through the App Store Connect API: an admitted sign-up
// joins the external TestFlight group ASC_BETA_GROUP, and Apple emails the
// invite. beta.ts calls it when the operator decides.
//
// https://developer.apple.com/documentation/appstoreconnectapi

import { importPkcs8, signJwt } from "../jwt";
import { log } from "../telemetry";
import type { Env } from "../util";

const API = "https://api.appstoreconnect.apple.com";
const TIMEOUT_MS = 10_000;
/// Apple takes a token that lives 20 minutes at most. Each lives 19, for a
/// clock that is a little off, and is used for 15.
const TOKEN_LIFE = 19 * 60;
const TOKEN_FOR = 15 * 60;
/// The longest message kept and shown (`invite_error` in migration 0037).
const MAX_MESSAGE = 500;

/// Why the store did not do it, in words for the operator. Never has the
/// tester's email.
export class StoreError extends Error {
  constructor(
    message: string,
    /// What the operator's request is answered with.
    readonly status = 502,
  ) {
    super(message);
    this.name = "StoreError";
  }
}

interface Keys {
  key: string;
  keyId: string;
  issuer: string;
  group: string;
}

function keysOf(env: Env): Keys | null {
  const { ASC_KEY: key, ASC_KEY_ID: keyId, ASC_ISSUER_ID: issuer, ASC_BETA_GROUP: group } = env;
  return key && keyId && issuer && group ? { key, keyId, issuer, group } : null;
}

/// Whether the Worker has all it needs to change the TestFlight group.
export function connected(env: Env): boolean {
  return keysOf(env) !== null;
}

/// Adds the email to the group and answers Apple's ID of the tester. Adding
/// one who is in it already changes nothing.
export async function addTester(env: Env, email: string): Promise<string> {
  const { group } = need(env);
  const created = await ask(env, "POST", "/v1/betaTesters", {
    data: {
      type: "betaTesters",
      attributes: { email },
      relationships: { betaGroups: { data: [{ type: "betaGroups", id: group }] } },
    },
  });
  if (created.ok) return idOf(created.body);
  // 409 when Apple knows the tester already, but for other conflicts too: with
  // no such tester, what Apple said is the reason.
  const known = created.status === 409 ? await findTester(env, email) : null;
  if (known === null) throw refused(created, email);
  const joined = await ask(env, "POST", `/v1/betaGroups/${encodeURIComponent(group)}/relationships/betaTesters`, linkage(known));
  if (!joined.ok) throw refused(joined, email);
  return known;
}

/// Takes a tester out of the group. `ref` is Apple's ID, or null for one added
/// by hand, who is looked up by email. One who is not there counts as removed.
export async function removeTester(env: Env, ref: string | null, email: string): Promise<void> {
  const { group } = need(env);
  const id = ref ?? (await findTester(env, email));
  if (id === null) return;
  const removed = await ask(env, "DELETE", `/v1/betaGroups/${encodeURIComponent(group)}/relationships/betaTesters`, linkage(id));
  if (removed.ok) return;
  // A 404 may also be a wrong group, which must not pass for a removal.
  if (removed.status === 404 && (await findTester(env, email)) === null) return;
  throw refused(removed, email);
}

/// Has Apple email the invite again.
export async function reinvite(env: Env, ref: string, email: string): Promise<void> {
  const { group } = need(env);
  // The invite names the app, which the group knows.
  const app = await ask(env, "GET", `/v1/betaGroups/${encodeURIComponent(group)}/app`);
  if (!app.ok) throw refused(app, email);
  const sent = await ask(env, "POST", "/v1/betaTesterInvitations", {
    data: {
      type: "betaTesterInvitations",
      relationships: {
        app: { data: { type: "apps", id: idOf(app.body) } },
        // Apple marks it deprecated and has nothing else that names the tester.
        betaTester: { data: { type: "betaTesters", id: ref } },
      },
    },
  });
  if (!sent.ok) throw refused(sent, email);
}

const linkage = (id: string) => ({ data: [{ type: "betaTesters", id }] });

async function findTester(env: Env, email: string): Promise<string | null> {
  const found = await ask(env, "GET", `/v1/betaTesters?${new URLSearchParams({ "filter[email]": email })}`);
  if (!found.ok) throw refused(found, email);
  const list = (found.body as { data?: { id?: unknown; attributes?: { email?: unknown } }[] } | null)?.data;
  // Checked again here, so a loose match never touches someone else.
  const same = (given: unknown) => typeof given === "string" && given.toLowerCase() === email.toLowerCase();
  const id = Array.isArray(list) ? list.find((t) => same(t.attributes?.email))?.id : undefined;
  return typeof id === "string" ? id : null;
}

function idOf(body: unknown): string {
  const id = (body as { data?: { id?: unknown } } | null)?.data?.id;
  if (typeof id !== "string") throw new StoreError("App Store Connect sent an answer without an ID.");
  return id;
}

function need(env: Env): Keys {
  const keys = keysOf(env);
  if (!keys) throw new StoreError("App Store Connect is not connected.");
  return keys;
}

interface Answer {
  ok: boolean;
  status: number;
  body: unknown;
}

async function ask(env: Env, method: string, path: string, body?: object): Promise<Answer> {
  const keys = need(env);
  const jwt = await tokenFor(keys);
  let res: Response;
  let text: string;
  try {
    res = await fetch(`${API}${path}`, {
      method,
      headers: { authorization: `Bearer ${jwt}`, ...(body ? { "content-type": "application/json" } : {}) },
      ...(body ? { body: JSON.stringify(body) } : {}),
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    text = await res.text();
  } catch {
    // Not the error itself: its text may have the URL, and that the email.
    log.error("app store: App Store Connect could not be reached", { method });
    throw new StoreError("App Store Connect could not be reached. Try again.");
  }
  // The next call makes a new token.
  if (res.status === 401) token = null;
  let parsed: unknown = null;
  try {
    parsed = JSON.parse(text);
  } catch {
    // A 204 has no body, and a proxy's error page is not JSON.
  }
  return { ok: res.ok, status: res.status, body: parsed };
}

/// Apple's reason, without the email it may repeat.
function refused(answer: Answer, email: string): StoreError {
  const errors = (answer.body as { errors?: { code?: unknown; detail?: unknown }[] } | null)?.errors;
  const first = Array.isArray(errors) ? errors[0] : undefined;
  log.error("app store: App Store Connect refused", { status: answer.status, code: typeof first?.code === "string" ? first.code : "" });
  if (typeof first?.detail !== "string" || first.detail === "") return new StoreError(`App Store Connect answered with error ${answer.status}.`);
  const detail = first.detail.replace(new RegExp(email.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi"), "the email");
  return new StoreError(`App Store Connect: ${detail}`.slice(0, MAX_MESSAGE));
}

let token: { jwt: string; at: number; key: string } | null = null;

async function tokenFor({ key: pem, keyId, issuer }: Keys): Promise<string> {
  const now = Math.floor(Date.now() / 1000);
  const cacheKey = `${issuer}/${keyId}`;
  if (token && token.key === cacheKey && now - token.at < TOKEN_FOR) return token.jwt;
  const key = await importPkcs8(pem, { name: "ECDSA", namedCurve: "P-256" });
  if (!key) throw new StoreError("The App Store Connect key (ASC_KEY) is not a valid .p8 key.");
  const jwt = await signJwt(
    { alg: "ES256", kid: keyId, typ: "JWT" },
    { iss: issuer, iat: now, exp: now + TOKEN_LIFE, aud: "appstoreconnect-v1" },
    key,
    { name: "ECDSA", hash: "SHA-256" },
  );
  token = { jwt, at: now, key: cacheKey };
  return jwt;
}

/// Forgets the cached token, for tests that change the secrets.
export function forgetToken(): void {
  token = null;
}
