// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The membership log of PROTOCOL.md, as the Worker checks it: the shape of an
// entry, the text it signs, its hash, and the rules of who may make which
// change. src/arakun_teams/log.rs is the client's side of the same rules.
// Clients do not trust these checks; they keep junk out of a team's log, since
// one entry a client refuses would break the log for everyone after it.

import { DEVICE_ID, isEncKey, sigKey, verify } from "./wire";
import { b64url, fromB64url, isObject, utf8 } from "./util";

/// A team's log holds at most this many entries, until checkpoints come.
export const MAX_LOG = 10_000;
/// Entries per page of `GET /teams/<team_id>/log`: about 400 KB.
export const LOG_PAGE = 1000;

export type Role = "owner" | "admin" | "member";
type Kind = "create" | "add" | "remove" | "leave" | "role";

const KINDS: readonly string[] = ["create", "add", "remove", "leave", "role"];
const ROLES: readonly string[] = ["owner", "admin", "member"];
/// Every field an entry has, in the order the client writes them.
const FIELDS = ["v", "team_id", "seq", "prev", "at", "by", "device", "kind", "subject", "role", "first_device", "first_enc_pub", "sig"];
/// The fields an entry may leave out, as the client reads a missing one as null.
const OPTIONAL = new Set(["role", "first_device", "first_enc_pub"]);
/// base64url of SHA-256.
const HASH = /^[A-Za-z0-9_-]{43}$/;

export interface Entry {
  v: 1;
  team_id: string;
  seq: number;
  prev: string;
  at: number;
  by: number;
  device: string;
  kind: Kind;
  subject: number;
  role: Role | null;
  first_device: string | null;
  first_enc_pub: string | null;
  sig: string;
}

function isCount(v: unknown): v is number {
  return typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
}

function isId(v: unknown): v is number {
  return typeof v === "number" && Number.isSafeInteger(v) && v >= 1;
}

/// An entry for `teamId` in shape, rebuilt with only its fields, or why not.
/// A field the protocol does not list is refused, not dropped: nothing outside
/// the signed text may ride along.
export async function parseEntry(v: unknown, teamId: string): Promise<Entry | string> {
  if (!isObject(v)) return "a log entry is an object";
  const extra = Object.keys(v).find((k) => !FIELDS.includes(k));
  if (extra !== undefined) return `a log entry has no field ${JSON.stringify(extra.slice(0, 40))}`;
  const missing = FIELDS.find((k) => !(k in v) && !OPTIONAL.has(k));
  if (missing !== undefined) return `a log entry needs ${missing}`;
  if (v["v"] !== 1) return 'a log entry has "v": 1';
  if (v["team_id"] !== teamId) return "the log entry is for another team";
  if (!isCount(v["seq"])) return "a log entry's seq is 0 or more";
  const prev = v["prev"];
  if (typeof prev !== "string" || (prev !== "" && !HASH.test(prev))) return "a log entry's prev is a hash, or empty for the first";
  if (!isCount(v["at"])) return "a log entry's at is Unix seconds";
  if (!isId(v["by"]) || !isId(v["subject"])) return "a log entry's by and subject are account IDs";
  if (typeof v["device"] !== "string" || !DEVICE_ID.test(v["device"])) return "a log entry's device is not a device ID";
  if (typeof v["kind"] !== "string" || !KINDS.includes(v["kind"])) return "a log entry's kind is create, add, remove, leave or role";
  const role = v["role"] ?? null;
  if (role !== null && (typeof role !== "string" || !ROLES.includes(role))) return "a log entry's role is owner, admin, member or null";
  const firstDevice = v["first_device"] ?? null;
  const firstEncPub = v["first_enc_pub"] ?? null;
  const sig = v["sig"];
  if (typeof sig !== "string" || fromB64url(sig)?.length !== 64) return "a log entry's sig is 64 bytes";
  const e: Entry = {
    v: 1,
    team_id: teamId,
    seq: v["seq"],
    prev,
    at: v["at"],
    by: v["by"],
    device: v["device"],
    kind: v["kind"] as Kind,
    subject: v["subject"],
    role: role as Role | null,
    first_device: firstDevice as string | null,
    first_enc_pub: firstEncPub as string | null,
    sig,
  };
  // What each kind needs, as the table in PROTOCOL.md says.
  const pins = firstDevice !== null || firstEncPub !== null;
  switch (e.kind) {
    case "create":
      if (e.role !== "owner" || e.subject !== e.by) return "a create is by its subject, as owner";
      break;
    case "add":
      if (e.role !== "member") return "an add makes a member";
      break;
    case "remove":
      if (e.role !== null || pins) return "a remove has no role or first device";
      break;
    case "leave":
      if (e.role !== null || pins || e.subject !== e.by) return "a leave is by its subject, with no role or first device";
      break;
    case "role":
      if (e.role === null || pins) return "a role change has a role and no first device";
      break;
  }
  if (e.kind === "create" || e.kind === "add") {
    if (typeof firstDevice !== "string" || !DEVICE_ID.test(firstDevice)) return "a log entry's first_device is not a device ID";
    if (typeof firstEncPub !== "string" || !(await isEncKey(firstEncPub))) return "a log entry's first_enc_pub is not a P-256 public key";
  }
  return e;
}

/// What the device signs, and what the next entry's prev hashes.
export function entrySigned(e: Entry): string {
  return [
    "arakun-teams/v1/log",
    e.team_id,
    e.seq,
    e.prev,
    e.at,
    e.by,
    e.device,
    e.kind,
    e.subject,
    e.role ?? "",
    e.first_device ?? "",
    e.first_enc_pub ?? "",
  ].join("|");
}

/// base64url of SHA-256 over the signed text. Not over the signature: anyone
/// can make a second valid ECDSA signature, and that must not make a second log.
export async function entryHash(e: Entry): Promise<string> {
  return b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", utf8(entrySigned(e)) as BufferSource)));
}

export interface Head {
  seq: number;
  hash: string;
}

/// A team as the log has it: each member's role, and the newest entry.
export interface LogState {
  members: Map<number, Role>;
  head: Head | null;
}

/// What the checks need of the database: a device of an account, and the
/// account's first device. Every later device chains to that one by
/// endorsement (registration checks each), so a device of the account is one
/// that chains to the first device the log pinned for it.
export interface Devices {
  sigPub(account: number, deviceId: string): Promise<string | null>;
  first(account: number): Promise<{ device_id: string; enc_pub: string } | null>;
}

export function devicesIn(db: D1Database): Devices {
  return {
    sigPub: async (account, deviceId) =>
      (await db.prepare("SELECT sig_pub FROM devices WHERE device_id = ? AND account_id = ? AND revoked_at IS NULL").bind(deviceId, account).first<{ sig_pub: string }>())?.sig_pub ?? null,
    first: (account) =>
      db
        .prepare("SELECT device_id, enc_pub FROM devices WHERE account_id = ? AND endorsed_by IS NULL")
        .bind(account)
        .first<{ device_id: string; enc_pub: string }>(),
  };
}

/// Why `e` does not fit the log: a status and the error, or null when it
/// does. On null the state has taken it.
export type Refusal = [status: 400 | 403 | 409, error: string];

/// Whether `by` may make the change in `e`, as log.rs's `State::allows`.
function allows(members: Map<number, Role>, e: Entry): string | null {
  const byRole = members.get(e.by);
  const role = members.get(e.subject);
  const isAdmin = byRole === "owner" || byRole === "admin";
  const owners = [...members.values()].filter((r) => r === "owner").length;
  if (e.kind === "create") return members.size > 0 || e.seq !== 0 ? "only the first entry creates the team" : null;
  if (members.size === 0) return "the log does not start with create";
  if (byRole === undefined) return "the signer is not a member";
  switch (e.kind) {
    case "add":
      if (!isAdmin) return "only an owner or admin adds a member";
      return role !== undefined ? "already a member" : null;
    case "remove":
      if (role === undefined) return "not a member";
      if (e.subject === e.by) return "a member leaves rather than removes themselves";
      if (!isAdmin) return "only an owner or admin removes a member";
      return role === "owner" && byRole !== "owner" ? "only an owner removes an owner" : null;
    case "leave":
      return byRole === "owner" && owners === 1 ? "the last owner cannot leave" : null;
    case "role":
      if (role === undefined) return "not a member";
      if (byRole !== "owner") return "only an owner changes a role";
      return role === "owner" && e.role !== "owner" && owners === 1 ? "the team would have no owner" : null;
  }
}

/// Checks `e` against the state and applies it, as log.rs's `State::apply`:
/// in order, allowed, signed by a device of its signer, and for a create or an
/// add, naming the subject's first device with its enc_pub.
export async function apply(state: LogState, e: Entry, devices: Devices): Promise<Refusal | null> {
  const next = state.head ? state.head.seq + 1 : 0;
  if (e.seq !== next || e.prev !== (state.head?.hash ?? "")) {
    return [409, `the log is at entry ${next}: fetch it and sign the change again`];
  }
  if (e.seq >= MAX_LOG) return [409, `a team's log holds at most ${MAX_LOG} entries`];
  const why = allows(state.members, e);
  if (why !== null) return [403, why];
  if (e.kind === "create" || e.kind === "add") {
    const first = await devices.first(e.subject);
    if (!first || first.device_id !== e.first_device || first.enc_pub !== e.first_enc_pub) {
      return [400, `first_device and first_enc_pub are not the first device of ${e.subject}`];
    }
  }
  const sigPub = await devices.sigPub(e.by, e.device);
  const key = sigPub === null ? null : await sigKey(sigPub);
  if (!key || !(await verify(key, e.sig, entrySigned(e)))) return [400, `log entry ${e.seq}: the signature does not check out against a device of ${e.by}`];
  switch (e.kind) {
    case "create":
      state.members.set(e.by, "owner");
      break;
    case "add":
      state.members.set(e.subject, "member");
      break;
    case "remove":
    case "leave":
      state.members.delete(e.subject);
      break;
    case "role":
      state.members.set(e.subject, e.role!);
      break;
  }
  state.head = { seq: e.seq, hash: await entryHash(e) };
  return null;
}

/// SQL that holds while team `?1`'s log ends at `head` (-1: has no entries).
/// A membership change checks it as it writes: the entry it appends must
/// follow the head it was checked against, and a change without an entry may
/// only land on a team with no log. `head` is a number the Worker computed.
export function logAt(head: number): string {
  return `COALESCE((SELECT MAX(seq) FROM team_log WHERE team_id = ?1), -1) = ${Math.trunc(head)}`;
}

/// The newest entry of a team's log, and its members and their roles, read
/// together so they match.
export async function logState(db: D1Database, teamId: string): Promise<LogState> {
  const [head, members] = await db.batch([
    db.prepare("SELECT seq, hash FROM team_log WHERE team_id = ? ORDER BY seq DESC LIMIT 1").bind(teamId),
    db.prepare("SELECT account_id, role FROM members WHERE team_id = ?").bind(teamId),
  ]);
  return {
    head: (head!.results[0] as Head | undefined) ?? null,
    members: new Map((members!.results as { account_id: number; role: Role }[]).map((m) => [m.account_id, m.role])),
  };
}

/// Appends `e` to team `?1`'s log, only while it still ends at the entry
/// before and `post` (SQL over ?1) holds: what the change in the same batch,
/// run before this, leaves behind. So the entry lands exactly when the change
/// does.
export async function appendEntry(db: D1Database, e: Entry, post: string, t: number): Promise<D1PreparedStatement> {
  return db
    .prepare(`INSERT INTO team_log (team_id, seq, hash, body, created_at) SELECT ?1, ?2, ?3, ?4, ?5 WHERE ${logAt(e.seq - 1)} AND ${post}`)
    .bind(e.team_id, e.seq, await entryHash(e), JSON.stringify(e), t);
}
