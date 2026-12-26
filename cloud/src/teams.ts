// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Devices, teams, invites, envelopes, members and channels: the endpoints of
// PROTOCOL.md. Every one needs a session and Teams access: the `teams` flag,
// or a team or invite that gives it (TEAMS_ACCESS). Starting a team needs the
// flag itself, so the operator decides who starts teams, and a team decides
// who joins it. Team
// endpoints answer 404 to non-members, so a team's existence does not leak,
// and 403 to members who are not an owner or admin where one is needed. The
// one exception is remind, which only pending users may call.
//
// The server never holds a team key. What it checks is who may store what:
// device endorsements, the signatures on envelopes and messages, and that
// every device gets the keys it should.

import { githubAccount, session, type Session } from "./auth";
import { TRUSTED, epochAllowed, epochRefused } from "./channel";
import { idempotent } from "./d1_retry";
import { EVENTS_TRUSTED, type Head, type TeamChange, type UserChange } from "./events";
import { planFor, plansFor, type Plan } from "./relay/limits";
import { ACCOUNT_OF_GITHUB, DAY, bodyText, GITHUB_ID_OF, NUMERIC_ID, GITHUB_LOGIN, TEAMS_FLAG as FLAG, ULID, error, fromB64url, isObject, jsonBody, now, ulid, type Env } from "./util";
import {
  DEVICE_ID,
  deviceIdOf,
  deviceSigned,
  envelopeSigned,
  isEncKey,
  parseEnvelope,
  parseSealedName,
  sigKey,
  verify,
  type Envelope,
} from "./wire";
import { LOG_PAGE, apply, appendEntry, devicesIn, logAt, logState, parseEntry, type Entry, type LogState } from "./team_log";
import { report } from "./telemetry";

const DEVICE_HEADER = "X-Arakun-Device";
// The caps on devices, teams, members and channels are the plan's
// (relay/limits.ts), so KV can move them without a deploy. An account's
// devices and the teams it may start come from its own plan; a team's members
// and channels from the most generous plan among its owners.
const MAX_NAME = 100;
const INVITE_DAYS = 7;
/// After a decline the team may not invite the same person again for this long.
const DECLINE_COOLDOWN_DAYS = 7;
/// A pending user may remind a team's admins once per this many seconds.
const REMIND_EVERY = 60 * 60;
/// Per request: a rotation, or one new device's keys for 500 epochs. D1 runs
/// them as one batch. A larger grant of history goes in parts: the approval
/// with the newest epochs, then uploads. A rotation cannot: the new key's
/// envelopes for every member device come at once. So no team may have more
/// devices than this, whatever the plans allow; FREE's 25 members of 20
/// devices each are exactly this many.
const MAX_ENVELOPES = 500;
const MAX_BODY = 1024 * 1024;
const HISTORY_LIMIT = 200;

type Role = "owner" | "admin" | "member";

interface Ctx {
  request: Request;
  env: Env;
  url: URL;
  me: Session;
}

interface Team {
  team_id: string;
  name: string;
  epoch: number;
  keyed_epoch: number;
  role: Role;
}

interface Device {
  device_id: string;
  sig_pub: string;
}

type Handler = (c: Ctx, ...params: string[]) => Promise<Response>;

const ROUTES: [string, RegExp, Handler][] = [
  ["GET", /^\/events$/, openUserEvents],
  ["POST", /^\/devices$/, registerDevice],
  ["POST", /^\/devices\/([^/]+)\/revoke$/, revokeDevice],
  ["GET", /^\/devices$/, listPeopleDevices],
  ["GET", /^\/users\/([^/]+)\/devices$/, listDevices],
  ["POST", /^\/teams$/, createTeam],
  ["GET", /^\/teams$/, listTeams],
  ["GET", /^\/teams\/([^/]+)$/, getTeam],
  ["POST", /^\/teams\/([^/]+)\/invites$/, invite],
  ["GET", /^\/teams\/([^/]+)\/invites$/, teamInvites],
  ["DELETE", /^\/teams\/([^/]+)\/invites\/([^/]+)$/, withdraw],
  ["GET", /^\/invites$/, listInvites],
  ["POST", /^\/invites\/([^/]+)\/accept$/, accept],
  ["POST", /^\/invites\/([^/]+)\/decline$/, decline],
  ["GET", /^\/invites\/muted$/, listMuted],
  ["DELETE", /^\/invites\/muted\/([^/]+)$/, unmute],
  ["GET", /^\/pending$/, myRequests],
  ["POST", /^\/teams\/([^/]+)\/remind$/, remind],
  ["GET", /^\/teams\/([^/]+)\/pending$/, listPending],
  ["POST", /^\/teams\/([^/]+)\/pending\/([^/]+)\/approve$/, approve],
  ["POST", /^\/teams\/([^/]+)\/pending\/([^/]+)\/reject$/, reject],
  ["PUT", /^\/teams\/([^/]+)\/envelopes$/, putEnvelopes],
  ["GET", /^\/teams\/([^/]+)\/envelopes$/, getEnvelopes],
  ["GET", /^\/teams\/([^/]+)\/envelopes\/stale$/, staleEnvelopes],
  ["GET", /^\/teams\/([^/]+)\/log$/, getLog],
  ["POST", /^\/teams\/([^/]+)\/log$/, startLog],
  ["PUT", /^\/teams\/([^/]+)\/members\/([^/]+)$/, setRole],
  ["DELETE", /^\/teams\/([^/]+)\/members\/([^/]+)$/, removeMember],
  ["POST", /^\/teams\/([^/]+)\/channels$/, createChannel],
  ["PUT", /^\/teams\/([^/]+)\/channels\/([^/]+)$/, renameChannel],
  ["GET", /^\/teams\/([^/]+)\/events$/, openTeamEvents],
  ["GET", /^\/teams\/([^/]+)\/unread$/, unread],
  ["GET", /^\/teams\/([^/]+)\/channels\/([^/]+)\/ws$/, openSocket],
  ["GET", /^\/teams\/([^/]+)\/channels\/([^/]+)\/messages$/, history],
  ["GET", /^\/teams\/([^/]+)\/channels\/([^/]+)\/senders\/([^/]+)$/, sender],
];

/// Answers a teams request, or null when the path is not one of ours.
export async function teams(request: Request, env: Env, url: URL): Promise<Response | null> {
  for (const [method, pattern, handler] of ROUTES) {
    const match = pattern.exec(url.pathname);
    if (!match || request.method !== method) continue;
    const me = await session(request, env, { flag: FLAG });
    if (!me) return error(401, "not signed in");
    // Before the flag: a blocked account hears why, not that Teams is off.
    if (me.blocked) return error(403, "blocked");
    if (!me.flagged) return error(403, "teams is not enabled for this account");
    if (await overLimit(env, me)) return error(429, "too many requests, slow down");
    return handler({ request, env, url, me }, ...match.slice(1));
  }
  return null;
}

/// Whether this session made too many Teams requests in the last minute. A
/// limiter that fails lets the request through: it guards against a flood, and
/// Teams should not stop when it is down.
async function overLimit(env: Env, me: Session): Promise<boolean> {
  try {
    return !(await env.TEAMS_LIMIT.limit({ key: me.id })).success;
  } catch (e) {
    report("teams limit failed", e);
    return false;
  }
}

const notFound = () => error(404, "not found");
/// The `error` of a refused `POST /teams`: the account may use Teams through
/// a team or an invite, but only the flag lets it start one.
export const NOT_STARTER = "starting a team is not enabled for this account";
const notAdmin = () => error(403, "only an owner or admin can do this");
const notOwner = () => error(403, "only an owner can change roles");
const ROLES: readonly string[] = ["owner", "admin", "member"];

function isAdmin(role: Role): boolean {
  return role === "owner" || role === "admin";
}

/// The team, if the caller is a member of it, as a statement to run alone or
/// in a batch. Every check of who may see a team goes through here.
function teamQuery(c: Ctx, teamId: string): D1PreparedStatement {
  return c.env.DB.prepare(
    `SELECT t.team_id, t.name, t.epoch, t.keyed_epoch, m.role
     FROM members m JOIN teams t ON t.team_id = m.team_id
     WHERE m.team_id = ? AND m.account_id = ?`,
  ).bind(teamId, c.me.accountId);
}

/// The team, if the caller is a member of it.
async function teamOf(c: Ctx, teamId: string): Promise<Team | null> {
  if (!ULID.test(teamId)) return null;
  return teamQuery(c, teamId).first<Team>();
}

/// The caller's device by its id, if it is theirs and not revoked: a
/// statement to run alone or in a batch.
function deviceQuery(c: Ctx, id: string): D1PreparedStatement {
  return c.env.DB.prepare("SELECT device_id, sig_pub FROM devices WHERE device_id = ? AND account_id = ? AND revoked_at IS NULL").bind(id, c.me.accountId);
}

/// The device the request names in X-Arakun-Device, if it is the caller's.
async function callerDevice(c: Ctx): Promise<Device | Response> {
  const id = c.request.headers.get(DEVICE_HEADER);
  if (!id) return error(400, `${DEVICE_HEADER} is required`);
  const row = DEVICE_ID.test(id) ? await deviceQuery(c, id).first<Device>() : null;
  return row ?? error(403, `${DEVICE_HEADER} is not one of your devices`);
}

/// The team, if the caller is a member of it, and the device the request
/// names, if it is the caller's, read in one batch with `more`, whose rows
/// come back as `rest`. The refusals are those of `teamOf`, then
/// `callerDevice`.
async function memberDevice(c: Ctx, teamId: string, more: (device: string) => D1PreparedStatement[]): Promise<{ team: Team; device: Device; rest: unknown[][] } | Response> {
  if (!ULID.test(teamId)) return notFound();
  const id = c.request.headers.get(DEVICE_HEADER);
  // Without a device to read, the team alone decides between 404 and the device's refusal.
  if (!id || !DEVICE_ID.test(id)) {
    if (!(await teamOf(c, teamId))) return notFound();
    return id ? error(403, `${DEVICE_HEADER} is not one of your devices`) : error(400, `${DEVICE_HEADER} is required`);
  }
  const [team, device, ...rest] = await c.env.DB.batch([teamQuery(c, teamId), deviceQuery(c, id), ...more(id)]);
  const found = team!.results[0] as Team | undefined;
  if (!found) return notFound();
  const own = device!.results[0] as Device | undefined;
  if (!own) return error(403, `${DEVICE_HEADER} is not one of your devices`);
  return { team: found, device: own, rest: rest.map((r) => r.results) };
}

/// A name of 1 to 100 characters without control characters, trimmed.
function cleanName(v: unknown): string | null {
  if (typeof v !== "string") return null;
  const name = v.trim();
  const length = [...name].length;
  return length >= 1 && length <= MAX_NAME && !/\p{Cc}/u.test(name) ? name : null;
}

// ---- devices ---------------------------------------------------------------

async function registerDevice(c: Ctx): Promise<Response> {
  const body = await jsonBody(c.request, 4096);
  if (!isObject(body)) return error(400, 'expected {"sig_pub", "enc_pub", "name", "endorsement"}');
  const { sig_pub: sigPub, enc_pub: encPub, endorsement } = body;
  const name = cleanName(body["name"]);
  if (name === null) return error(400, `name is 1 to ${MAX_NAME} characters`);
  if (typeof sigPub !== "string" || !(await sigKey(sigPub))) return error(400, "sig_pub is not a P-256 public key");
  if (typeof encPub !== "string" || !(await isEncKey(encPub))) return error(400, "enc_pub is not a P-256 public key");
  const me = c.me.accountId;
  const deviceId = await deviceIdOf(fromB64url(sigPub)!);
  const db = c.env.DB;

  const known = () => db.prepare("SELECT account_id, enc_pub FROM devices WHERE device_id = ?").bind(deviceId).first<{ account_id: number; enc_pub: string }>();
  const same = (row: { account_id: number; enc_pub: string }) =>
    row.account_id === me && row.enc_pub === encPub ? Response.json({ device_id: deviceId }) : error(409, "this key is registered already");
  const existing = await known();
  if (existing) return same(existing);

  let endorsedBy: string | null = null;
  let endorsementSig: string | null = null;
  if (endorsement !== null && endorsement !== undefined) {
    if (!isObject(endorsement) || typeof endorsement["by"] !== "string" || typeof endorsement["sig"] !== "string") {
      return error(400, 'endorsement is null or {"by", "sig"}');
    }
    const by = await db
      .prepare("SELECT sig_pub FROM devices WHERE device_id = ? AND account_id = ? AND revoked_at IS NULL")
      .bind(endorsement["by"], me)
      .first<{ sig_pub: string }>();
    if (!by) return error(400, "the endorsing device is not one of yours");
    const key = await sigKey(by.sig_pub);
    if (!key || !(await verify(key, endorsement["sig"], deviceSigned(me, sigPub, encPub)))) {
      return error(400, "the endorsement does not check out");
    }
    endorsedBy = endorsement["by"];
    endorsementSig = endorsement["sig"];
  }

  // The conditions sit in the insert, so two registrations at once cannot
  // both be a first device, or both be one past the plan's, or fill a team
  // past what one rotation can carry.
  // It is safe to try again after a transient error: a try that committed
  // makes the next change nothing, and `known()` below then finds the row.
  const maxDevices = (await planFor(c.env.CONFIG, c.me.plan)).teamDevices;
  const first = endorsedBy === null;
  // A revoked device no longer counts toward the cap; a first device still
  // needs no endorsement only when the account has never had one.
  const condition = first ? "NOT EXISTS (SELECT 1 FROM devices WHERE account_id = ?2)" : "(SELECT COUNT(*) FROM devices WHERE account_id = ?2 AND revoked_at IS NULL) < ?9";
  const result = await idempotent(
    db.prepare(
      `INSERT INTO devices (device_id, account_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig)
       SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8 WHERE ${condition} AND NOT EXISTS (${fullTeamsOf("?2")}) ON CONFLICT DO NOTHING`,
    ).bind(deviceId, me, sigPub, encPub, name, now(), endorsedBy, endorsementSig, ...(first ? [] : [maxDevices])),
  ).run();
  if (result.meta.changes === 1) {
    await deviceAdded(c.env, me);
    return Response.json({ device_id: deviceId }, { status: 201 });
  }
  const raced = await known();
  if (raced) {
    // Perhaps our own insert, whose answer was lost: nobody was told of it.
    if (raced.account_id === me) await deviceAdded(c.env, me);
    return same(raced);
  }
  if (first && (await db.prepare("SELECT 1 FROM devices WHERE account_id = ?").bind(me).first())) {
    return error(400, "a new device needs an endorsement from one of your devices");
  }
  if (await db.prepare(fullTeamsOf("?1")).bind(me).first()) return error(409, TEAM_DEVICES_FULL);
  return error(409, `at most ${maxDevices} devices per account`);
}

/// The teams of an account (`who`) that have MAX_ENVELOPES devices already.
function fullTeamsOf(who: string): string {
  return `SELECT 1 FROM members m JOIN members o ON o.team_id = m.team_id JOIN devices d ON d.account_id = o.account_id AND d.revoked_at IS NULL
    WHERE m.account_id = ${who} GROUP BY m.team_id HAVING COUNT(*) >= ${MAX_ENVELOPES}`;
}
/// The number of devices of a team's members.
function devicesOfTeam(team: string): string {
  return `(SELECT COUNT(*) FROM members m JOIN devices d ON d.account_id = m.account_id AND d.revoked_at IS NULL WHERE m.team_id = ${team})`;
}
const TEAM_DEVICES_FULL = `a team has ${MAX_ENVELOPES} devices, as many as one key can be sealed for in one request`;

/// A team's caps: the most generous of its owners' plans, field by field, so
/// a team keeps what any one owner pays for. A team with no owner left gets
/// the free plan's.
async function teamPlan(env: Env, teamId: string): Promise<Plan> {
  const { results } = await env.DB.prepare("SELECT DISTINCT a.plan FROM members m JOIN accounts a ON a.id = m.account_id WHERE m.team_id = ? AND m.role = 'owner'")
    .bind(teamId)
    .all<{ plan: string }>();
  const plans = await plansFor(env.CONFIG, results.length > 0 ? results.map((r) => r.plan) : ["free"]);
  return { ...plans[0]!, teamMembers: Math.max(...plans.map((p) => p.teamMembers)), teamChannels: Math.max(...plans.map((p) => p.teamChannels)) };
}

/// POST /devices/<id>/revoke: another active device of the caller's removes
/// this one. It gets no key from now on: its envelopes go, every team of the
/// user gets a new epoch the next key can't reach it through, and its open
/// sockets close. A device that is already revoked answers with the same time.
async function revokeDevice(c: Ctx, id: string): Promise<Response> {
  const by = await callerDevice(c);
  if (by instanceof Response) return by;
  if (!DEVICE_ID.test(id)) return notFound();
  if (id === by.device_id) return error(400, "a device cannot revoke itself: revoke it from another device");
  const db = c.env.DB;
  const target = await db
    .prepare("SELECT revoked_at FROM devices WHERE device_id = ? AND account_id = ?")
    .bind(id, c.me.accountId)
    .first<{ revoked_at: number | null }>();
  if (!target) return notFound();
  if (target.revoked_at !== null) return Response.json({ device_id: id, revoked_at: target.revoked_at });

  const at = now();
  const accountId = c.me.accountId;
  const teamRows = await db.prepare("SELECT team_id FROM members WHERE account_id = ?").bind(accountId).all<{ team_id: string }>();
  // The guards compare revoked_at to this request's time, so only the request
  // that revoked the device bumps epochs and deletes envelopes.
  const won = `EXISTS (SELECT 1 FROM devices WHERE device_id = ?1 AND revoked_at = ?2)`;
  await db.batch([
    db.prepare("UPDATE devices SET revoked_at = ?2 WHERE device_id = ?1 AND account_id = ?3 AND revoked_at IS NULL").bind(id, at, accountId),
    db.prepare(`DELETE FROM envelopes WHERE device_id = ?1 AND ${won}`).bind(id, at),
    db
      .prepare(`UPDATE teams SET epoch = epoch + 1 WHERE team_id IN (SELECT team_id FROM members WHERE account_id = ?3) AND ${won}`)
      .bind(id, at, accountId),
  ]);

  // Sockets close now. Channels and events refuse a kick by account, so the
  // user's other devices reconnect too, and they see the revocation.
  const teamIds = teamRows.results.map((r) => r.team_id);
  const channelRows = teamIds.length
    ? await db
        .prepare(`SELECT team_id, channel_id FROM channels WHERE team_id IN (SELECT team_id FROM members WHERE account_id = ?)`)
        .bind(accountId)
        .all<{ team_id: string; channel_id: string }>()
    : { results: [] };
  const kicks = await Promise.allSettled([
    ...channelRows.results.map((ch) => channelStub(c.env, ch.team_id, ch.channel_id).kick(accountId)),
    ...teamIds.map((teamId) => eventsStub(c.env, `team:${teamId}`).kick(accountId)),
    eventsStub(c.env, `user:${accountId}`).kick(accountId),
  ]);
  for (const k of kicks) if (k.status === "rejected") report("kick failed", k.reason);
  for (const teamId of teamIds) await teamChanged(c.env, teamId, "devices", "envelopes");
  await userChanged(c.env, [accountId], "devices", "teams");
  return Response.json({ device_id: id, revoked_at: at });
}

async function listDevices(c: Ctx, id: string): Promise<Response> {
  if (!NUMERIC_ID.test(id)) return notFound();
  const accountId = Number(id);
  if (accountId !== c.me.accountId) {
    const shared = await c.env.DB.prepare(
      "SELECT 1 FROM members a JOIN members b ON b.team_id = a.team_id AND b.account_id = ? WHERE a.account_id = ? LIMIT 1",
    )
      .bind(accountId, c.me.accountId)
      .first();
    if (!shared) return notFound();
  }
  const { results } = await c.env.DB.prepare(
    "SELECT device_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig, revoked_at FROM devices WHERE account_id = ? ORDER BY created_at, device_id",
  )
    .bind(accountId)
    .all();
  return Response.json(results);
}

/// The devices of the caller and everyone they share a team with, or of those
/// in `?users=`, in one answer: a client refreshing its teams would otherwise
/// ask for each member, once per team. A user out of reach is left out, as
/// `GET /users/<id>/devices` answers 404 for them.
async function listPeopleDevices(c: Ctx): Promise<Response> {
  const raw = c.url.searchParams.get("users");
  let wanted: string | null = null;
  if (raw !== null) {
    const ids = raw === "" ? [] : raw.split(",");
    // Everyone the caller could share a team with, on their own plan.
    const plan = await planFor(c.env.CONFIG, c.me.plan);
    const maxUsers = plan.teams * plan.teamMembers;
    if (ids.length > maxUsers || !ids.every((id) => NUMERIC_ID.test(id)))
      return error(400, `users is a comma-separated list of at most ${maxUsers} account IDs`);
    wanted = JSON.stringify(ids.map(Number));
  }
  const { results } = await c.env.DB.prepare(
    `WITH people(account_id) AS (
       SELECT ?1 UNION SELECT b.account_id FROM members a JOIN members b ON b.team_id = a.team_id WHERE a.account_id = ?1)
     SELECT p.account_id, d.device_id, d.sig_pub, d.enc_pub, d.name, d.created_at, d.endorsed_by, d.endorsement_sig, d.revoked_at
     FROM people p LEFT JOIN devices d ON d.account_id = p.account_id
     WHERE ?2 IS NULL OR p.account_id IN (SELECT value FROM json_each(?2))
     ORDER BY p.account_id, d.created_at, d.device_id`,
  )
    .bind(c.me.accountId, wanted)
    .all<{ account_id: number; device_id: string | null } & Record<string, unknown>>();
  // Each user once, one with no device too, so a client can tell "no
  // devices" from "left out".
  // `github_id` is the account ID, under the name clients read.
  const people: { github_id: number; devices: unknown[] }[] = [];
  for (const { account_id, device_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig, revoked_at } of results) {
    if (people.at(-1)?.github_id !== account_id) people.push({ github_id: account_id, devices: [] });
    if (device_id !== null) people.at(-1)!.devices.push({ device_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig, revoked_at });
  }
  return Response.json(people);
}

// ---- teams -----------------------------------------------------------------

async function createTeam(c: Ctx): Promise<Response> {
  const body = await jsonBody(c.request, 8192);
  const name = isObject(body) ? cleanName(body["name"]) : null;
  if (name === null) return error(400, `expected {"name": "..."} of 1 to ${MAX_NAME} characters`);
  const db = c.env.DB;
  const flagged = await db.prepare("SELECT 1 FROM user_flags WHERE account_id = ? AND flag = ?").bind(c.me.accountId, FLAG).first();
  if (!flagged) return error(403, NOT_STARTER);
  // With the log's `create`, the client picks the team's ID, since the entry
  // signs it. Without one the team starts as a v1 team, with no log.
  const raw = isObject(body) ? body["entry"] : undefined;
  let entry: Entry | null = null;
  if (raw !== undefined && raw !== null) {
    const teamId = isObject(raw) ? raw["team_id"] : null;
    if (typeof teamId !== "string" || !ULID.test(teamId)) return error(400, "the log entry's team_id is a ULID");
    const parsed = await parseEntry(raw, teamId);
    if (typeof parsed === "string") return error(400, parsed);
    if (parsed.kind !== "create") return error(400, "a new team's log entry is a create");
    if (parsed.by !== c.me.accountId) return error(400, "the log entry is signed by someone else");
    const refused = await apply({ members: new Map(), head: null }, parsed, devicesIn(db));
    if (refused) return error(...refused);
    entry = parsed;
  }
  // Teams the caller may be in when they start one, so one account cannot
  // fill the database with teams.
  const maxTeams = (await planFor(c.env.CONFIG, c.me.plan)).teams;
  const teamId = entry?.team_id ?? ulid();
  const t = now();
  // The count is checked in the insert, so requests at once cannot all pass.
  const [made] = await db.batch([
    db
      .prepare(
        `INSERT INTO teams (team_id, name, epoch, keyed_epoch, created_by, created_at)
         SELECT ?1, ?2, 1, 0, ?3, ?4 WHERE (SELECT COUNT(*) FROM members WHERE account_id = ?3) < ?5
           AND NOT EXISTS (SELECT 1 FROM teams WHERE team_id = ?1)`,
      )
      .bind(teamId, name, c.me.accountId, t, maxTeams),
    db
      .prepare("INSERT INTO members (team_id, account_id, role, joined_at) SELECT ?1, ?2, 'owner', ?3 WHERE EXISTS (SELECT 1 FROM teams WHERE team_id = ?1 AND created_at = ?3 AND created_by = ?2) ON CONFLICT DO NOTHING")
      .bind(teamId, c.me.accountId, t),
    ...(entry ? [await appendEntry(db, entry, isMember(entry.by), t)] : []),
  ]);
  if (made!.meta.changes !== 1) {
    if (entry && (await db.prepare("SELECT 1 FROM teams WHERE team_id = ?").bind(teamId).first())) return error(409, "a team with this ID exists");
    return error(409, `at most ${maxTeams} teams per account`);
  }
  await userChanged(c.env, [c.me.accountId], "teams");
  return Response.json({ team_id: teamId, epoch: 1 }, { status: 201 });
}

async function listTeams(c: Ctx): Promise<Response> {
  const { results } = await c.env.DB.prepare(
    `SELECT t.team_id, t.name, m.role, t.epoch, t.keyed_epoch
     FROM members m JOIN teams t ON t.team_id = m.team_id
     WHERE m.account_id = ? ORDER BY t.created_at, t.team_id`,
  )
    .bind(c.me.accountId)
    .all<Team>();
  return Response.json(results.map((t) => ({ team_id: t.team_id, name: t.name, role: t.role, epoch: t.epoch, rotation_pending: t.keyed_epoch < t.epoch })));
}

async function getTeam(c: Ctx, teamId: string): Promise<Response> {
  if (!ULID.test(teamId)) return notFound();
  const db = c.env.DB;
  // One snapshot: a removal that lands between reads would otherwise list
  // members that no longer match the epoch and rotation status reported.
  const [team, members, channels, head] = await db.batch([
    teamQuery(c, teamId),
    db
      .prepare(
        `SELECT m.account_id AS github_id, u.login, m.role, m.joined_at,
         (SELECT MIN(e.epoch) FROM devices d JOIN envelopes e ON e.device_id = d.device_id AND e.team_id = m.team_id
          WHERE d.account_id = m.account_id) AS first_key_epoch FROM members m JOIN accounts u ON u.id = m.account_id
         WHERE m.team_id = ? ORDER BY m.joined_at, m.rowid`,
      )
      .bind(teamId),
    db.prepare("SELECT channel_id, name_ct, created_at FROM channels WHERE team_id = ? ORDER BY channel_id").bind(teamId),
    db.prepare("SELECT seq, hash FROM team_log WHERE team_id = ? ORDER BY seq DESC LIMIT 1").bind(teamId),
  ]);
  const row = team!.results[0] as Team | undefined;
  if (!row) return notFound();
  return Response.json({
    team_id: row.team_id,
    name: row.name,
    epoch: row.epoch,
    roster_epoch: row.epoch,
    keyed_epoch: row.keyed_epoch,
    rotation_pending: row.keyed_epoch < row.epoch,
    log_head: head!.results[0] ?? null,
    members: members!.results,
    channels: (channels!.results as { channel_id: string; name_ct: string; created_at: number }[]).map((ch) => ({
      channel_id: ch.channel_id,
      name_ct: JSON.parse(ch.name_ct),
      created_at: ch.created_at,
    })),
  });
}

// ---- invites and approval ----------------------------------------------------

/// Whether the invitee of an invite can see it yet, for the admin who sent it.
/// The invite itself gives Teams access (TEAMS_ACCESS), so anyone who has
/// signed in sees it, unless blocked.
///   no_account:  never signed in to Arakun. It shows in their Team tab once
///                they do, if it has not expired by then.
///   not_enabled: blocked. It reads as not_enabled so the team does not learn
///                of the block.
///   ready:       it shows in their Team tab.
/// `id` is the SQL for the invitee's GitHub ID: a column or a parameter.
function inviteeState(id: string): string {
  const account = ACCOUNT_OF_GITHUB(id);
  return `CASE
    WHEN NOT EXISTS (SELECT 1 FROM accounts v WHERE v.id = ${account} AND v.last_seen_at > 0) THEN 'no_account'
    WHEN EXISTS (SELECT 1 FROM accounts v WHERE v.id = ${account} AND v.blocked_at IS NOT NULL) THEN 'not_enabled'
    ELSE 'ready' END`;
}

async function invite(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  const body = await jsonBody(c.request, 4096);
  const given = isObject(body) ? body["github_login"] : null;
  if (typeof given !== "string" || !GITHUB_LOGIN.test(given)) return error(400, 'expected {"github_login": "..."}');
  let limited: boolean;
  try {
    limited = !(await c.env.INVITE_LIMIT.limit({ key: String(c.me.accountId) })).success;
  } catch (e) {
    report("invite limit failed", e);
    return error(503, "the server could not check the invite: try again");
  }
  if (limited) return error(429, "too many invites, try again in a minute");
  // The invite names the GitHub user who has the login now, by their GitHub
  // ID, and goes to the account linked to them. The login we hold for an
  // account is only as new as its last sign-in, so one that gave up this login
  // could otherwise see and accept the invite.
  const account = await githubAccount(given, c.env);
  if (account === "missing") return error(404, `no GitHub user has the login ${given}`);
  if (account === "unreachable") return error(502, "could not reach GitHub");
  const login = account.login.toLowerCase();
  const db = c.env.DB;
  const refusal = await db
    .prepare("SELECT declined_at, muted FROM invite_refusals WHERE team_id = ? AND github_id = ?")
    .bind(teamId, account.id)
    .first<{ declined_at: number; muted: number }>();
  if (refusal?.muted) return error(409, `${account.login} does not take invites from this team`);
  const retryAt = (refusal?.declined_at ?? 0) + DECLINE_COOLDOWN_DAYS * DAY;
  if (retryAt > now()) {
    const days = Math.max(1, Math.ceil((retryAt - now()) / DAY));
    return Response.json(
      { error: `${account.login} declined an invite to this team: try again in ${days} ${days === 1 ? "day" : "days"}`, retry_at: retryAt },
      { status: 429, headers: { "Retry-After": String(retryAt - now()) } },
    );
  }
  const already = await db
    .prepare(
      `SELECT 1 WHERE EXISTS (SELECT 1 FROM members WHERE team_id = ?1 AND account_id = ${ACCOUNT_OF_GITHUB("?2")})
         OR EXISTS (SELECT 1 FROM pending WHERE team_id = ?1 AND account_id = ${ACCOUNT_OF_GITHUB("?2")})`,
    )
    .bind(teamId, account.id)
    .first();
  if (already) return error(409, "already a member of this team, or waiting for approval");
  const inviteId = ulid();
  const t = now();
  const expiresAt = t + INVITE_DAYS * DAY;
  const results = await db.batch([
    db.prepare("DELETE FROM invites WHERE expires_at <= ?").bind(t),
    // One open invite per person: one under a login they had before goes.
    db.prepare("DELETE FROM invites WHERE team_id = ? AND github_id = ? AND login <> ?").bind(teamId, account.id, login),
    // Inviting again replaces the open invite, with a new ID and expiry.
    db
      .prepare(
        `INSERT INTO invites (invite_id, team_id, login, github_id, invited_by, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (team_id, login) DO UPDATE SET invite_id = excluded.invite_id, github_id = excluded.github_id,
           invited_by = excluded.invited_by, created_at = excluded.created_at, expires_at = excluded.expires_at`,
      )
      .bind(inviteId, teamId, login, account.id, c.me.accountId, t, expiresAt),
    db.prepare(`SELECT ${inviteeState("?1")} AS invitee_state, ${ACCOUNT_OF_GITHUB("?1")} AS account_id`).bind(account.id),
  ]);
  const { invitee_state: state, account_id: invitee } = results[3]!.results[0] as { invitee_state: string; account_id: number | null };
  await teamChanged(c.env, teamId, "invites");
  if (invitee !== null) await userChanged(c.env, [invitee], "invites");
  return Response.json(
    // Here `github_id` is the GitHub user's: they may have no account yet.
    { invite_id: inviteId, expires_at: expiresAt, github_id: account.id, login: account.login, invitee_state: state },
    { status: 201 },
  );
}

async function teamInvites(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  const { results } = await c.env.DB.prepare(
    `SELECT i.invite_id, i.login, u.login AS invited_by_login, i.created_at, i.expires_at,
       ${inviteeState("i.github_id")} AS invitee_state
     FROM invites i LEFT JOIN accounts u ON u.id = i.invited_by
     WHERE i.team_id = ? AND i.expires_at > ? ORDER BY i.created_at DESC, i.invite_id DESC`,
  )
    .bind(teamId, now())
    .all();
  return Response.json(results);
}

async function withdraw(c: Ctx, teamId: string, inviteId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  // Scoped to the team, so an admin of one team cannot withdraw another's.
  const gone = ULID.test(inviteId)
    ? await c.env.DB.prepare(`DELETE FROM invites WHERE invite_id = ? AND team_id = ? AND expires_at > ? RETURNING ${ACCOUNT_OF_GITHUB("github_id")} AS account_id`)
        .bind(inviteId, teamId, now())
        .first<{ account_id: number | null }>()
    : null;
  if (!gone) return error(404, "no such invite");
  await teamChanged(c.env, teamId, "invites");
  if (gone.account_id !== null) await userChanged(c.env, [gone.account_id], "invites");
  return new Response(null, { status: 204 });
}

async function listInvites(c: Ctx): Promise<Response> {
  // member_count leaves out pending ones: they live in their own table.
  const { results } = await c.env.DB.prepare(
    `SELECT i.invite_id, i.team_id, t.name AS team_name, u.login AS invited_by_login, i.created_at, i.expires_at,
       (SELECT COUNT(*) FROM members m WHERE m.team_id = i.team_id) AS member_count
     FROM invites i JOIN teams t ON t.team_id = i.team_id LEFT JOIN accounts u ON u.id = i.invited_by
     WHERE i.github_id = ${GITHUB_ID_OF("?1")} AND i.expires_at > ?2
       AND NOT EXISTS (SELECT 1 FROM invite_refusals r WHERE r.team_id = i.team_id AND r.github_id = i.github_id AND r.muted = 1)
     ORDER BY i.created_at, i.invite_id`,
  )
    .bind(c.me.accountId, now())
    .all();
  return Response.json(results);
}

/// Turns an invite down. The team may not invite this person again for a
/// week, and never with `{"mute": true}` until they undo it.
async function decline(c: Ctx, inviteId: string): Promise<Response> {
  // An empty body, as older clients send, is a plain decline.
  const text = await bodyText(c.request, 4096);
  let body: unknown = null;
  try {
    body = text === null ? null : JSON.parse(text.trim() || "{}");
  } catch {
    // Not JSON: refused below.
  }
  const mute = isObject(body) ? (body["mute"] ?? false) : null;
  if (typeof mute !== "boolean") return error(400, 'expected {"mute": true or false}');
  // Someone else's invite is answered like one that does not exist, as in accept.
  if (!ULID.test(inviteId)) return error(404, "no such invite");
  const db = c.env.DB;
  const t = now();
  const valid = `FROM invites WHERE invite_id = ?1 AND github_id = ${GITHUB_ID_OF("?2")} AND expires_at > ?3`;
  // The refusal is written from the invite before it goes, in one batch, so it
  // names the invite's team and GitHub ID. A mute stays when a plain decline
  // comes later.
  const [, deleted] = await db.batch([
    db
      .prepare(
        `INSERT INTO invite_refusals (team_id, github_id, declined_at, muted)
         SELECT team_id, github_id, ?3, ?4 ${valid}
         ON CONFLICT (team_id, github_id) DO UPDATE SET declined_at = excluded.declined_at, muted = MAX(muted, excluded.muted)`,
      )
      .bind(inviteId, c.me.accountId, t, mute ? 1 : 0),
    db.prepare(`DELETE ${valid} RETURNING team_id`).bind(inviteId, c.me.accountId, t),
  ]);
  const declined = deleted!.results[0] as { team_id: string } | undefined;
  if (!declined) return error(404, "no such invite");
  await teamChanged(c.env, declined.team_id, "invites");
  await userChanged(c.env, [c.me.accountId], "invites");
  return new Response(null, { status: 204 });
}

/// The teams whose invites this user does not want to see, newest first.
async function listMuted(c: Ctx): Promise<Response> {
  const { results } = await c.env.DB.prepare(
    `SELECT r.team_id, t.name AS team_name, r.declined_at AS muted_at
     FROM invite_refusals r JOIN teams t ON t.team_id = r.team_id
     WHERE r.github_id = ${GITHUB_ID_OF("?1")} AND r.muted = 1 ORDER BY r.declined_at DESC, r.team_id`,
  )
    .bind(c.me.accountId)
    .all();
  return Response.json(results);
}

/// Lets a team invite this user again, at once: the cooldown of the decline
/// that muted it goes too.
async function unmute(c: Ctx, teamId: string): Promise<Response> {
  const result = ULID.test(teamId)
    ? await c.env.DB.prepare(`DELETE FROM invite_refusals WHERE team_id = ?1 AND github_id = ${GITHUB_ID_OF("?2")} AND muted = 1`)
        .bind(teamId, c.me.accountId)
        .run()
    : null;
  if (!result?.meta.changes) return error(404, "no such team");
  await userChanged(c.env, [c.me.accountId], "invites");
  return new Response(null, { status: 204 });
}

async function accept(c: Ctx, inviteId: string): Promise<Response> {
  const device = await callerDevice(c);
  if (device instanceof Response) return device;
  if (!ULID.test(inviteId)) return notFound();
  const db = c.env.DB;
  const inv = await db
    .prepare(`SELECT team_id, github_id = ${GITHUB_ID_OF("?2")} AS mine, invited_by, expires_at FROM invites WHERE invite_id = ?1`)
    .bind(inviteId, c.me.accountId)
    .first<{ team_id: string; mine: number | null; invited_by: number; expires_at: number }>();
  // Someone else's invite is answered like one that does not exist.
  if (!inv || inv.mine !== 1 || inv.expires_at <= now()) return error(404, "no such invite");
  const member = await db.prepare("SELECT 1 FROM members WHERE team_id = ? AND account_id = ?").bind(inv.team_id, c.me.accountId).first();
  if (member) return error(409, "already a member of this team");
  // The invite and the membership are checked again in the batch: a replaced
  // or expired invite makes no pending row, and an approval that landed since
  // the read above must not leave the user in members and pending at once.
  // The insert's outcome, not the invite's deletion, says it was accepted.
  // The session is checked too: deleting the account ends its sessions
  // first, so no request lands that a team could approve meanwhile.
  const t = now();
  const valid = `FROM invites WHERE invite_id = ?1 AND github_id = ${GITHUB_ID_OF("?2")} AND expires_at > ?3
    AND EXISTS (SELECT 1 FROM sessions WHERE token_hash = ?4)`;
  const results = await db.batch([
    db
      .prepare(
        `INSERT INTO pending (team_id, account_id, invited_by, requested_at, request_id, invited_login)
         SELECT team_id, ?2, invited_by, ?3, invite_id, login ${valid}
           AND NOT EXISTS (SELECT 1 FROM members m WHERE m.team_id = invites.team_id AND m.account_id = ?2)
         ON CONFLICT DO NOTHING`,
      )
      .bind(inviteId, c.me.accountId, t, c.me.hash),
    db.prepare(`DELETE ${valid}`).bind(inviteId, c.me.accountId, t, c.me.hash),
  ]);
  if (results[1]!.meta.changes !== 1) return error(404, "no such invite");
  if (results[0]!.meta.changes !== 1) return error(409, "already a member of this team");
  await teamChanged(c.env, inv.team_id, "invites", "pending");
  await userChanged(c.env, [c.me.accountId], "invites", "pending");
  return Response.json({ team_id: inv.team_id, status: "pending" });
}

async function listPending(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  const db = c.env.DB;
  const [people, devices] = await db.batch([
    db
      .prepare(
        `SELECT p.account_id, u.login, p.invited_login, p.request_id, p.requested_at, p.reminded_at FROM pending p JOIN accounts u ON u.id = p.account_id
         WHERE p.team_id = ? ORDER BY p.requested_at, p.account_id`,
      )
      .bind(teamId),
    db
      .prepare(
        `SELECT d.account_id, d.device_id, d.sig_pub, d.enc_pub, d.name, d.created_at, d.endorsed_by, d.endorsement_sig
         FROM devices d JOIN pending p ON p.account_id = d.account_id
         WHERE p.team_id = ? ORDER BY d.created_at, d.device_id`,
      )
      .bind(teamId),
  ]);
  const byUser = new Map<number, unknown[]>();
  for (const { account_id, ...device } of devices!.results as { account_id: number }[]) {
    byUser.set(account_id, [...(byUser.get(account_id) ?? []), device]);
  }
  // `github_id` is the account ID, under the name clients read.
  return Response.json(
    (people!.results as { account_id: number }[]).map(({ account_id, ...p }) => ({
      github_id: account_id,
      ...p,
      devices: byUser.get(account_id) ?? [],
    })),
  );
}

/// The caller's own requests to join, so a client finds them again after a
/// restart.
async function myRequests(c: Ctx): Promise<Response> {
  const { results } = await c.env.DB.prepare(
    `SELECT p.team_id, t.name AS team_name, p.requested_at, u.login AS invited_by_login, p.invited_by AS invited_by_id, p.reminded_at
     FROM pending p JOIN teams t ON t.team_id = p.team_id LEFT JOIN accounts u ON u.id = p.invited_by
     WHERE p.account_id = ? ORDER BY p.requested_at, p.team_id`,
  )
    .bind(c.me.accountId)
    .all();
  return Response.json(results);
}

/// The one team endpoint a pending user may call. It does not go through
/// teamOf, which only knows members: the pending row is the check, and a
/// member (who has no business reminding anyone) gets the same 404 as a
/// stranger.
async function remind(c: Ctx, teamId: string): Promise<Response> {
  if (!ULID.test(teamId)) return notFound();
  const db = c.env.DB;
  const t = now();
  // The hour is checked in the update, so two reminders at once set it once.
  // The read is in the same batch, so it sees the request the update saw: a
  // request rejected and made again in between cannot answer 429 by mistake.
  const [result, read] = await db.batch([
    db
      .prepare(
        `UPDATE pending SET reminded_at = ?3 WHERE team_id = ?1 AND account_id = ?2
           AND (reminded_at IS NULL OR reminded_at <= ?3 - ${REMIND_EVERY})
           AND NOT EXISTS (SELECT 1 FROM members WHERE team_id = ?1 AND account_id = ?2)`,
      )
      .bind(teamId, c.me.accountId, t),
    db
      .prepare(
        `SELECT reminded_at FROM pending WHERE team_id = ?1 AND account_id = ?2
           AND NOT EXISTS (SELECT 1 FROM members WHERE team_id = ?1 AND account_id = ?2)`,
      )
      .bind(teamId, c.me.accountId),
  ]);
  if (result!.meta.changes === 1) {
    await teamChanged(c.env, teamId, "pending");
    await userChanged(c.env, [c.me.accountId], "pending");
    return new Response(null, { status: 204 });
  }
  const row = read!.results[0] as { reminded_at: number | null } | undefined;
  if (!row) return notFound();
  const retryAt = (row.reminded_at ?? t) + REMIND_EVERY;
  const minutes = Math.max(1, Math.ceil((retryAt - t) / 60));
  return Response.json(
    { error: `you reminded this team in the last hour: try again in ${minutes} min`, retry_at: retryAt },
    { status: 429, headers: { "Retry-After": String(Math.max(0, retryAt - t)) } },
  );
}

const ADMIN_ROLE = "'owner', 'admin'";
/// Any member, for the one write a member may make: a rotation's key.
const ANY_ROLE = "'owner', 'admin', 'member'";

/// SQL that holds while the session `session` is live at time `t`, its user
/// is not blocked, and is an owner or admin of team `team` (only an owner, with
/// `roles` "'owner'"; any member with `ANY_ROLE`). For a write that must not
/// commit after the caller lost any of them while it ran. Membership gives
/// Teams access by itself (TEAMS_ACCESS), so the flag is not read.
function stillAdmin(team: string, session: string, t: string, roles = ADMIN_ROLE): string {
  return `EXISTS (SELECT 1 FROM sessions s
    JOIN members a ON a.account_id = s.account_id AND a.team_id = ${team} AND a.role IN (${roles})
    JOIN accounts u ON u.id = s.account_id AND u.blocked_at IS NULL
    WHERE s.token_hash = ${session} AND s.expires_at > ${t})`;
}

// ---- membership log ------------------------------------------------------------

const LOG_MOVED = "the team's log moved on: fetch it and sign the change again";

/// SQL over team `?1`: `account` is a member, with `role` when given. What a
/// change leaves behind, which its log entry is appended on. Both are values
/// the Worker checked: an account ID and one of ROLES.
function isMember(account: number, role?: Role): string {
  return `EXISTS (SELECT 1 FROM members WHERE team_id = ?1 AND account_id = ${Math.trunc(account)}${role ? ` AND role = '${role}'` : ""})`;
}

/// The log entry a membership change of team `teamId` came with (the body's
/// `entry`), checked against the log as it is now; `want` says whether it is
/// the change the request makes. A v1 team, one with no log, takes the change
/// without one. `head` is the log's head the change must still find as it
/// writes (`logAt`): the entry's predecessor, or -1 for a v1 team, so a team
/// moved onto the log in between does not take a change without an entry.
async function changeEntry(c: Ctx, teamId: string, body: unknown, want: (e: Entry) => string | null): Promise<{ entry: Entry | null; head: number } | Response> {
  const raw = isObject(body) ? body["entry"] : undefined;
  const state = await logState(c.env.DB, teamId);
  if (raw === undefined || raw === null) {
    if (state.head) return error(409, "this team keeps a membership log: the change needs its signed entry");
    return { entry: null, head: -1 };
  }
  if (!state.head) return error(409, "this team has no log yet: an owner moves it onto the log first");
  const e = await parseEntry(raw, teamId);
  if (typeof e === "string") return error(400, e);
  if (e.by !== c.me.accountId) return error(400, "the log entry is signed by someone else");
  const mismatch = want(e);
  if (mismatch !== null) return error(400, mismatch);
  const refused = await apply(state, e, devicesIn(c.env.DB));
  if (refused) return error(...refused);
  return { entry: e, head: e.seq - 1 };
}

/// Whether team `teamId`'s log still ends at `head`, to tell a change the
/// log refused from one its other conditions did.
async function logStill(db: D1Database, teamId: string, head: number): Promise<boolean> {
  return (await db.prepare(`SELECT 1 WHERE ${logAt(head)}`).bind(teamId).first()) !== null;
}

/// A team's log, oldest first, from the entry after `?after=` (all of it
/// without), at most LOG_PAGE entries; `more` says whether a next page has
/// any. With it, every device of each user an entry in the page names, as
/// signer or subject: a client checks entries of admins who have left, whom
/// `GET /devices` no longer lists. It checks them against the first device
/// the log pinned, so it need not trust these rows.
async function getLog(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  const afterText = c.url.searchParams.get("after");
  if (afterText !== null && !/^(0|[1-9][0-9]{0,8})$/.test(afterText)) return error(400, "after is a seq, 0 or more");
  const after = afterText === null ? -1 : Number(afterText);
  const db = c.env.DB;
  const { results } = await db
    .prepare("SELECT body FROM team_log WHERE team_id = ? AND seq > ? ORDER BY seq LIMIT ?")
    .bind(teamId, after, LOG_PAGE + 1)
    .all<{ body: string }>();
  const entries = results.slice(0, LOG_PAGE).map((r) => JSON.parse(r.body) as Entry);
  const users = [...new Set(entries.flatMap((e) => [e.by, e.subject]))];
  const devices: Record<string, unknown[]> = Object.fromEntries(users.map((u) => [String(u), []]));
  if (users.length > 0) {
    const rows = await db
      .prepare(
        `SELECT account_id, device_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig FROM devices
         WHERE account_id IN (SELECT value FROM json_each(?)) ORDER BY account_id, created_at, device_id`,
      )
      .bind(JSON.stringify(users))
      .all<{ account_id: number }>();
    for (const { account_id, ...row } of rows.results) devices[String(account_id)]!.push(row);
  }
  return Response.json({ entries, devices, more: results.length > LOG_PAGE });
}

/// Moves a v1 team onto the log: an owner signs the roster as D1 has it, a
/// `create` for themselves, an `add` for each other member, and a `role` for
/// each who is not a `member`. Written only while the team still has no log,
/// the same members with the same roles, and the caller is still an owner.
async function startLog(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (team.role !== "owner") return error(403, "only an owner can move a team onto the log");
  const db = c.env.DB;
  const roster = await logState(db, teamId);
  if (roster.head) return error(409, "this team keeps a membership log already");
  const body = await jsonBody(c.request, MAX_BODY);
  const list = isObject(body) ? body["entries"] : null;
  // One create, an add for each other member, and a role for each member at most.
  const most = 2 * roster.members.size;
  if (!Array.isArray(list) || list.length === 0 || list.length > most) return error(400, `expected {"entries": [...]} with 1 to ${most} entries`);
  const state: LogState = { members: new Map(), head: null };
  const devices = devicesIn(db);
  const rows: { seq: number; hash: string; body: string }[] = [];
  for (const raw of list) {
    const e = await parseEntry(raw, teamId);
    if (typeof e === "string") return error(400, e);
    if (e.seq === 0 && e.by !== c.me.accountId) return error(400, "the log's create is signed by the owner who moves the team");
    const refused = await apply(state, e, devices);
    if (refused) return error(refused[0] === 409 ? 400 : refused[0], refused[1]);
    rows.push({ seq: e.seq, hash: state.head!.hash, body: JSON.stringify(e) });
  }
  const same = state.members.size === roster.members.size && [...roster.members].every(([id, role]) => state.members.get(id) === role);
  if (!same) return error(409, "the entries do not describe the team's members as they are: fetch the team and sign them again");
  const members = JSON.stringify([...roster.members]);
  // One statement, so its conditions hold for every entry or none is written.
  const result = await db
    .prepare(
      `INSERT INTO team_log (team_id, seq, hash, body, created_at)
       SELECT ?1, json_extract(value, '$.seq'), json_extract(value, '$.hash'), json_extract(value, '$.body'), ?3 FROM json_each(?2)
       WHERE ${logAt(-1)} AND ${stillAdmin("?1", "?4", "?3", "'owner'")}
         AND (SELECT COUNT(*) FROM members WHERE team_id = ?1) = json_array_length(?5)
         AND NOT EXISTS (SELECT 1 FROM members m WHERE m.team_id = ?1 AND NOT EXISTS (
           SELECT 1 FROM json_each(?5) r WHERE json_extract(r.value, '$[0]') = m.account_id AND json_extract(r.value, '$[1]') = m.role))`,
    )
    .bind(teamId, JSON.stringify(rows), now(), c.me.hash, members)
    .run();
  if (result.meta.changes === rows.length) return Response.json(state.head);
  if (!(await logStill(db, teamId, -1))) return error(409, "this team keeps a membership log already");
  if (!(await db.prepare(`SELECT 1 WHERE ${stillAdmin("?1", "?2", "unixepoch()", "'owner'")}`).bind(teamId, c.me.hash).first())) {
    return error(403, "only an owner can move a team onto the log");
  }
  return error(409, "the team's members changed: fetch the team and sign them again");
}

async function approve(c: Ctx, teamId: string, id: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  const device = await callerDevice(c);
  if (device instanceof Response) return device;
  if (!NUMERIC_ID.test(id)) return error(404, "no such request");
  const accountId = Number(id);
  const db = c.env.DB;
  const pending = await db.prepare("SELECT request_id FROM pending WHERE team_id = ? AND account_id = ?").bind(teamId, accountId).first<{ request_id: string }>();
  if (!pending) return error(404, "no such request");
  const body = await jsonBody(c.request, MAX_BODY);
  // The request the admin reviewed. A reject and a new accept in between make
  // a new one, which this approval must not admit.
  const requestId = isObject(body) ? body["request_id"] : null;
  if (typeof requestId !== "string" || requestId.length === 0 || requestId.length > 64) {
    return error(400, 'expected {"request_id", "envelopes"}: request_id as GET .../pending lists it');
  }
  if (pending.request_id !== requestId) return error(409, "the request changed: fetch the pending list again");
  // Without a key there is nothing to hand over yet.
  if (team.keyed_epoch < 1) return error(409, "the team has no key yet: upload the first envelopes");

  const envelopes = await signedEnvelopes(body, teamId, device);
  if (envelopes instanceof Response) return envelopes;
  // Only active devices: a revoked one is not owed an envelope.
  const { results } = await db.prepare("SELECT device_id FROM devices WHERE account_id = ? AND revoked_at IS NULL").bind(accountId).all<{ device_id: string }>();
  const theirs = new Set(results.map((d) => d.device_id));
  // What the admin reviewed: their devices and the team's keyed_epoch. An
  // applicant who added a device, or a rotation that ended, since then is a
  // refresh and retry (409), not a bad request. Without these fields an
  // approval is only checked against what is there now.
  const seen = reviewed(body);
  if (typeof seen === "string") return error(400, seen);
  if (
    (seen.keyedEpoch !== null && seen.keyedEpoch !== team.keyed_epoch) ||
    (seen.devices !== null && (seen.devices.size !== theirs.size || [...seen.devices].some((d) => !theirs.has(d))))
  ) {
    return error(409, "the team's key or their devices changed: fetch them again and retry");
  }
  for (const e of envelopes) {
    if (!theirs.has(e.device_id)) return error(400, `device ${e.device_id} is not one of the new member's`);
    if (e.epoch > team.keyed_epoch) return error(400, `epoch ${e.epoch} has no key yet`);
  }
  // Every device, every epoch with a key from the first one given through the
  // newest. An admin may leave out the oldest epochs, never a device. Two
  // removals before a rotation skip an epoch, so the epochs with a key are
  // the ones with envelopes, not every number in between.
  const first = Math.min(...envelopes.map((e) => e.epoch));
  const keyed = await keyedEpochs(db, teamId, first, team.keyed_epoch);
  for (const e of envelopes) {
    if (!keyed.has(e.epoch)) return error(400, `epoch ${e.epoch} has no key`);
  }
  if (envelopes.length !== theirs.size * keyed.size) {
    return error(400, `expected one envelope per device of the new member and epoch with a key, ${first} to ${team.keyed_epoch}`);
  }
  const log = await changeEntry(c, teamId, body, (e) => (e.kind === "add" && e.subject === accountId ? null : "the log entry is not the add of this member"));
  if (log instanceof Response) return log;

  // The checks above hold at commit, or nobody is added: the caller still an
  // owner or admin with a live session and the flag, the same request still
  // pending, the same newest key, the same devices (they are never deleted,
  // so the same count is the same set), and room in the team: for one more
  // member, and for their devices in one rotation.
  const maxMembers = (await teamPlan(c.env, teamId)).teamMembers;
  const t = now();
  const done = await db.batch([
    db
      .prepare(
        `INSERT INTO members (team_id, account_id, role, joined_at)
         SELECT ?1, ?2, 'member', ?3
         WHERE EXISTS (SELECT 1 FROM pending WHERE team_id = ?1 AND account_id = ?2 AND request_id = ?6)
           AND ${stillAdmin("?1", "?7", "?3")}
           AND (SELECT keyed_epoch FROM teams WHERE team_id = ?1) = ?4
           AND (SELECT COUNT(*) FROM devices WHERE account_id = ?2 AND revoked_at IS NULL) = ?5
           AND (SELECT COUNT(*) FROM members WHERE team_id = ?1) < ?8
           AND ${devicesOfTeam("?1")} + ?5 <= ${MAX_ENVELOPES}
           AND ${logAt(log.head)}
         ON CONFLICT DO NOTHING`,
      )
      .bind(teamId, accountId, t, team.keyed_epoch, theirs.size, requestId, c.me.hash, maxMembers),
    // Before the pending row goes: it still being there, with the member
    // added (insertEnvelope checks that), means this batch added them. An
    // approval that lost to another one, or whose request changed, writes
    // nothing.
    ...envelopes.map((e) =>
      db
        .prepare(
          insertEnvelope("AND EXISTS (SELECT 1 FROM pending WHERE team_id = ?1 AND account_id = ?6 AND request_id = ?7)"),
        )
        .bind(e.team_id, e.device_id, e.epoch, JSON.stringify(e), t, accountId, requestId),
    ),
    db
      .prepare(
        "DELETE FROM pending WHERE team_id = ?1 AND account_id = ?2 AND request_id = ?3 AND EXISTS (SELECT 1 FROM members WHERE team_id = ?1 AND account_id = ?2)",
      )
      .bind(teamId, accountId, requestId),
    ...(log.entry ? [await appendEntry(db, log.entry, isMember(accountId), t)] : []),
  ]);
  if (done[0]!.meta.changes === 1) {
    await teamChanged(c.env, teamId, "members", "pending", "envelopes");
    await userChanged(c.env, [accountId], "teams", "pending");
    return Response.json({ github_id: accountId, role: "member" });
  }
  if (!(await logStill(db, teamId, log.head))) return error(409, LOG_MOVED);
  const [allowed, still, count, devices] = await db.batch([
    db.prepare(`SELECT 1 WHERE ${stillAdmin("?1", "?2", "?3")}`).bind(teamId, c.me.hash, now()),
    db.prepare("SELECT request_id FROM pending WHERE team_id = ? AND account_id = ?").bind(teamId, accountId),
    db.prepare("SELECT COUNT(*) AS n FROM members WHERE team_id = ?").bind(teamId),
    db.prepare(`SELECT ${devicesOfTeam("?1")} AS n`).bind(teamId),
  ]);
  if (allowed!.results.length === 0) return notAdmin();
  if (still!.results.length === 0) return error(404, "no such request");
  if ((still!.results[0] as { request_id: string }).request_id !== requestId) return error(409, "the request changed: fetch the pending list again");
  if ((count!.results[0] as { n: number }).n >= maxMembers) return error(409, `at most ${maxMembers} members per team`);
  if ((devices!.results[0] as { n: number }).n + theirs.size > MAX_ENVELOPES) return error(409, TEAM_DEVICES_FULL);
  return error(409, "the team's key or their devices changed: fetch them again and retry");
}

/// The optional `devices` and `keyed_epoch` of an approval: the applicant's
/// device IDs and the team's keyed_epoch as the admin saw them.
function reviewed(body: unknown): { devices: Set<string> | null; keyedEpoch: number | null } | string {
  const devices = isObject(body) ? body["devices"] : undefined;
  const keyedEpoch = isObject(body) ? body["keyed_epoch"] : undefined;
  if (devices !== undefined && (!Array.isArray(devices) || devices.length > MAX_ENVELOPES || !devices.every((d) => typeof d === "string")))
    return "devices is a list of the device IDs you reviewed";
  if (keyedEpoch !== undefined && !Number.isSafeInteger(keyedEpoch)) return "keyed_epoch is the team's keyed_epoch you reviewed";
  return {
    devices: devices === undefined ? null : new Set(devices as string[]),
    keyedEpoch: keyedEpoch === undefined ? null : (keyedEpoch as number),
  };
}

async function reject(c: Ctx, teamId: string, id: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  if (!NUMERIC_ID.test(id)) return error(404, "no such request");
  const body = await jsonBody(c.request, MAX_BODY);
  // As in approve: a reject and a new accept in between make a new request,
  // which a late reject of the old one must leave alone.
  const requestId = isObject(body) ? body["request_id"] : null;
  if (typeof requestId !== "string" || requestId.length === 0 || requestId.length > 64) {
    return error(400, 'expected {"request_id"} as GET .../pending lists it');
  }
  const db = c.env.DB;
  const [result, allowed, still] = await db.batch([
    db.prepare(`DELETE FROM pending WHERE team_id = ?1 AND account_id = ?2 AND request_id = ?3 AND ${stillAdmin("?1", "?4", "unixepoch()")}`)
      .bind(teamId, Number(id), requestId, c.me.hash),
    db.prepare(`SELECT 1 WHERE ${stillAdmin("?1", "?2", "unixepoch()")}`).bind(teamId, c.me.hash),
    db.prepare("SELECT 1 FROM pending WHERE team_id = ? AND account_id = ?").bind(teamId, Number(id)),
  ]);
  if (result!.meta.changes) {
    await teamChanged(c.env, teamId, "pending");
    await userChanged(c.env, [Number(id)], "pending");
    return new Response(null, { status: 204 });
  }
  if (allowed!.results.length === 0) return notAdmin();
  if (still!.results.length > 0) return error(409, "the request changed: fetch the pending list again");
  return error(404, "no such request");
}

// ---- envelopes -----------------------------------------------------------------

/// The body's envelopes: in shape, for this team, from the calling device and
/// signed by it, at most one per device and epoch.
async function signedEnvelopes(body: unknown, teamId: string, from: Device): Promise<Envelope[] | Response> {
  const list = isObject(body) ? body["envelopes"] : null;
  if (!Array.isArray(list) || list.length === 0 || list.length > MAX_ENVELOPES) {
    return error(400, `expected {"envelopes": [...]} with 1 to ${MAX_ENVELOPES} envelopes`);
  }
  const key = await sigKey(from.sig_pub);
  if (!key) return error(400, "the calling device has no usable key");
  const seen = new Set<string>();
  const out: Envelope[] = [];
  for (const raw of list) {
    const e = parseEnvelope(raw, teamId);
    if (typeof e === "string") return error(400, e);
    if (e.from !== from.device_id) return error(400, "envelopes come from the calling device");
    // On the curve, or the recipient could not use it; the shape check above
    // only looks at its length and first byte.
    if (!(await isEncKey(e.eph_pub))) return error(400, "an envelope's eph_pub is not a P-256 public key");
    const slot = `${e.device_id}|${e.epoch}`;
    if (seen.has(slot)) return error(400, `two envelopes for device ${e.device_id} and epoch ${e.epoch}`);
    seen.add(slot);
    out.push(e);
  }
  for (const e of out) {
    if (!(await verify(key, e.sig, envelopeSigned(e)))) return error(400, `bad signature on the envelope for ${e.device_id}, epoch ${e.epoch}`);
  }
  return out;
}

/// Stores an envelope only while its device belongs to a member, so a removal
/// that lands first is not undone. It replaces one only from the same sending
/// device, or one whose sender is no longer a device of an admin (which
/// recipients would refuse). So a device that made a key too late cannot
/// overwrite the key that is in use. A replaced envelope keeps its first
/// time, so a rewrap does not move the epoch's `made_at`.
function storeEnvelope(db: D1Database, e: Envelope, t: number, roster: number, session: string): D1PreparedStatement {
  const guard = `AND (SELECT epoch FROM teams WHERE team_id = ?1) = ?6 AND ${stillAdmin("?1", "?7", "unixepoch()")}`;
  return db.prepare(insertEnvelope(guard)).bind(e.team_id, e.device_id, e.epoch, JSON.stringify(e), t, roster, session);
}

/// `rotation`: 1 for the envelopes that make their epoch's key, which a
/// recipient takes from any member's device.
function insertEnvelope(extra: string, rotation: 0 | 1 = 0): string {
  return `INSERT INTO envelopes (team_id, device_id, epoch, body, created_at, rotation)
    SELECT ?1, ?2, ?3, ?4, ?5, ${rotation} WHERE EXISTS (
      SELECT 1 FROM devices d JOIN members m ON m.account_id = d.account_id AND m.team_id = ?1 WHERE d.device_id = ?2 AND d.revoked_at IS NULL) ${extra}
    ON CONFLICT DO UPDATE SET body = excluded.body, rotation = excluded.rotation
    WHERE json_extract(envelopes.body, '$.from') = json_extract(excluded.body, '$.from') OR NOT ${senderIsAdmin("envelopes")}`;
}

/// SQL that holds while the stored envelope `row` was sent by a device of an
/// owner or admin of its team now. An upload may replace one that fails it and
/// `GET .../envelopes/stale` lists it. Both use this one test, so every
/// envelope listed there can be replaced. Recipients refuse one that fails it,
/// unless it made its epoch's key and its sender is still a member's device:
/// those are listed too, so an admin seals them again for clients from before
/// members could rotate.
function senderIsAdmin(row: string): string {
  return `EXISTS (SELECT 1 FROM devices d JOIN members m ON m.account_id = d.account_id AND m.team_id = ${row}.team_id
    WHERE d.device_id = json_extract(${row}.body, '$.from') AND m.role IN ('owner', 'admin'))`;
}

/// Whether this upload made the new key: the update in the same batch set
/// `key_upload` to its random ID (?6). Only the upload whose update won passes:
/// not another device's, nor a second upload of the same device, even with the
/// same envelopes.
const KEY_WON = "AND (SELECT key_upload FROM teams WHERE team_id = ?1) = ?6";

/// An envelope of an upload that makes a new key, written only after the same
/// batch made the new epoch the keyed one. So a key never lands for an epoch a
/// removal skipped, a second rotation cannot replace the key that won, and an
/// upload answered 409 writes nothing, its envelopes of older epochs included.
function storeWithNewKey(db: D1Database, e: Envelope, upload: string, t: number): D1PreparedStatement {
  return db.prepare(insertEnvelope(KEY_WON, 1)).bind(e.team_id, e.device_id, e.epoch, JSON.stringify(e), t, upload);
}

/// The epochs from `lo` to `hi` that have a key: the ones with envelopes. A
/// skipped epoch never gets any.
async function keyedEpochs(db: D1Database, teamId: string, lo: number, hi: number): Promise<Set<number>> {
  const { results } = await db
    .prepare("SELECT DISTINCT epoch FROM envelopes WHERE team_id = ? AND epoch BETWEEN ? AND ?")
    .bind(teamId, lo, hi)
    .all<{ epoch: number }>();
  return new Set(results.map((r) => r.epoch));
}

async function putEnvelopes(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  // Any member's device may make the key of a pending rotation, so one person
  // leaving does not stop the team until an admin opens Arakun. The rest
  // (rewraps, keys for new devices, older epochs) stays with admins.
  const admin = isAdmin(team.role);
  const device = await callerDevice(c);
  if (device instanceof Response) return device;
  const body = await jsonBody(c.request, MAX_BODY);
  const envelopes = await signedEnvelopes(body, teamId, device);
  if (envelopes instanceof Response) return envelopes;
  if (!admin && !envelopes.every((e) => e.epoch === team.epoch)) return notAdmin();

  const db = c.env.DB;
  const { results } = await db
    .prepare("SELECT d.device_id FROM devices d JOIN members m ON m.account_id = d.account_id WHERE m.team_id = ? AND d.revoked_at IS NULL")
    .bind(teamId)
    .all<{ device_id: string }>();
  const memberDevices = new Set(results.map((d) => d.device_id));
  const newKey = team.epoch > team.keyed_epoch;
  // The keyed_epoch the client saw when it made these envelopes. A rotation
  // upload is one made while the epoch was not keyed; arriving after it was,
  // it is a loser, not a rewrap, and must not replace the envelopes of the
  // key that won. Rewraps and grants to new devices name the keyed_epoch
  // they saw, which is the current one, and go through. Without the field
  // the old behavior stays, which is why clients send it.
  const expectedKeyed = isObject(body) && typeof body["keyed_epoch"] === "number" ? body["keyed_epoch"] : null;
  const roster = isObject(body) ? body["roster_epoch"] : undefined;
  if (roster !== undefined && !Number.isSafeInteger(roster)) return error(400, "roster_epoch must be an integer");
  if (roster !== undefined && roster !== team.epoch) return error(409, "membership changed: fetch the team again");
  if (expectedKeyed !== null && expectedKeyed > team.keyed_epoch) return error(400, `keyed_epoch ${expectedKeyed} is ahead of the team's`);
  if (expectedKeyed !== null && expectedKeyed < team.keyed_epoch && envelopes.some((e) => e.epoch === team.epoch))
    return error(409, `another upload made the key for epoch ${team.epoch}: fetch it`);
  const keyed = await keyedEpochs(db, teamId, 1, team.keyed_epoch);
  const covered = new Set<string>();
  for (const e of envelopes) {
    if (!memberDevices.has(e.device_id)) return error(400, `device ${e.device_id} is not a member's device`);
    if (newKey && e.epoch === team.epoch) covered.add(e.device_id);
    else if (!keyed.has(e.epoch)) return error(400, `epoch ${e.epoch} is neither keyed nor the current one`);
  }
  // A new key is all or nothing: once it exists the old epoch is refused, so a
  // device left out would be locked out of the team.
  const keying = covered.size > 0;
  if (!admin && !keying) return notAdmin();
  if (keying && covered.size !== memberDevices.size) {
    return error(400, `the first envelopes of epoch ${team.epoch} must cover every device of every member`);
  }

  const t = now();
  const upload = crypto.randomUUID();
  const done = await db.batch([
    // First, so the new key's envelopes below can see whether it won. Only if
    // no removal bumped the epoch since we read it, no other device keyed it
    // first, and every member device is still covered: an approval or a new
    // device in between would otherwise be left without the key.
    ...(keying
      ? [
          db
            .prepare(
              `UPDATE teams SET keyed_epoch = ?1, key_upload = ?4 WHERE team_id = ?2 AND epoch = ?1 AND keyed_epoch < ?1 AND ${stillAdmin("?2", "?5", "unixepoch()", ANY_ROLE)} AND NOT EXISTS (
                 SELECT 1 FROM devices d JOIN members m ON m.account_id = d.account_id AND m.team_id = ?2
                 WHERE d.revoked_at IS NULL AND d.device_id NOT IN (SELECT value FROM json_each(?3)))`,
            )
            .bind(team.epoch, teamId, JSON.stringify([...covered]), upload, c.me.hash),
        ]
      : []),
    ...envelopes.map((e) => (keying ? storeWithNewKey(db, e, upload, t) : storeEnvelope(db, e, t, team.epoch, c.me.hash))),
    db
      .prepare(`SELECT epoch, keyed_epoch, ${stillAdmin("?1", "?2", "unixepoch()", keying ? ANY_ROLE : undefined)} AS admin FROM teams WHERE team_id = ?1`)
      .bind(teamId, c.me.hash),
  ]);
  const after = done[done.length - 1]!.results[0] as { epoch: number; keyed_epoch: number; admin: number } | undefined;
  if (!after || !after.admin) return notAdmin();
  if (!keying && after.epoch !== team.epoch) return error(409, "membership changed: fetch the team again");
  if (keying && done[0]!.meta.changes !== 1) {
    if (after.epoch !== team.epoch) return error(409, `epoch ${team.epoch} was skipped: make a key for epoch ${after.epoch}`);
    if (after.keyed_epoch >= team.epoch) return error(409, `another upload made the key for epoch ${team.epoch}: fetch it`);
    return error(409, "a member or device changed: fetch the devices again and retry");
  }
  // What was written, which is less than what was sent when another device's
  // envelopes were there first.
  const stored = done.slice(keying ? 1 : 0, -1).reduce((n, r) => n + r.meta.changes, 0);
  // A new key changes the team's keyed_epoch too, which GET /teams lists.
  if (stored > 0) await teamChanged(c.env, teamId, ...(keying ? (["envelopes", "team"] as const) : (["envelopes"] as const)));
  return Response.json({ stored, epoch: after.epoch, rotation_pending: after.keyed_epoch < after.epoch });
}

async function getEnvelopes(c: Ctx, teamId: string): Promise<Response> {
  // made_at is when the epoch's key first reached the team, not when this
  // device got it: a device added later still sees how old the key is.
  // rotation says the envelope made its epoch's key, so the recipient takes it
  // from a member's device too. Both sit next to the signed fields and are not
  // covered by the signature.
  // The envelopes are read with the checks. They are the device's own, by
  // the id the request names, and go out only once that device is the caller's.
  const access = await memberDevice(c, teamId, (device) => [
    c.env.DB.prepare(
      `SELECT e.body, e.rotation, (SELECT MIN(x.created_at) FROM envelopes x WHERE x.team_id = e.team_id AND x.epoch = e.epoch) AS made_at
       FROM envelopes e WHERE e.team_id = ? AND e.device_id = ? ORDER BY e.epoch`,
    ).bind(teamId, device),
  ]);
  if (access instanceof Response) return access;
  const results = access.rest[0] as { body: string; rotation: number; made_at: number }[];
  return Response.json(results.map((r) => ({ ...JSON.parse(r.body), made_at: r.made_at, rotation: r.rotation === 1 })));
}

/// Where the envelopes of current members' devices sit whose sender is no
/// longer a device of an owner or admin: one who was demoted, left or was
/// removed. Their recipients refuse them, so an admin's device seals those
/// epochs again. Only the device and epoch of each, never the envelope.
/// Newest epochs first, at most one upload's worth; the rest show once these
/// are replaced.
async function staleEnvelopes(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  const { results } = await c.env.DB.prepare(
    `SELECT e.device_id, e.epoch FROM envelopes e
     JOIN devices r ON r.device_id = e.device_id
     JOIN members rm ON rm.team_id = e.team_id AND rm.account_id = r.account_id
     WHERE e.team_id = ? AND NOT ${senderIsAdmin("e")}
     ORDER BY e.epoch DESC, e.device_id LIMIT ${MAX_ENVELOPES}`,
  )
    .bind(teamId)
    .all<{ device_id: string; epoch: number }>();
  return Response.json(results);
}

// ---- members -------------------------------------------------------------------

/// Gives a member another role. Only an owner may: to make someone an admin
/// or a member, add an owner, or step down. Handing the team over is two
/// calls, the other person to owner and then the caller to admin, so a
/// failure in between leaves two owners, never none.
async function setRole(c: Ctx, teamId: string, id: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (team.role !== "owner") return notOwner();
  if (!NUMERIC_ID.test(id)) return error(404, "no such member");
  const body = await jsonBody(c.request, 4096);
  const role = isObject(body) ? body["role"] : null;
  if (typeof role !== "string" || !ROLES.includes(role)) return error(400, 'expected {"role": "..."}: owner, admin or member');
  const target = Number(id);
  const db = c.env.DB;
  const log = await changeEntry(c, teamId, body, (e) =>
    e.kind === "role" && e.subject === target && e.role === role ? null : "the log entry is not this role change",
  );
  if (log instanceof Response) return log;
  const t = now();
  // The caller still an owner with a live session and the flag, and the
  // owner count, are read in the update, not before it: two owners who step
  // down at once cannot both pass and leave the team with none, and an owner
  // demoted meanwhile changes nothing. SQLite counts a row set to the role it
  // has as changed, so a retry answers 200.
  const [result, allowed, row] = await db.batch([
    db
      .prepare(
        `UPDATE members SET role = ?3 WHERE team_id = ?1 AND account_id = ?2
           AND ${stillAdmin("?1", "?4", "unixepoch()", "'owner'")}
           AND (?3 = 'owner' OR role <> 'owner' OR (SELECT COUNT(*) FROM members WHERE team_id = ?1 AND role = 'owner') > 1)
           AND ${logAt(log.head)}`,
      )
      .bind(teamId, target, role, c.me.hash),
    db.prepare(`SELECT 1 WHERE ${stillAdmin("?1", "?2", "unixepoch()", "'owner'")}`).bind(teamId, c.me.hash),
    db.prepare("SELECT 1 FROM members WHERE team_id = ? AND account_id = ?").bind(teamId, target),
    ...(log.entry ? [await appendEntry(db, log.entry, isMember(target, role as Role), t)] : []),
  ]);
  if (result!.meta.changes === 1) {
    // The target's role is in their own GET /teams too.
    await teamChanged(c.env, teamId, "members");
    await userChanged(c.env, [target], "teams");
    return Response.json({ github_id: target, role });
  }
  if (!(await logStill(db, teamId, log.head))) return error(409, LOG_MOVED);
  if (allowed!.results.length === 0) return notOwner();
  if (row!.results.length === 0) return error(404, "no such member");
  return error(409, "a team needs an owner: make someone else an owner first");
}

async function removeMember(c: Ctx, teamId: string, id: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!NUMERIC_ID.test(id)) return notFound();
  const target = Number(id);
  const self = target === c.me.accountId;
  if (!self && !isAdmin(team.role)) return notAdmin();
  const db = c.env.DB;
  const row = await db.prepare("SELECT role FROM members WHERE team_id = ? AND account_id = ?").bind(teamId, target).first<{ role: Role }>();
  if (!row) return notFound();
  if (row.role === "owner" && !self && team.role !== "owner") return error(403, "only an owner can remove an owner");
  // The entry, if any, comes in the body, which a DELETE may carry.
  const body = await jsonBody(c.request, 8192);
  const log = await changeEntry(c, teamId, body, (e) => {
    if (self) return e.kind === "leave" ? null : "the log entry is not your leave";
    return e.kind === "remove" && e.subject === target ? null : "the log entry is not the remove of this member";
  });
  if (log instanceof Response) return log;

  // Every statement holds only while the target is still a member and is not
  // the last owner. The owner count is read in the batch, not before it, so
  // two owners who leave at once cannot both pass and leave the team with
  // none. The member row goes last, so the conditions read the same rows in
  // each statement.
  const removable = `EXISTS (SELECT 1 FROM members WHERE team_id = ?1 AND account_id = ?2 AND (role <> 'owner'
    OR (SELECT COUNT(*) FROM members WHERE team_id = ?1 AND role = 'owner') > 1)) AND ${logAt(log.head)}`;
  const results = await db.batch([
    // The removed member holds every key so far; the next one must be new.
    // Only once, so two removals of the same member at once bump it once.
    db.prepare(`UPDATE teams SET epoch = epoch + 1 WHERE team_id = ?1 AND ${removable}`).bind(teamId, target),
    db
      .prepare(`DELETE FROM envelopes WHERE team_id = ?1 AND device_id IN (SELECT device_id FROM devices WHERE account_id = ?2) AND ${removable}`)
      .bind(teamId, target),
    db.prepare(`DELETE FROM members WHERE team_id = ?1 AND account_id = ?2 AND ${removable}`).bind(teamId, target),
    db.prepare("SELECT epoch FROM teams WHERE team_id = ?").bind(teamId),
    db.prepare("SELECT channel_id FROM channels WHERE team_id = ?").bind(teamId),
    db.prepare("SELECT role FROM members WHERE team_id = ? AND account_id = ?").bind(teamId, target),
    ...(log.entry ? [await appendEntry(db, log.entry, `NOT ${isMember(target)}`, now())] : []),
  ]);
  if (results[0]!.meta.changes !== 1) {
    if (!(await logStill(db, teamId, log.head))) return error(409, LOG_MOVED);
    // Still there means the batch found them to be the last owner.
    return results[5]!.results.length > 0 ? error(409, "the last owner cannot leave") : notFound();
  }
  const epoch = (results[3]!.results[0] as { epoch: number }).epoch;
  // Their open sockets go now, not at the next message. A kick that fails is
  // not retried: every message checks each recipient and closes their socket
  // before it delivers, so a missed socket never gets anything new.
  const channels = results[4]!.results as { channel_id: string }[];
  const kicks = await Promise.allSettled([
    ...channels.map((ch) => channelStub(c.env, teamId, ch.channel_id).kick(target)),
    eventsStub(c.env, `team:${teamId}`).kick(target),
  ]);
  for (const k of kicks) if (k.status === "rejected") report("kick failed", k.reason);
  await teamChanged(c.env, teamId, "members", "team", "envelopes");
  await userChanged(c.env, [target], "teams");
  return Response.json({ epoch, rotation_pending: true });
}

// ---- channels ------------------------------------------------------------------

function channelStub(env: Env, teamId: string, channelId: string) {
  return env.CHANNEL.get(env.CHANNEL.idFromName(`${teamId}/${channelId}`));
}

async function createChannel(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  const body = await jsonBody(c.request, 8192);
  if (!isObject(body)) return error(400, 'expected {"channel_id", "name_ct"}');
  const channelId = body["channel_id"];
  if (typeof channelId !== "string" || !ULID.test(channelId)) return error(400, "channel_id is a ULID");
  const name = parseSealedName(body["name_ct"]);
  if (typeof name === "string") return error(400, name);
  if (!epochAllowed(name.epoch, team.epoch, team.keyed_epoch)) return error(400, `name_ct: ${epochRefused(name.epoch, team.epoch, team.keyed_epoch).error}`);
  const db = c.env.DB;
  const maxChannels = (await teamPlan(c.env, teamId)).teamChannels;
  // The name's epoch is checked in the insert too, as in renameChannel: a
  // removal or a rotation that ends between the read above and this write
  // would store a name sealed with a retired key.
  const result = await db
    .prepare(
      `INSERT INTO channels (team_id, channel_id, name_ct, created_by, created_at)
       SELECT ?1, ?2, ?3, ?4, ?5 WHERE (SELECT COUNT(*) FROM channels WHERE team_id = ?1) < ?7
         AND (SELECT keyed_epoch FROM teams WHERE team_id = ?1) = ?6
         AND (SELECT epoch FROM teams WHERE team_id = ?1) = ?6
       ON CONFLICT DO NOTHING`,
    )
    .bind(teamId, channelId, JSON.stringify(name), c.me.accountId, now(), name.epoch, maxChannels)
    .run();
  if (result.meta.changes === 1) {
    await teamChanged(c.env, teamId, "channels");
    return Response.json({ channel_id: channelId }, { status: 201 });
  }
  const exists = await db.prepare("SELECT 1 FROM channels WHERE team_id = ? AND channel_id = ?").bind(teamId, channelId).first();
  if (exists) return error(409, "a channel with this ID exists");
  const still = await db.prepare("SELECT epoch, keyed_epoch FROM teams WHERE team_id = ?").bind(teamId).first<{ epoch: number; keyed_epoch: number }>();
  return error(409, still?.keyed_epoch !== name.epoch || still.epoch !== name.epoch ? "the team's key changed: fetch it and seal the name again" : `at most ${maxChannels} channels per team`);
}

/// Seals a channel's name again: after a rotation, so members approved
/// without the older epochs can read it, or to rename it.
async function renameChannel(c: Ctx, teamId: string, channelId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (!isAdmin(team.role)) return notAdmin();
  if (!ULID.test(channelId)) return notFound();
  const body = await jsonBody(c.request, 8192);
  const name = parseSealedName(isObject(body) ? body["name_ct"] : null);
  if (typeof name === "string") return error(400, name);
  if (!epochAllowed(name.epoch, team.epoch, team.keyed_epoch)) return error(400, `name_ct: ${epochRefused(name.epoch, team.epoch, team.keyed_epoch).error}`);
  const db = c.env.DB;
  // Only while that epoch is still the current one with envelopes, and never
  // back to an older epoch than the stored name's.
  const result = await db
    .prepare(
      `UPDATE channels SET name_ct = ?3 WHERE team_id = ?1 AND channel_id = ?2
         AND json_extract(name_ct, '$.epoch') <= ?4 AND (SELECT keyed_epoch FROM teams WHERE team_id = ?1) = ?4
         AND (SELECT epoch FROM teams WHERE team_id = ?1) = ?4`,
    )
    .bind(teamId, channelId, JSON.stringify(name), name.epoch)
    .run();
  if (result.meta.changes === 1) {
    await teamChanged(c.env, teamId, "channels");
    return Response.json({ channel_id: channelId });
  }
  const exists = await db.prepare("SELECT 1 FROM channels WHERE team_id = ? AND channel_id = ?").bind(teamId, channelId).first();
  return exists ? error(409, "the team's key changed: fetch it and seal the name again") : notFound();
}

/// The checks a channel's socket and history share: member, device, channel.
async function channelAccess(c: Ctx, teamId: string, channelId: string): Promise<{ team: Team; device: Device } | Response> {
  const known = ULID.test(channelId);
  const access = await memberDevice(c, teamId, () =>
    known ? [c.env.DB.prepare("SELECT 1 FROM channels WHERE team_id = ? AND channel_id = ?").bind(teamId, channelId)] : [],
  );
  if (access instanceof Response) return access;
  if (!known || access.rest[0]!.length === 0) return notFound();
  return { team: access.team, device: access.device };
}

async function openSocket(c: Ctx, teamId: string, channelId: string): Promise<Response> {
  const access = await channelAccess(c, teamId, channelId);
  if (access instanceof Response) return access;
  if (c.request.headers.get("Upgrade")?.toLowerCase() !== "websocket") return error(426, "expected a WebSocket upgrade");
  // `presence=0` opens a socket that does not count toward presence, for a
  // channel the client reads but does not show.
  const presence = c.url.searchParams.get("presence") ?? "1";
  if (presence !== "0" && presence !== "1") return error(400, "presence is 0 or 1");
  // A request made here, not the client's: only these headers reach the
  // object, so a client cannot send its own copies of the trusted ones.
  const headers = new Headers({
    Upgrade: "websocket",
    [TRUSTED.accountId]: String(c.me.accountId),
    [TRUSTED.deviceId]: access.device.device_id,
    [TRUSTED.sigPub]: access.device.sig_pub,
    [TRUSTED.teamId]: teamId,
    [TRUSTED.channelId]: channelId,
    // The session's hash, so the object can end the socket with the session.
    [TRUSTED.session]: c.me.hash,
    [TRUSTED.presence]: presence,
  });
  return channelStub(c.env, teamId, channelId).fetch("https://channel/ws", { headers });
}

async function history(c: Ctx, teamId: string, channelId: string): Promise<Response> {
  const access = await channelAccess(c, teamId, channelId);
  if (access instanceof Response) return access;
  const afterText = c.url.searchParams.get("after") ?? "0";
  const limitText = c.url.searchParams.get("limit") ?? String(HISTORY_LIMIT);
  const after = /^[0-9]{1,15}$/.test(afterText) ? Number(afterText) : NaN;
  const limit = /^[0-9]{1,3}$/.test(limitText) ? Number(limitText) : NaN;
  if (!Number.isSafeInteger(after)) return error(400, "after is a seq, 0 or more");
  if (!(limit >= 1 && limit <= HISTORY_LIMIT)) return error(400, `limit is 1 to ${HISTORY_LIMIT}`);
  const beforeText = c.url.searchParams.get("before");
  const before = beforeText === "latest" ? Number.MAX_SAFE_INTEGER : beforeText === null ? undefined : Number(beforeText);
  if (beforeText !== null && (c.url.searchParams.has("after") || (beforeText !== "latest" && !/^[1-9][0-9]{0,14}$/.test(beforeText))))
    return error(400, "use either after or before; before is a positive seq or latest");
  const rows = await channelStub(c.env, teamId, channelId).history(after, limit, before);
  // Only release the captured page to a device that still has access.
  const grant = await c.env.DB.prepare(
    `SELECT s.expires_at FROM sessions s
     JOIN members m ON m.account_id = s.account_id AND m.team_id = ?2
     JOIN devices d ON d.account_id = s.account_id AND d.device_id = ?3 AND d.revoked_at IS NULL
     JOIN accounts u ON u.id = s.account_id AND u.blocked_at IS NULL
     WHERE s.token_hash = ?1`,
  ).bind(c.me.hash, teamId, access.device.device_id).first<{ expires_at: number }>();
  if (!grant || grant.expires_at <= now()) return notFound();
  return Response.json(rows);
}

/// The user behind a device that wrote in this channel, with all their
/// devices, so a member can check messages of someone who has left the team:
/// `GET /users/<id>/devices` only lists people who share a team now. Only a
/// device with a message the channel still keeps, so a member cannot look up
/// the devices of anyone who never wrote here.
async function sender(c: Ctx, teamId: string, channelId: string, deviceId: string): Promise<Response> {
  const access = await channelAccess(c, teamId, channelId);
  if (access instanceof Response) return access;
  if (!DEVICE_ID.test(deviceId)) return notFound();
  if (!(await channelStub(c.env, teamId, channelId).sent(deviceId))) return notFound();
  const db = c.env.DB;
  const [user, devices] = await db.batch([
    db.prepare("SELECT u.id AS account_id, u.login FROM devices d JOIN accounts u ON u.id = d.account_id WHERE d.device_id = ?").bind(deviceId),
    db
      .prepare(
        `SELECT device_id, sig_pub, enc_pub, name, created_at, endorsed_by, endorsement_sig FROM devices
         WHERE account_id = (SELECT account_id FROM devices WHERE device_id = ?) ORDER BY created_at, device_id`,
      )
      .bind(deviceId),
  ]);
  const row = user!.results[0] as { account_id: number; login: string } | undefined;
  if (!row) return notFound();
  return Response.json({ github_id: row.account_id, login: row.login, devices: devices!.results });
}

// ---- events ----------------------------------------------------------------

function eventsStub(env: Env, name: string) {
  return env.EVENTS.get(env.EVENTS.idFromName(name));
}

/// Tells a team's live sockets that these lists changed. A failure is
/// logged, not answered: the change itself is done, and clients still read
/// everything again now and then.
async function teamChanged(env: Env, teamId: string, ...what: TeamChange[]): Promise<void> {
  try {
    await eventsStub(env, `team:${teamId}`).changed(what);
  } catch (e) {
    report("team event failed", e);
  }
}

/// The same for users' own lists.
async function userChanged(env: Env, accountIds: number[], ...what: UserChange[]): Promise<void> {
  const sent = await Promise.allSettled([...new Set(accountIds)].map((id) => eventsStub(env, `user:${id}`).changed(what)));
  for (const r of sent) if (r.status === "rejected") report("user event failed", r.reason);
}

/// A new device: the user's own other devices list it, its teams' admins
/// owe it envelopes, and the admins of teams it waits for see it in the
/// request.
async function deviceAdded(env: Env, accountId: number): Promise<void> {
  try {
    const { results } = await env.DB.prepare(
      "SELECT team_id, 'devices' AS what FROM members WHERE account_id = ?1 UNION ALL SELECT team_id, 'pending' AS what FROM pending WHERE account_id = ?1",
    )
      .bind(accountId)
      .all<{ team_id: string; what: "devices" | "pending" }>();
    await Promise.all([userChanged(env, [accountId], "devices"), ...results.map((r) => teamChanged(env, r.team_id, r.what))]);
  } catch (e) {
    report("device events failed", e);
  }
}

/// Opens a socket on an events object, with the trusted headers built here.
function openEvents(c: Ctx, name: string, teamId?: string): Promise<Response> {
  const headers = new Headers({
    Upgrade: "websocket",
    [EVENTS_TRUSTED.accountId]: String(c.me.accountId),
    [EVENTS_TRUSTED.session]: c.me.hash,
  });
  if (teamId) headers.set(EVENTS_TRUSTED.teamId, teamId);
  return eventsStub(c.env, name).fetch("https://events/ws", { headers });
}

/// The caller's own live events: their teams, invites, requests and devices.
async function openUserEvents(c: Ctx): Promise<Response> {
  if (c.request.headers.get("Upgrade")?.toLowerCase() !== "websocket") return error(426, "expected a WebSocket upgrade");
  return openEvents(c, `user:${c.me.accountId}`);
}

/// A team's live events: channel heads, and which of its lists changed.
async function openTeamEvents(c: Ctx, teamId: string): Promise<Response> {
  const team = await teamOf(c, teamId);
  if (!team) return notFound();
  if (c.request.headers.get("Upgrade")?.toLowerCase() !== "websocket") return error(426, "expected a WebSocket upgrade");
  return openEvents(c, `team:${teamId}`, teamId);
}

/// The newest seq of every channel of the team, for unread counts, in one
/// call. Heads come from the team's events object; a channel it has never
/// heard from (its last message is older than the object) is asked once,
/// and what it says is kept there.
async function unread(c: Ctx, teamId: string): Promise<Response> {
  if (!ULID.test(teamId)) return notFound();
  // The channels are read with the membership, and used only by a member.
  const [team, listed] = await c.env.DB.batch([
    teamQuery(c, teamId),
    c.env.DB.prepare("SELECT channel_id FROM channels WHERE team_id = ? ORDER BY channel_id").bind(teamId),
  ]);
  if (team!.results.length === 0) return notFound();
  const channels = listed!.results as { channel_id: string }[];
  const events = eventsStub(c.env, `team:${teamId}`);
  const kept = await events.heads();
  const heads = new Map(kept.map((h) => [h.channel_id, h]));
  const unknown = channels.filter((ch) => !heads.has(ch.channel_id));
  // A channel without messages is kept at seq 0, so it is not asked again.
  const found = await Promise.all(
    unknown.map(async (ch): Promise<Head> => ({ channel_id: ch.channel_id, ...((await channelStub(c.env, teamId, ch.channel_id).head()) ?? { seq: 0, at: 0 }) })),
  );
  if (found.length > 0) await events.seed(found);
  for (const h of found) heads.set(h.channel_id, h);
  return Response.json(
    channels.map((ch) => {
      const h = heads.get(ch.channel_id);
      return { channel_id: ch.channel_id, seq: h?.seq ?? 0, at: h && h.seq > 0 ? h.at : null };
    }),
  );
}
