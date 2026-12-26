// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Notices the Worker sends to the iOS and Android apps itself: for Teams
// activity while no computer of the phone's owner is on to send its own, and
// for a cloud environment that lost its keychain secrets, which only a device
// of its owner can give back. A Teams notice says only which channel moved,
// never a body, a name or who wrote it. One about an environment has its name.
//
//   PUT    /push/subscription  {endpoint, keys: {p256dh, auth}, kinds?}  → 204
//   DELETE /push/subscription                                           → 204
//
// `kinds` are the notices the app can read, of KINDS; without it, Teams only.
//
// with the app's session. The endpoint is the app's subscription on this
// Worker's push service (push.ts), the same the app gives its computers. It
// goes with the session: signing out forgets it.

import { session } from "./auth";
import { deliver, endpointOf, pushSetUp, type Delivery, type Service } from "./push";
import { error, fromB64url, hex, isObject, jsonBody, now, b64url, sha256, utf8, type Env } from "./util";
import { sealPush } from "./webpush";
import { report } from "./telemetry";

/// What the Worker sends of its own.
const KINDS = ["teams", "keychain"] as const;
type Kind = (typeof KINDS)[number];

const ROUTE = "/push/subscription";
const MAX_BODY = 8192;
/// The session kinds of the apps; the phone page has its browser's push.
const APP_KINDS = new Set(["ios", "android"]);
/// What Apple or Google keep for a phone that is off. Longer than a
/// computer's hour: the point is to reach a phone whose computer is off too.
const TTL = 6 * 60 * 60;
/// The most phones one notice goes to.
const MAX_PHONES = 1000;

/// The answer for a /push/subscription route, or null when the path is not one.
export async function phonePush(request: Request, env: Env, url: URL): Promise<Response | null> {
  if (url.pathname !== ROUTE) return null;
  if (request.method !== "PUT" && request.method !== "DELETE") return error(405, "method not allowed");
  const s = await session(request, env);
  if (!s) return error(401, "not signed in");
  if (request.method === "DELETE") {
    await env.DB.prepare("DELETE FROM phone_push WHERE session_hash = ?").bind(s.hash).run();
    return new Response(null, { status: 204 });
  }
  if (!APP_KINDS.has(s.kind)) return error(403, "only the iOS and Android apps take push from here");
  const body = await jsonBody(request, MAX_BODY);
  const keys = isObject(body) && isObject(body["keys"]) ? body["keys"] : null;
  const endpoint = isObject(body) && typeof body["endpoint"] === "string" ? endpointOf(body["endpoint"], url.origin) : null;
  if (!endpoint) return error(400, "endpoint must be this server's /push/v1/<service>/<token>");
  const p256dh = typeof keys?.["p256dh"] === "string" ? fromB64url(keys["p256dh"]) : null;
  const auth = typeof keys?.["auth"] === "string" ? fromB64url(keys["auth"]) : null;
  if (!p256dh || !(await isPoint(p256dh))) return error(400, "keys.p256dh must be a P-256 public key, uncompressed, base64url");
  if (auth?.length !== 16) return error(400, "keys.auth must be 16 bytes, base64url");
  const given = isObject(body) ? (body["kinds"] ?? ["teams"]) : null;
  if (!Array.isArray(given) || given.some((k) => typeof k !== "string")) return error(400, "kinds must be a list of names");
  // One this Worker does not know yet is left out.
  const kinds = KINDS.filter((k) => given.includes(k));
  // One row per session and per token: an app that signed in again, or a
  // phone that changed hands, takes the old row over.
  await env.DB.batch([
    env.DB.prepare("DELETE FROM phone_push WHERE session_hash = ?1 OR (service = ?2 AND token = ?3)").bind(s.hash, endpoint.service, endpoint.token),
    env.DB.prepare("INSERT INTO phone_push (session_hash, account_id, service, token, p256dh, auth, kinds, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)").bind(
      s.hash,
      s.accountId,
      endpoint.service,
      endpoint.token,
      b64url(p256dh),
      b64url(auth),
      JSON.stringify(kinds),
      now(),
    ),
  ]);
  return new Response(null, { status: 204 });
}

async function isPoint(raw: Uint8Array): Promise<boolean> {
  if (raw.length !== 65 || raw[0] !== 4) return false;
  try {
    await crypto.subtle.importKey("raw", raw, { name: "ECDH", namedCurve: "P-256" }, false, []);
    return true;
  } catch {
    return false;
  }
}

/// A phone to tell.
export interface Phone {
  account_id: number;
  service: Service;
  token: string;
  p256dh: string;
  auth: string;
}

/// The phones of the team's members, but not of the accounts in `skip`: each
/// a live session of an app, of an account that is not blocked. Empty, with
/// no read, while push to the apps is not set up.
export async function teamPhones(env: Env, teamId: string, skip: number[]): Promise<Phone[]> {
  if (!pushSetUp(env)) return [];
  return phones(
    env,
    "teams",
    "p.account_id IN (SELECT account_id FROM members WHERE team_id = ?4) AND p.account_id NOT IN (SELECT value FROM json_each(?5))",
    teamId,
    JSON.stringify(skip),
  );
}

/// The phones that take notices of this kind and that `where` picks. Its
/// values are ?4 and on.
async function phones(env: Env, kind: Kind, where: string, ...values: (string | number)[]): Promise<Phone[]> {
  const { results } = await env.DB.prepare(
    `SELECT p.account_id, p.service, p.token, p.p256dh, p.auth FROM phone_push p
     JOIN sessions s ON s.token_hash = p.session_hash AND s.expires_at > ?1
     JOIN accounts u ON u.id = p.account_id AND u.blocked_at IS NULL
     WHERE ?2 IN (SELECT value FROM json_each(p.kinds)) AND ${where}
     LIMIT ?3`,
  )
    .bind(now(), kind, MAX_PHONES, ...values)
    .all<Phone>();
  return results;
}

/// Tells these phones that a channel of the team has new messages, up to
/// `seq`, and answers the accounts with a phone that took it.
export async function tellPhones(env: Env, phones: Phone[], teamId: string, channelId: string, seq: number): Promise<Set<number>> {
  // Apple and Google read the collapse key in the clear, so it names the
  // channel by a hash; the team is in it because a channel id is only unique
  // within its team.
  const collapse = `teams:${hex(await sha256(`${teamId}/${channelId}`)).slice(0, 32)}`;
  // Not urgent: Apple and Google may hold it a little to save the battery,
  // which suits a chat a phone's owner is not in.
  return send(env, phones, { kind: "teams", team_id: teamId, channel_id: channelId, seq }, { ttl: TTL, urgent: false, collapse });
}

/// Tells the owner's phones that the cloud environment `label` waits for its
/// secrets. Agents there may stand still, so it is urgent.
export async function tellKeychain(env: Env, accountId: number, label: string, name: string): Promise<void> {
  if (!pushSetUp(env)) return;
  const to = await phones(env, "keychain", "p.account_id = ?4", accountId);
  const collapse = `keychain:${hex(await sha256(label)).slice(0, 32)}`;
  await send(env, to, { kind: "keychain", environment: label, title: `${name} needs your keychain`, body: "Open Arakun to unlock it." }, { ttl: TTL, urgent: true, collapse });
}

/// Seals `notice` to each phone and sends it. Answers the accounts with a
/// phone that took it. A phone Apple or Google say is gone is forgotten.
async function send(env: Env, phones: Phone[], notice: { kind: Kind } & Record<string, unknown>, how: Delivery): Promise<Set<number>> {
  const text = utf8(JSON.stringify(notice));
  const reached = new Set<number>();
  const gone: Phone[] = [];
  await Promise.all(
    phones.map(async (p) => {
      let sealed: Uint8Array;
      try {
        sealed = await sealPush(fromB64url(p.p256dh)!, fromB64url(p.auth)!, text);
      } catch (e) {
        // Checked when it was stored, so this should not happen.
        report("phone push: could not seal", e);
        return;
      }
      const sent = await deliver(env, p.service, p.token, b64url(sealed), how);
      if (sent === "sent") reached.add(p.account_id);
      if (sent === "gone") gone.push(p);
    }),
  );
  if (gone.length > 0) {
    await env.DB.batch(gone.map((p) => env.DB.prepare("DELETE FROM phone_push WHERE service = ? AND token = ?").bind(p.service, p.token)));
  }
  return reached;
}
