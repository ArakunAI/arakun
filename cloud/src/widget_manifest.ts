// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// `widget.toml` as the app reads it, so the Worker refuses at submission what
// the app would refuse at install. A port of `core/src/widget/manifest.rs`
// (the checks, the plain words of the Needs step and the file hash) and of
// `secret_path` in `core/src/secrets.rs`. When those change, change this too;
// the errors read the same so an author sees one wording.

import { parse } from "smol-toml";

export const BLOCKS = 1;
export const MIN_EVERY = 30;
const MAX_EVERY = 24 * 60 * 60;
export const MAX_FILES = 512 * 1024;
export const REQUIRED = ["widget.toml", "main.rhai", "sample.json"] as const;
export const OPTIONAL = ["icon.svg", "README.md", "LICENSE"] as const;
const ACTIONS = ["start_session", "open_url"];
const SIZES = ["small", "wide", "tab", "bar"];
const FORBIDDEN_HEADERS = ["cookie", "host", "content-length", "transfer-encoding", "connection", "proxy-authorization", "upgrade", "te", "trailer"];

export interface Net {
  host: string;
  why: string;
  every: string;
}
export interface FileNeed {
  path: string;
  why: string;
}
export interface SecretNeed {
  name: string;
  label: string;
  host: string;
  header: string;
  format: string;
  get_one?: string;
}
export interface ActionNeed {
  kind: string;
  why: string;
}
export interface Needs {
  git: boolean;
  sessions: boolean;
  notices: boolean;
  net: Net[];
  file: FileNeed[];
  secret: SecretNeed[];
  action: ActionNeed[];
}
export interface Manifest {
  widget: {
    id: string;
    name: string;
    about: string;
    version: string;
    license: string;
    blocks: number;
    sizes: string[];
    every: string;
  };
  needs: Needs;
}

class Refused extends Error {}

function refuse(message: string): never {
  throw new Refused(message);
}

type Table = Record<string, unknown>;

function isTable(v: unknown): v is Table {
  return typeof v === "object" && v !== null && !Array.isArray(v) && Object.getPrototypeOf(v) === Object.prototype;
}

/// serde's `deny_unknown_fields`, and the type of each field.
function fields(t: unknown, where: string, allowed: string[]): Table {
  if (!isTable(t)) refuse(`widget.toml: ${where} must be a table`);
  const extra = Object.keys(t).find((k) => !allowed.includes(k));
  if (extra !== undefined) refuse(`widget.toml: unknown field \`${extra}\` in ${where}`);
  return t;
}

function str(t: Table, key: string, where: string, fallback?: string): string {
  const v = t[key];
  if (v === undefined && fallback !== undefined) return fallback;
  if (typeof v !== "string") refuse(`widget.toml: ${where}.${key} must be text`);
  return v;
}

function bool(t: Table, key: string, where: string): boolean {
  const v = t[key];
  if (v === undefined) return false;
  if (typeof v !== "boolean") refuse(`widget.toml: ${where}.${key} must be true or false`);
  return v;
}

function list<T>(t: Table, key: string, read: (v: unknown, where: string) => T): T[] {
  const v = t[key];
  if (v === undefined) return [];
  if (!Array.isArray(v)) refuse(`widget.toml: needs.${key} must be a list`);
  return v.map((item, i) => read(item, `needs.${key}[${i}]`));
}

/// Reads and checks `widget.toml`, as `Manifest::parse` does.
export function parseManifest(text: string): { ok: true; manifest: Manifest } | { ok: false; error: string } {
  try {
    let doc: unknown;
    try {
      doc = parse(text);
    } catch (e) {
      return { ok: false, error: `widget.toml: ${e instanceof Error ? e.message.split("\n")[0] : "it is not TOML"}` };
    }
    const top = fields(doc, "the file", ["widget", "needs"]);
    const w = fields(top["widget"], "[widget]", ["id", "name", "about", "version", "license", "blocks", "sizes", "every"]);
    const blocks = w["blocks"];
    if (typeof blocks !== "number" || !Number.isInteger(blocks) || blocks < 0 || blocks > 0xffffffff) refuse("widget.toml: widget.blocks must be a whole number");
    const sizes = w["sizes"];
    if (!Array.isArray(sizes) || !sizes.every((s) => typeof s === "string")) refuse("widget.toml: widget.sizes must be a list of text");
    const n = top["needs"] === undefined ? {} : fields(top["needs"], "[needs]", ["git", "sessions", "notices", "net", "file", "secret", "action"]);
    const manifest: Manifest = {
      widget: {
        id: str(w, "id", "widget"),
        name: str(w, "name", "widget"),
        about: str(w, "about", "widget", ""),
        version: str(w, "version", "widget"),
        license: str(w, "license", "widget", ""),
        blocks,
        sizes: sizes as string[],
        every: str(w, "every", "widget"),
      },
      needs: {
        git: bool(n, "git", "needs"),
        sessions: bool(n, "sessions", "needs"),
        notices: bool(n, "notices", "needs"),
        net: list(n, "net", (v, at) => {
          const t = fields(v, at, ["host", "why", "every"]);
          return { host: str(t, "host", at), why: str(t, "why", at), every: str(t, "every", at) };
        }),
        file: list(n, "file", (v, at) => {
          const t = fields(v, at, ["path", "why"]);
          return { path: str(t, "path", at), why: str(t, "why", at) };
        }),
        secret: list(n, "secret", (v, at) => {
          const t = fields(v, at, ["name", "label", "host", "header", "format", "get_one"]);
          const s: SecretNeed = {
            name: str(t, "name", at),
            label: str(t, "label", at),
            host: str(t, "host", at),
            header: str(t, "header", at),
            format: str(t, "format", at),
          };
          if (t["get_one"] !== undefined) s.get_one = str(t, "get_one", at);
          return s;
        }),
        action: list(n, "action", (v, at) => {
          const t = fields(v, at, ["kind", "why"]);
          return { kind: str(t, "kind", at), why: str(t, "why", at) };
        }),
      },
    };
    check(manifest);
    return { ok: true, manifest };
  } catch (e) {
    if (e instanceof Refused) return { ok: false, error: e.message };
    throw e;
  }
}

const chars = (s: string) => Array.from(s).length;

function check(m: Manifest): void {
  const w = m.widget;
  checkId(w.id);
  if (w.name.trim().length === 0 || chars(w.name) > 40) refuse("The name must be 1 to 40 characters");
  if (chars(w.about) > 120) refuse("About must be 120 characters at most");
  checkVersion(w.version);
  if (w.blocks === 0) refuse("blocks must be 1 or more");
  if (w.blocks > BLOCKS) refuse(`It needs blocks version ${w.blocks}; this Arakun draws version ${BLOCKS}. It needs a newer Arakun.`);
  if (w.sizes.length === 0) refuse("sizes must name at least one size");
  w.sizes.forEach((s, i) => {
    if (!SIZES.includes(s)) refuse(`Unknown size \`${s}\`: use ${SIZES.join(", ")}`);
    if (w.sizes.slice(0, i).includes(s)) refuse(`The size \`${s}\` is listed twice`);
  });
  checkEvery(w.every);
  const n = m.needs;
  n.net.forEach((x, i) => {
    checkHost(x.host);
    checkWhy(x.why, x.host);
    checkEvery(x.every);
    if (n.net.slice(0, i).some((o) => o.host === x.host)) refuse(`The host ${x.host} is listed twice`);
  });
  n.file.forEach((f, i) => {
    checkFile(f.path);
    checkWhy(f.why, f.path);
    if (n.file.slice(0, i).some((o) => o.path === f.path)) refuse(`The file ${f.path} is listed twice`);
  });
  n.secret.forEach((s, i) => {
    checkName(s.name, "A secret's name");
    if (s.label.trim().length === 0) refuse(`The secret ${s.name} needs a label`);
    if (!n.net.some((x) => x.host === s.host)) refuse(`The secret ${s.name} is for ${s.host}, which is not in [[needs.net]]`);
    checkHeader(s.header);
    if (s.format.split("{}").length - 1 !== 1) refuse(`The secret ${s.name}'s format needs one {}`);
    if (s.get_one !== undefined && !s.get_one.startsWith("https://")) refuse(`The secret ${s.name}'s get_one must be https`);
    if (n.secret.slice(0, i).some((o) => o.name === s.name)) refuse(`The secret ${s.name} is listed twice`);
  });
  n.action.forEach((a, i) => {
    if (!ACTIONS.includes(a.kind)) refuse(`Unknown action \`${a.kind}\`: use ${ACTIONS.join(", ")}`);
    checkWhy(a.why, a.kind);
    if (n.action.slice(0, i).some((o) => o.kind === a.kind)) refuse(`The action ${a.kind} is listed twice`);
  });
}

/// `"30s"`, `"5m"` or `"1h"` in seconds, or null.
export function seconds(every: string): number | null {
  const m = /^(\d+)([smh])$/.exec(every.trim());
  if (!m) return null;
  const n = Number(m[1]) * { s: 1, m: 60, h: 3600 }[m[2] as "s" | "m" | "h"];
  return Number.isSafeInteger(n) ? n : null;
}

function checkEvery(every: string): void {
  const s = seconds(every);
  if (s === null) refuse(`\`${every}\` is not a period: write 30s, 5m or 1h`);
  if (s < MIN_EVERY) refuse(`every is ${every}; the shortest is ${MIN_EVERY}s`);
  if (s > MAX_EVERY) refuse(`every is ${every}; the longest is 24h`);
}

function checkWhy(why: string, of: string): void {
  const n = chars(why.trim());
  if (n === 0) refuse(`${of} needs a why`);
  if (n > 120) refuse(`The why for ${of} is longer than 120 characters`);
}

function nameOk(name: string): boolean {
  return /^[a-z0-9-]{1,64}$/.test(name) && !name.startsWith("-") && !name.endsWith("-");
}

function checkName(name: string, what: string): void {
  if (!nameOk(name)) refuse(`${what} \`${name}\` must be lower case letters, digits and -`);
}

/// `<author>/<name>`, each safe as a folder name.
export function checkId(id: string): void {
  const at = id.indexOf("/");
  if (at < 0) refuse(`The id \`${id}\` must be author/name`);
  checkName(id.slice(0, at), "The author");
  checkName(id.slice(at + 1), "The name in the id");
}

export function isId(id: string): boolean {
  const at = id.indexOf("/");
  return at > 0 && nameOk(id.slice(0, at)) && nameOk(id.slice(at + 1));
}

/// Semver: three numbers, and an optional `-pre` part.
export function isVersion(v: string): boolean {
  const dash = v.indexOf("-");
  const core = dash < 0 ? v : dash === v.length - 1 ? "" : v.slice(0, dash);
  const parts = core.split(".");
  return (
    parts.length === 3 && parts.every((p) => /^\d+$/.test(p) && (p.length === 1 || !p.startsWith("0"))) && /^[A-Za-z0-9.-]+$/.test(v)
  );
}

function checkVersion(v: string): void {
  if (!isVersion(v)) refuse(`The version \`${v}\` is not semver, like 0.4.1`);
}

function checkHost(host: string): void {
  const no = (why: string) => refuse(`The host \`${host}\` ${why}`);
  if (/^\d+\.\d+\.\d+\.\d+$/.test(host) || host.includes(":") || host.startsWith("[")) no("is an address; name a host");
  if (host.includes("*")) no("has a wildcard; name each host");
  if (host !== host.toLowerCase()) no("must be lower case");
  const labels = host.split(".");
  const labelOk = (l: string) => /^[a-z0-9-]{1,63}$/.test(l) && !l.startsWith("-") && !l.endsWith("-");
  if (host.length > 253 || labels.length < 2 || !labels.every(labelOk)) no("is not a host name");
  const last = labels[labels.length - 1]!;
  if (["localhost", "local", "internal", "lan", "home", "arpa"].includes(last) || /^\d+$/.test(last)) no("is not on the public internet");
}

function checkFile(path: string): void {
  const no = (why: string) => refuse(`The file \`${path}\` ${why}`);
  if (path === "" || path.startsWith("/") || path.includes("\\") || path.includes(":")) no("must be a path inside the project, like vercel.json");
  if (path.split("/").some((p) => p === "" || p === "." || p === "..")) no("must not have empty parts, . or ..");
  if (secretPath(path)) no("is a secret file, which no widget may read");
}

function checkHeader(header: string): void {
  if (!/^[A-Za-z0-9-]+$/.test(header) || FORBIDDEN_HEADERS.includes(header.toLowerCase())) refuse(`A token can't go in the header \`${header}\``);
}

// `secret_path` from core/src/secrets.rs, for a path checkFile let through.

const SECRET_DIRS = [".ssh", ".gnupg", ".aws", ".kube", ".azure"];
const SECRET_SUBDIRS = [[".config", "gcloud"]];
const SECRET_NAMES = [
  ".netrc",
  ".npmrc",
  ".pypirc",
  ".git-credentials",
  ".pgpass",
  ".htpasswd",
  ".modal.toml",
  "kubeconfig",
  "auth.json",
  "credentials",
  "credentials.json",
  "credentials.toml",
];
const SECRET_FILES = [[".docker", "config.json"]];
const SECRET_JSON = ["service-account", "service_account", "serviceaccount", "client_secret"];
const SECRET_ENDINGS = [".tfstate.backup", ".tfvars.json"];
const SSH_KEYS = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];
const SECRET_EXTENSIONS = ["pem", "key", "p12", "pfx", "jks", "keystore", "ppk", "kdbx", "gpg", "asc", "tfstate", "tfvars"];
const DATA_EXTENSIONS = ["", "json", "txt", "toml", "yaml", "yml", "ini", "conf", "cfg"];
const SECRET_WORDS = ["secret", "password", "passwd", "wallet", "keypair", "apikey", "api_key", "api-key"];

function envFile(n: string): boolean {
  return (
    n === ".env" ||
    n === ".envs" ||
    n.startsWith(".envrc") ||
    [".env.", ".env-", ".env_"].some((p) => n.startsWith(p)) ||
    n.endsWith(".env") ||
    n === ".dev.vars" ||
    n.startsWith(".dev.vars.")
  );
}

function secretFile(name: string): boolean {
  const n = name.toLowerCase();
  const dot = n.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [n.slice(0, dot), n.slice(dot + 1)] : [n, ""];
  const data = DATA_EXTENSIONS.includes(ext);
  const ssh = SSH_KEYS.some((k) => n.startsWith(k) && (n.length === k.length || n[k.length] === "_" || n[k.length] === "."));
  return (
    envFile(n) ||
    ssh ||
    SECRET_NAMES.includes(n) ||
    SECRET_ENDINGS.some((e) => n.endsWith(e)) ||
    (ext === "json" && SECRET_JSON.some((p) => n.startsWith(p))) ||
    SECRET_EXTENSIONS.includes(ext) ||
    (data && SECRET_WORDS.some((w) => stem.includes(w))) ||
    (data && stem.split(/[-_.]/).some((w) => w === "token" || w === "tokens"))
  );
}

function secretPath(path: string): boolean {
  const parts = path.split("/").map((p) => p.toLowerCase());
  const name = parts.pop()!;
  const dirs = parts;
  const envDir = (d: string) => d === ".env" || d === ".envs";
  if (dirs.some((d) => SECRET_DIRS.includes(d) || envDir(d))) return true;
  for (let i = 0; i + 1 < dirs.length; i++) if (SECRET_SUBDIRS.some(([a, b]) => dirs[i] === a && dirs[i + 1] === b)) return true;
  const last = dirs[dirs.length - 1];
  return secretFile(name) || SECRET_FILES.some(([d, f]) => last === d && name === f);
}

/// "every 30 s", "every 5 min".
function said(secs: number): string {
  if (secs % 3600 === 0) return `every ${secs / 3600} h`;
  if (secs % 60 === 0) return `every ${secs / 60} min`;
  return `every ${secs} s`;
}

/// The "It can" lines of the Needs step, as `Needs::lines` writes them: what
/// the reviewer reads before approving.
export function needLines(n: Needs): { what: string; why: string }[] {
  const out: { what: string; why: string }[] = [];
  for (const x of n.net) {
    const s = seconds(x.every);
    out.push({ what: `Reach ${x.host} ${s === null ? "" : said(s)}`, why: x.why });
  }
  for (const f of n.file) out.push({ what: `Read ${f.path} in this project`, why: f.why });
  for (const s of n.secret) out.push({ what: `Use your ${s.label}, only with ${s.host}`, why: "Arakun adds it to the request. The widget never sees it." });
  if (n.git) out.push({ what: "See the branch, the commit and the remote", why: "Nothing else from Git" });
  if (n.sessions) out.push({ what: "See the title and state of this project's sessions", why: "Never their messages" });
  if (n.notices) out.push({ what: "Show notices", why: "At most one a minute, with its name" });
  for (const a of n.action) {
    out.push({ what: a.kind === "start_session" ? "Start a session, after asking you" : "Open an address, after asking you", why: a.why });
  }
  return out;
}

/// The SHA-256 the index pins, as `manifest::hash`: over the files sorted by
/// name (byte order, as a BTreeMap of Strings), each as its name, a zero
/// byte, its length (8 bytes, little endian) and its bytes. Lowercase hex.
export async function filesHash(files: Map<string, Uint8Array>): Promise<string> {
  const enc = new TextEncoder();
  const names = [...files.keys()].sort((a, b) => compareBytes(enc.encode(a), enc.encode(b)));
  const parts: Uint8Array[] = [];
  for (const name of names) {
    const bytes = files.get(name)!;
    const len = new Uint8Array(8);
    new DataView(len.buffer).setBigUint64(0, BigInt(bytes.length), true);
    parts.push(enc.encode(name), new Uint8Array([0]), len, bytes);
  }
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", all));
  return Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("");
}

function compareBytes(a: Uint8Array, b: Uint8Array): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i]! - b[i]!;
  return a.length - b.length;
}
