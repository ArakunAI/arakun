// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The keychain secrets of a cloud machine (cloud_machine.ts): the ones the
// owner's device gave it out of the account's sealed keychain (keychain.ts,
// docs/adr/0014).
//
// The agents get a placeholder in each secret's variable. `CloudEgress` finds
// it in a request's headers and puts the value in, over HTTPS and at the
// secret's own hosts. Anywhere else the placeholder goes out as it is.
//
// Where a value lives. The first unlock makes a key pair. The private half is
// a file on the machine's disk that only root reads, outside the folders a
// copy takes (cloud_copy.ts). The object keeps the values sealed to the public
// half, so it can take a new one while the machine sleeps, and reads the
// private half back while it runs. Sleep and wake keep the file. A start from
// the image does not have it, so a new, forked or restored machine is locked
// until a device unlocks it. The names, variables and hosts are not sealed: a
// start needs them before there is a disk to read.
//
// Format of the values: base64url of `one-use public key || nonce ||
// ciphertext`, AES-256-GCM of the JSON {placeholder: value}.

import { ALWAYS, allows, parseHosts } from "./cloud_hosts";
import { b64url, fromB64url, hex, isObject, utf8 } from "./util";

export const MAX_SECRETS = 100;
const MAX_NAME = 80;
const MAX_HOSTS = 10;
/// 100 secrets of a keychain of 256 KB, and the JSON around them.
export const MAX_KEYCHAIN_BODY = 512 * 1024;

/// A secret as a device gives it.
export interface Given {
  name: string;
  variable: string;
  hosts: string[];
  value: string;
}

/// What the object keeps of one in the clear.
export interface Kept {
  name: string;
  variable: string;
  hosts: string[];
  placeholder: string;
}

export interface KeychainStore {
  /// The public half, base64url.
  pub: string;
  secrets: Kept[];
  /// The values, sealed to `pub`.
  sealed: string;
  /// Unix seconds of the last change.
  at: number;
}

/// What the owner's apps see. `update`: the server on its disk is too old to
/// keep a secret from the agent, and the next start updates it.
export interface KeychainState {
  state: "locked" | "unlocked" | "update";
  secrets: Omit<Kept, "placeholder">[];
  at: number | null;
}

/// The answer to giving a machine its secrets.
export interface Unlocked {
  keychain: KeychainState;
  applied: boolean;
  /// By variable: an agent that waits for a secret gets this in its place.
  placeholders: Record<string, string>;
}

// ---- what a device may give ------------------------------------------------------

const VARIABLE = /^[A-Z][A-Z0-9_]{0,63}$/;
/// Variables that change how a program runs. The owner's device checks this
/// too; here it keeps a bad one from breaking the machine's agents.
const NOT_A_SECRET = /^(?:PATH|HOME|SHELL|USER|LOGNAME|ENV|IFS|(?:LD|DYLD|GIT|SSL|ARAKUN)_.*|BASH_ENV|PYTHON(?:PATH|HOME|STARTUP)|NODE_(?:OPTIONS|EXTRA_CA_CERTS)|.*_PROXY|.*_BASE_URL|CLAUDE_CODE_OAUTH_TOKEN)$/;
/// One line of printable ASCII, which a header can carry.
const VALUE = /^[\x20-\x7e]{1,8192}$/;
/// The GitHub App signs in to these, and drops any other token.
const GITHUB = ["github.com", "api.github.com"];

/// The secrets in a request's body, or what is wrong with it. `own` are the
/// account's hosts, which take the machine's session and nothing of the owner's.
export function parseGiven(body: unknown, own: readonly string[]): Given[] | string {
  const list = isObject(body) ? body["secrets"] : undefined;
  if (!Array.isArray(list)) return 'expected {"secrets": [{name, variable, hosts, value}]}';
  if (list.length > MAX_SECRETS) return `a cloud environment holds at most ${MAX_SECRETS} secrets`;
  const out: Given[] = [];
  for (const s of list) {
    if (!isObject(s)) return "each secret must be an object";
    const { name, variable, value } = s;
    if (typeof variable !== "string" || !VARIABLE.test(variable) || NOT_A_SECRET.test(variable)) return "variable must be an environment variable for a secret, such as STRIPE_API_KEY";
    if (out.some((o) => o.variable === variable)) return `${variable} is there twice`;
    if (typeof name !== "string" || name.trim() === "" || name.length > MAX_NAME || /\p{Cc}/u.test(name)) return `${variable}: name must be 1 to ${MAX_NAME} characters`;
    // Never what it was: the answer may end up in a log.
    if (typeof value !== "string" || !VALUE.test(value)) return `${variable}: value must be one line of at most 8192 printable characters`;
    if (value.startsWith("sk-ant-oat")) return `${variable}: a Claude plan sign-in does not go through here; sign in in the cloud environment`;
    const hosts = parseHosts(s["hosts"]);
    if (hosts === null || "wrong" in hosts || hosts.length === 0 || hosts.length > MAX_HOSTS) return `${variable}: hosts must be 1 to ${MAX_HOSTS} names, such as api.example.com or *.example.com`;
    const taken = [...GITHUB, ...own].find((h) => allows(hosts, h));
    if (taken) return `${variable}: a secret cannot be sent to ${taken}`;
    out.push({ name, variable, hosts, value });
  }
  return out;
}

// ---- placeholders --------------------------------------------------------------------

const MARK = "arakunkey";
const PLACEHOLDER = new RegExp(`${MARK}[0-9a-f]{32}`);
/// How well-known keys start: some programs refuse one that starts otherwise.
/// Only these are kept, as the start of an unknown key is part of the secret.
const PREFIX =
  /^(?:sk-ant-api03-|sk-ant-admin01-|sk-proj-|sk-or-v1-|sk-|(?:sk|rk|pk)_(?:live|test)_|xox[bpas]-|xapp-|glpat-|npm_|hf_|lin_api_|dop_v1_|SG\.|re_|AIza|ph[cx]_|gsk_|xai-|r8_|tvly-|figd_|ntn_|key-|whsec_|vcp_|shpat_)/;

function standIn(value: string): string {
  return `${PREFIX.exec(value)?.[0] ?? ""}${MARK}${hex(crypto.getRandomValues(new Uint8Array(16)))}`;
}

/// What the object keeps of `given`. A variable it had keeps its placeholder,
/// so a session that runs uses the new value without a restart.
export function keep(given: Given[], had: readonly Kept[]): { secrets: Kept[]; values: Record<string, string> } {
  const values: Record<string, string> = {};
  const secrets = given.map(({ name, variable, hosts, value }) => {
    const placeholder = had.find((h) => h.variable === variable)?.placeholder ?? standIn(value);
    values[placeholder] = value;
    return { name, variable, hosts, placeholder };
  });
  return { secrets, values };
}

/// The agents' variables for machine/model-env: the placeholders, and
/// ARAKUN_KEYCHAIN, where an agent reads which it has and where each works.
export function keychainVars(kept: KeychainStore | undefined): Record<string, string> {
  if (!kept || kept.secrets.length === 0) return {};
  const list = kept.secrets.map(({ name, variable, hosts }) => ({ name, variable, hosts }));
  return { ...Object.fromEntries(kept.secrets.map((s) => [s.variable, s.placeholder])), ARAKUN_KEYCHAIN: JSON.stringify(list) };
}

/// The names of the headers that carry a placeholder, or null when the
/// request may not get a value: only HTTPS on its own port does.
export function headersToFill(request: Request): string[] | null {
  const url = new URL(request.url);
  if (url.protocol !== "https:" || url.port !== "") return null;
  const names = [...request.headers].filter(([, value]) => PLACEHOLDER.test(inside(value))).map(([name]) => name);
  return names.length > 0 ? names : null;
}

/// `user:password` of a Basic sign-in, or the header as it is.
function inside(value: string): string {
  const basic = /^Basic +([A-Za-z0-9+/]+={0,2})$/i.exec(value)?.[1];
  if (basic === undefined) return value;
  try {
    return atob(basic);
  } catch {
    return value;
  }
}

/// The request with the values in place of their placeholders. One that is
/// not in `values` stays.
export function fill(request: Request, names: string[], values: Record<string, string>): Request {
  const headers = new Headers(request.headers);
  for (const name of names) {
    const before = headers.get(name)!;
    const plain = inside(before);
    let after = plain;
    // A function, so a `$` in a value stays one.
    for (const [placeholder, value] of Object.entries(values)) after = after.replaceAll(placeholder, () => value);
    if (after !== plain) headers.set(name, plain === before ? after : `Basic ${btoa(after)}`);
  }
  return new Request(request, { headers });
}

/// The secrets that may go to `host`.
export function usableAt(kept: KeychainStore, host: string): Kept[] {
  return kept.secrets.filter((s) => allows(s.hosts, host));
}

/// The hosts a machine limited to a list needs for its secrets.
export function keychainHosts(kept: KeychainStore | undefined): string[] {
  return [...new Set(kept?.secrets.flatMap((s) => s.hosts) ?? [])].filter((h) => !ALWAYS.includes(h));
}

/// The answer to a placeholder in a locked machine, in the shape the model
/// providers' clients show.
export function isLocked(): Response {
  const message = "This cloud environment's keychain is locked. Open Arakun on one of your devices to unlock it.";
  return Response.json({ type: "error", error: { type: "authentication_error", message } }, { status: 401 });
}

// ---- the machine's key pair -------------------------------------------------------------

const KEY_FILE = "/var/lib/arakun/keychain.key";
const KEY_VAR = "ARAKUN_KEYCHAIN_KEY";
/// Both run as root in the container. The key comes in a variable: another
/// user could read an argument.
export const WRITE_KEY = ["sh", "-c", `umask 077 && mkdir -p /var/lib/arakun && printf %s "$${KEY_VAR}" >${KEY_FILE}.new && mv -f ${KEY_FILE}.new ${KEY_FILE}`];
/// Prints nothing when there is none, so that differs from a command that failed.
export const READ_KEY = ["sh", "-c", `[ ! -e ${KEY_FILE} ] || cat ${KEY_FILE}`];
export const REMOVE_KEY = ["rm", "-f", KEY_FILE];

const CURVE = { name: "ECDH", namedCurve: "P-256" };
const POINT = 65;
const IV = 12;

export async function newKeyPair(): Promise<{ pub: string; vars: Record<string, string> }> {
  const pair = (await crypto.subtle.generateKey(CURVE, true, ["deriveBits"])) as CryptoKeyPair;
  const pub = new Uint8Array((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
  const key = new Uint8Array((await crypto.subtle.exportKey("pkcs8", pair.privateKey)) as ArrayBuffer);
  return { pub: b64url(pub), vars: { [KEY_VAR]: b64url(key) } };
}

async function sealingKey(priv: CryptoKey, theirs: Uint8Array, eph: Uint8Array, label: string): Promise<CryptoKey> {
  const publicKey = await crypto.subtle.importKey("raw", theirs, CURVE, false, []);
  const shared = await crypto.subtle.deriveBits({ name: "ECDH", public: publicKey } as unknown as SubtleCryptoDeriveKeyAlgorithm, priv, 256);
  const secret = await crypto.subtle.importKey("raw", shared, "HKDF", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt: eph, info: about(label) }, secret, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}

const about = (label: string) => utf8(`arakun-cloud-keychain/v1|${label}`);

export async function sealValues(pub: string, label: string, values: Record<string, string>): Promise<string> {
  const eph = (await crypto.subtle.generateKey(CURVE, true, ["deriveBits"])) as CryptoKeyPair;
  const point = new Uint8Array((await crypto.subtle.exportKey("raw", eph.publicKey)) as ArrayBuffer);
  const key = await sealingKey(eph.privateKey, fromB64url(pub)!, point, label);
  const iv = crypto.getRandomValues(new Uint8Array(IV));
  const body = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: about(label) }, key, utf8(JSON.stringify(values)));
  return b64url(new Uint8Array([...point, ...iv, ...new Uint8Array(body)]));
}

/// The values, or null when this is not the key they were sealed to.
export async function openValues(priv: string, label: string, sealed: string): Promise<Record<string, string> | null> {
  const bytes = fromB64url(sealed);
  const pkcs8 = fromB64url(priv);
  if (!bytes || !pkcs8) return null;
  try {
    const mine = await crypto.subtle.importKey("pkcs8", pkcs8, CURVE, false, ["deriveBits"]);
    const point = bytes.slice(0, POINT);
    const key = await sealingKey(mine, point, point, label);
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: bytes.slice(POINT, POINT + IV), additionalData: about(label) }, key, bytes.slice(POINT + IV));
    return JSON.parse(new TextDecoder().decode(plain)) as Record<string, string>;
  } catch {
    return null;
  }
}
