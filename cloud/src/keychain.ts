// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// An account's keychain: the secrets a person saved for their agents, sealed
// by their own devices before they get here (docs/adr/0014). The Worker
// stores and orders the saves. It cannot open them, and it checks no
// signature: the devices do that with the keys in the sealed part.
//
//   GET    /keychain                → { account_id, keychain, devices }; keychain is null
//                                     until a device makes one
//   PUT    /keychain                → { revision, generation }; 409 with the current ones
//                                     when the save is not on top of them
//   DELETE /keychain                → 204; the keychain and its devices are gone
//   POST   /keychain/devices        → { id }: a device asks to join
//   DELETE /keychain/devices/<id>   → 204: takes a request to join back
//
// A save is `{ revision, generation, sealed, recovery?, envelopes? }`, with
// the revision it makes: one more than the one it read. `envelopes` maps a
// device's id to the keychain key sealed to it:
// - in the same generation it approves devices that wait;
// - in a new generation it names every device that stays. An approved one it
//   leaves out is removed, in the same transaction, so there is no moment in
//   which a removed device is still listed.

import { session, type Session } from "./auth";
import { primary } from "./d1_replicas";
import { DAY, error, fromB64url, hex, isObject, jsonBody, now, type Env } from "./util";

/// 256 KB of secrets, with room for the nonce, the tag and the format.
export const MAX_SEALED = 257 * 1024;
/// Approved devices and those that wait, together.
export const MAX_DEVICES = 20;
/// How long a request to join waits before a newer one may push it out.
export const WAIT_DAYS = 7;
const MAX_ENVELOPE = 1024;
const MAX_NAME = 80;
/// The sealed part in base64url, and an envelope for every device.
const MAX_BODY = 384 * 1024;
const DEVICE = /^\/keychain\/devices\/([0-9a-f]{32})$/;
const DEVICE_ID = /^[0-9a-f]{32}$/;

/// The answer for a /keychain route, or null when the path is not one.
export async function keychain(request: Request, env: Env, url: URL): Promise<Response | null> {
  const { pathname } = url;
  if (pathname !== "/keychain" && !pathname.startsWith("/keychain/")) return null;
  // `session` refuses a cloud environment's own session.
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  if (s.blocked) return error(403, "blocked");
  const device = DEVICE.exec(pathname)?.[1];
  if (device) return request.method === "DELETE" ? withdraw(env, s, device) : error(405, "method not allowed");
  switch (`${request.method} ${pathname}`) {
    case "GET /keychain":
      return read(env, s);
    case "PUT /keychain":
      return save(request, env, s);
    case "DELETE /keychain":
      return remove(env, s);
    case "POST /keychain/devices":
      return join(request, env, s);
    default:
      return error(404, "not found");
  }
}

interface Row {
  revision: number;
  generation: number;
  sealed: string;
  recovery: string;
  updated_at: number;
}

async function read(env: Env, s: Session): Promise<Response> {
  // The primary: a device refuses a revision older than the last it saw, and
  // a replica could answer with one.
  const db = primary(env.DB);
  const [kept, devices] = await db.batch([
    db.prepare("SELECT revision, generation, sealed, recovery, updated_at FROM keychains WHERE account_id = ?").bind(s.accountId),
    db.prepare("SELECT id, sig_pub, enc_pub, name, envelope, created_at FROM keychain_devices WHERE account_id = ? ORDER BY created_at, id").bind(s.accountId),
  ]);
  return Response.json({
    account_id: s.accountId,
    keychain: (kept!.results[0] as Row | undefined) ?? null,
    devices: devices!.results,
  });
}

interface Save {
  revision: number;
  generation: number;
  sealed: string;
  recovery: string | null;
  envelopes: [id: string, envelope: string][];
}

async function save(request: Request, env: Env, s: Session): Promise<Response> {
  const next = parseSave(await jsonBody(request, MAX_BODY));
  if (next instanceof Response) return next;
  const db = primary(env.DB);
  const [kept, devices] = await db.batch([
    db.prepare("SELECT revision, generation FROM keychains WHERE account_id = ?").bind(s.accountId),
    db.prepare("SELECT id FROM keychain_devices WHERE account_id = ?").bind(s.accountId),
  ]);
  const at = (kept!.results[0] as Position | undefined) ?? { revision: 0, generation: 0 };
  if (next.revision !== at.revision + 1 || (next.generation !== at.generation && next.generation !== at.generation + 1)) return changed(at);
  const renewed = next.generation === at.generation + 1;
  if (renewed && (next.recovery === null || next.envelopes.length === 0)) {
    return error(400, "a new generation needs a recovery part and an envelope for a device that stays");
  }
  if (!renewed && next.recovery !== null) return error(400, "the recovery part changes only with a new generation");
  const known = new Set((devices!.results as { id: string }[]).map((d) => d.id));
  if (!next.envelopes.every(([id]) => known.has(id))) return error(409, "a device in the save no longer asks to join");

  const writeId = hex(crypto.getRandomValues(new Uint8Array(16)));
  const t = now();
  // The conditions are checked again in the transaction: another save may
  // have come between. What follows the first statement runs only if it wrote.
  const wrote = "EXISTS (SELECT 1 FROM keychains WHERE account_id = ?1 AND write_id = ?2)";
  const statements = [
    at.revision === 0
      ? db
          .prepare(
            `INSERT INTO keychains (account_id, revision, generation, sealed, recovery, write_id, updated_at)
             VALUES (?1, 1, 1, ?3, ?4, ?2, ?5) ON CONFLICT DO NOTHING`,
          )
          .bind(s.accountId, writeId, next.sealed, next.recovery, t)
      : db
          .prepare(
            `UPDATE keychains SET revision = ?3, generation = ?4, sealed = ?5, recovery = COALESCE(?6, recovery), write_id = ?2, updated_at = ?7
             WHERE account_id = ?1 AND revision = ?3 - 1 AND generation = ?8`,
          )
          .bind(s.accountId, writeId, next.revision, next.generation, next.sealed, next.recovery, t, at.generation),
  ];
  if (renewed) {
    const stay = JSON.stringify(next.envelopes.map(([id]) => id));
    statements.push(
      db
        .prepare(`DELETE FROM keychain_devices WHERE account_id = ?1 AND envelope IS NOT NULL AND id NOT IN (SELECT value FROM json_each(?3)) AND ${wrote}`)
        .bind(s.accountId, writeId, stay),
    );
  }
  for (const [id, envelope] of next.envelopes) {
    statements.push(
      db
        .prepare(`UPDATE keychain_devices SET envelope = ?4 WHERE account_id = ?1 AND id = ?3 ${renewed ? "" : "AND envelope IS NULL"} AND ${wrote}`)
        .bind(s.accountId, writeId, id, envelope),
    );
  }
  statements.push(db.prepare("SELECT revision, generation, write_id FROM keychains WHERE account_id = ?").bind(s.accountId));
  const results = await db.batch(statements);
  // Read back rather than counted: a batch that D1 took and that was sent
  // again (d1_retry.ts) changes no row the second time.
  const after = results.at(-1)!.results[0] as (Position & { write_id: string }) | undefined;
  if (after?.write_id !== writeId) return changed(after ?? { revision: 0, generation: 0 });
  return Response.json({ revision: next.revision, generation: next.generation });
}

interface Position {
  revision: number;
  generation: number;
}

function changed({ revision, generation }: Position): Response {
  return Response.json({ error: "the keychain changed since it was read", revision, generation }, { status: 409 });
}

function parseSave(body: unknown): Save | Response {
  if (!isObject(body)) return error(400, "expected a JSON object of at most 384 KB");
  const { revision, generation, sealed, recovery = null, envelopes = {} } = body;
  if (!isCount(revision) || !isCount(generation)) return error(400, "revision and generation must be positive integers");
  const size = sealedSize(sealed);
  if (size === null) return error(400, "sealed must be base64url");
  if (size > MAX_SEALED) return error(413, "the keychain is full");
  if (recovery !== null && !isEnvelope(recovery)) return error(400, "recovery must be base64url");
  if (!isObject(envelopes)) return error(400, "envelopes must be an object");
  const each = Object.entries(envelopes);
  if (each.length > MAX_DEVICES || !each.every((e): e is [string, string] => DEVICE_ID.test(e[0]) && isEnvelope(e[1]))) {
    return error(400, "envelopes must map device ids to base64url");
  }
  return { revision, generation, sealed: sealed as string, recovery, envelopes: each as [string, string][] };
}

function isCount(v: unknown): v is number {
  return Number.isSafeInteger(v) && (v as number) >= 1;
}

/// The bytes behind a base64url text, or null when it is none or is empty.
function sealedSize(v: unknown): number | null {
  if (typeof v !== "string") return null;
  return fromB64url(v)?.length || null;
}

function isEnvelope(v: unknown): v is string {
  const size = sealedSize(v);
  return size !== null && size <= MAX_ENVELOPE;
}

async function remove(env: Env, s: Session): Promise<Response> {
  await env.DB.batch([
    env.DB.prepare("DELETE FROM keychains WHERE account_id = ?").bind(s.accountId),
    env.DB.prepare("DELETE FROM keychain_devices WHERE account_id = ?").bind(s.accountId),
  ]);
  return new Response(null, { status: 204 });
}

async function join(request: Request, env: Env, s: Session): Promise<Response> {
  const body = await jsonBody(request, 4096);
  if (!isObject(body)) return error(400, "expected a JSON object");
  const { name } = body;
  const [sig, enc] = [await point(body["sig_pub"]), await point(body["enc_pub"])];
  if (!sig || !enc) return error(400, "sig_pub and enc_pub must be P-256 public keys");
  if (typeof name !== "string" || name.trim() === "" || name.length > MAX_NAME || /\p{Cc}/u.test(name)) {
    return error(400, `name must be 1 to ${MAX_NAME} characters`);
  }
  // The id is a hash of the keys, so other keys cannot be put under it.
  const both = new Uint8Array([...sig, ...enc]);
  const id = hex(new Uint8Array(await crypto.subtle.digest("SHA-256", both))).slice(0, 32);
  const t = now();
  const db = primary(env.DB);
  const results = await db.batch([
    db.prepare("DELETE FROM keychain_devices WHERE account_id = ? AND envelope IS NULL AND created_at < ?").bind(s.accountId, t - WAIT_DAYS * DAY),
    db
      .prepare(
        `INSERT INTO keychain_devices (account_id, id, sig_pub, enc_pub, name, created_at)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6
         WHERE (SELECT COUNT(*) FROM keychain_devices WHERE account_id = ?1 AND id <> ?2) < ?7
         ON CONFLICT (account_id, id) DO UPDATE SET name = excluded.name`,
      )
      .bind(s.accountId, id, body["sig_pub"], body["enc_pub"], name.trim(), t, MAX_DEVICES),
    db.prepare("SELECT 1 FROM keychain_devices WHERE account_id = ? AND id = ?").bind(s.accountId, id),
  ]);
  if (results[2]!.results.length === 0) return error(409, `a keychain has at most ${MAX_DEVICES} devices`);
  return Response.json({ id });
}

/// The bytes of an uncompressed P-256 public key, or null when it is not a
/// point on the curve.
async function point(v: unknown): Promise<Uint8Array | null> {
  const bytes = typeof v === "string" ? fromB64url(v) : null;
  if (bytes?.length !== 65) return null;
  try {
    await crypto.subtle.importKey("raw", bytes, { name: "ECDH", namedCurve: "P-256" }, false, []);
    return bytes;
  } catch {
    return null;
  }
}

/// Only a device that waits: an approved one still holds the key, so taking
/// it out needs a new generation, which only a device can make.
async function withdraw(env: Env, s: Session, id: string): Promise<Response> {
  const db = primary(env.DB);
  const [gone, still] = await db.batch([
    db.prepare("DELETE FROM keychain_devices WHERE account_id = ? AND id = ? AND envelope IS NULL").bind(s.accountId, id),
    db.prepare("SELECT 1 FROM keychain_devices WHERE account_id = ? AND id = ?").bind(s.accountId, id),
  ]);
  if (still!.results.length > 0) return error(409, "an approved device is removed with a new generation");
  return gone!.meta.changes > 0 ? new Response(null, { status: 204 }) : error(404, "no such device");
}
