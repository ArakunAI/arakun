// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Signed tokens for the services that take a private key of ours: Apple's push
// service and App Store Connect (ES256), and Google's service accounts (RS256).

import { b64url, discard, utf8 } from "./util";
import { log, report } from "./telemetry";

/// A PEM "PRIVATE KEY" (PKCS#8), as Apple's .p8 and Google's JSON hold it.
export async function importPkcs8(pem: string, algorithm: SubtleCryptoImportKeyAlgorithm): Promise<CryptoKey | null> {
  const body = pem
    .replace(/\\n/g, "\n")
    .replace(/-----(BEGIN|END) PRIVATE KEY-----/g, "")
    .replace(/\s+/g, "");
  try {
    const der = Uint8Array.from(atob(body), (c) => c.charCodeAt(0));
    return await crypto.subtle.importKey("pkcs8", der, algorithm, false, ["sign"]);
  } catch (e) {
    report("jwt: the private key does not import", e);
    return null;
  }
}

export async function signJwt(header: object, claims: object, key: CryptoKey, algorithm: SubtleCryptoSignAlgorithm): Promise<string> {
  const signing = `${b64url(utf8(JSON.stringify(header)))}.${b64url(utf8(JSON.stringify(claims)))}`;
  const sig = new Uint8Array(await crypto.subtle.sign(algorithm, key, utf8(signing)));
  return `${signing}.${b64url(sig)}`;
}

export interface ServiceAccount {
  project_id: string;
  client_email: string;
  private_key: string;
  token_uri?: string;
}

export function serviceAccount(json: string | undefined): ServiceAccount | null {
  if (!json) return null;
  try {
    const a = JSON.parse(json) as Partial<ServiceAccount>;
    if (typeof a.project_id !== "string" || typeof a.client_email !== "string" || typeof a.private_key !== "string") return null;
    return a as ServiceAccount;
  } catch {
    return null;
  }
}

/// Access tokens while they are good, per isolate, by account and scope.
const googleTokens = new Map<string, { token: string; until: number }>();

const googleKey = (account: ServiceAccount, scope: string) => `${account.client_email} ${scope}`;

/// An OAuth access token for `scope`, from the service account's key (RFC 7523).
export async function googleAccess(account: ServiceAccount, scope: string): Promise<string | null> {
  const now = Math.floor(Date.now() / 1000);
  const cached = googleTokens.get(googleKey(account, scope));
  if (cached && cached.until > now + 60) return cached.token;
  const key = await importPkcs8(account.private_key, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" });
  if (!key) return null;
  const tokenUri = account.token_uri ?? "https://oauth2.googleapis.com/token";
  const assertion = await signJwt(
    { alg: "RS256", typ: "JWT" },
    { iss: account.client_email, scope, aud: tokenUri, iat: now, exp: now + 3600 },
    key,
    { name: "RSASSA-PKCS1-v1_5" },
  );
  try {
    const res = await fetch(tokenUri, {
      method: "POST",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer", assertion }).toString(),
    });
    if (!res.ok) {
      log.error("jwt: Google refused the service account", { status: res.status });
      await discard(res);
      return null;
    }
    const j = await res.json<{ access_token?: string; expires_in?: number }>();
    if (typeof j.access_token !== "string") return null;
    googleTokens.set(googleKey(account, scope), { token: j.access_token, until: now + (j.expires_in ?? 3600) });
    return j.access_token;
  } catch (e) {
    report("jwt: Google could not be reached", e);
    return null;
  }
}

/// Forgets one token, after Google refused it.
export function forgetGoogleAccess(account: ServiceAccount, scope: string): void {
  googleTokens.delete(googleKey(account, scope));
}

/// Forgets every token, for tests that change the secrets.
export function forgetGoogleTokens(): void {
  googleTokens.clear();
}
