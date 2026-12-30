// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// A cloud machine: `arakun-server` in a container we run for an account with
// the `cloud` flag. One object per machine, named by its relay label, drives
// the container through `ctx.container` under the `durable_object` scheduling
// policy (the `Container` class loses support on 2026-12-31).
//
// The server inside dials the relay like any other computer: it claims its
// label at /machines/<label>/pc, and the account's devices reach it at
// /machines/<label>/ws. No new client protocol.
//
// Identity. The object makes the machine's P-256 key when the machine is
// created and keeps it, so the label is known before the container first runs
// and stays the same when a snapshot is lost. The key goes into the container
// only on a start from the image; a restored snapshot has it on disk already.
//
// Sign-in. Each start makes a new `cloud` session for the label (auth.ts,
// `newCloudSession`), which ends the one before. It goes in as an environment
// variable, never into the image; the entrypoint writes it where the server
// reads it, and sleep removes that file and ends the session before the
// snapshot, so a snapshot never holds a live token.
//
// Model credentials. The owner's API key for the agents (cloud_model.ts) is
// kept here sealed and goes in on every start, to a file under /run/arakun
// that sleep removes before the snapshot, with the copy Codex makes of a key.
// No removal, no snapshot. A closed machine gets a placeholder where the
// Worker can add the key on the way out.
//
// Plan sign-ins. The owner signs in to a Claude or ChatGPT plan inside the
// machine, and the agent's CLI keeps the token on the disk. Before a snapshot
// the image seals those files under a key made here for that one snapshot and
// kept with its record, never on the disk; the wake from it hands the key back.
// So a snapshot alone gives no token.
//
// GitHub (cloud_github.ts). Before each start the object hands the
// container's HTTPS traffic to github.com and api.github.com to the
// `GitHubGit` entrypoint, which adds a one-hour token from the Arakun Cloud
// GitHub App to git's and gh's requests from outside the container. The
// object keeps those tokens in memory only.
//
// Lifecycle. A device knocking at the machine's door wakes it (machines.ts),
// unless it asks for a wake itself (`?wake=0`), and so does the wake route
// when its person starts a task. An alarm checks every minute: while the
// server says an agent turn works, or the relay passed a frame between a
// device and the server in the last GRACE_MS, the container stays up and its
// inactivity timeout is renewed, since work inside the container is no
// activity to Cloudflare. A device connected without `?wake=` (an app from
// before it) keeps it up too: it cannot wake the machine when its person
// acts. Otherwise the object snapshots the disk and stops the container; the
// next wake restores the snapshot. A turn works while its agent sends
// events, or runs a tool that uses CPU. One waiting on you keeps it IDLE_MS,
// and one quiet for STUCK_MS looks stuck and sleeps the machine at once;
// both leave the owner a notice (see `judge`).
//
// Metering (cloud_meter.ts). The clock starts when the container does and
// stops after the snapshot. Each check adds what ran to the account's month
// and sleeps the machine at a limit; the alarm comes early enough to stop it
// on time. A container that stopped by itself is counted to its last check.
// The owner's run limit for one task is kept here, under `run_limit`.
//
// Size (cloud_size.ts). `size` is what the owner chose, `running_size` what the
// last start used. They differ from a change until the next start, and the
// clock counts at the second.
//
// Disk (cloud_disk.ts). Cloudflare keeps a snapshot 30 days after it was made
// or last restored. The object times it from just before it asked for either,
// writes that time to the machine's row for the daily check, and past the 30
// days neither offers the snapshot nor tries it: the next start is clean.
//
// Copy (cloud_copy.ts). Before the snapshot, sleep also saves /work and the
// agents' home to R2. A start from the image puts them back before the server
// runs. A wake during the save gives it up: the snapshot has the files.

import { DurableObject } from "cloudflare:workers";
import { retryingEnv } from "./d1_retry";
import { cookie, newCloudSession } from "./auth";
import { CLOUD_FLAG, hasGitHub } from "./access_requests";
import { startCommand, trustsStore } from "./cloud_egress";
import { R2Copies, RESTORE_MS, lost, release, type Copies, type Copy } from "./cloud_copy";
import { diskGone, markDisk } from "./cloud_disk";
import { DEFAULT_SIZE, SIZES, type Size } from "./cloud_size";
import {
  appConfigured,
  githubUserOf,
  installUrl,
  mintToken,
  TokenCache,
  API_HOST,
  GITHUB_HOST,
  NO_RECENT_REPO,
  RECENT_REPO_MS,
  type Access,
  type GitRequest,
  type RepoName,
} from "./cloud_github";
import { addAwake, addNotice, budgetOf, countStart, limitOf, limitText, msLeft, noticeStop, type Budget, type Limit, type RunLimit } from "./cloud_meter";
import { ALWAYS } from "./cloud_hosts";
import {
  keep,
  keychainHosts,
  keychainVars,
  newKeyPair,
  openValues,
  sealValues,
  usableAt,
  READ_KEY,
  REMOVE_KEY,
  WRITE_KEY,
  type Given,
  type KeychainState,
  type KeychainStore,
  type Unlocked,
} from "./cloud_keychain";
import { stateOf, type Checkpoint, type CheckpointList, type CheckpointRefused, type CheckpointState, type Fork } from "./cloud_checkpoints";
import { asleep, closed, inward, OPEN_PATH, opened, outward, PREVIEW_COOKIE, previewOf, Previews, silent } from "./cloud_preview";
import { hostsFor, modelVars, open, replacedBy, seal, OUTSIDE, PROVIDERS, type Model, type Outside, type Provider, type Stored } from "./cloud_model";
import { ACP_PACKAGE, SERVER_VERSION } from "./machine_versions";
import { tellKeychain } from "./phone_push";
import { labelOf } from "./relay/label";
import { planFor } from "./relay/limits";
import { b64url, fromB64url, now, type Env } from "./util";
import { transferOp, type TransferOp } from "./transfer";
import { guardClass, log, report } from "./telemetry";

/// Asleep after this long with no agent turn and nothing passing between a
/// device and the server (the relay's `used_at`), or since the last wake.
export const GRACE_MS = 2 * 60 * 1000;
/// How often use of a preview is written down.
const PREVIEW_USE_MS = 30 * 1000;
/// Asleep after this long with a turn waiting on you: it ends when the machine
/// sleeps, so an answer from a notification needs the time. Also the idle
/// time when the relay cannot say what passed.
export const IDLE_MS = 15 * 60 * 1000;
/// How often the alarm asks the server what it is doing.
export const CHECK_MS = 60 * 1000;
/// Cloudflare stops the container this long after the object last ran, as a
/// backstop for an alarm that never comes. Two missed checks past the idle
/// time; the API takes at most 6 hours. A stop here loses the disk since the
/// last snapshot.
export const BACKSTOP_MS = IDLE_MS + 2 * CHECK_MS;
/// The image's name under `images` of the container in cloudflare.config.ts.
export const IMAGE = "server";
/// Where the image keeps the server's files, and who runs it (machine/).
export const SERVER_DIR = "/home/arakun/.local/share/arakun/server";
export const SERVER_USER = "arakun";
/// What writes the owner's model credentials into the container, under
/// /run/arakun, and with `forget` removes them (machine/model-env).
export const MODEL_ENV = "/opt/arakun/bin/model-env";
/// The variable the key for the sealed plan sign-ins goes in.
export const SIGNIN_VAR = "ARAKUN_CLOUD_SIGNIN_KEY";
/// A turn with no agent event and no CPU-using tool for this long looks stuck.
export const STUCK_MS = 20 * 60 * 1000;
/// Less CPU than this between two checks is a tool that does nothing.
export const IDLE_CPU_SECONDS = 2;
/// How long the update at start (machine/update) may hold the server back
/// before the machine starts what its disk has. It waits only on a disk with
/// nothing to run, such as the first start: any other starts at once and
/// updates beside the server, for the next start.
export const UPDATE_SECONDS = 120;
/// Where machine/update says what the disk runs, what it staged for the next
/// start, and why an update failed.
export const UPDATE_STATUS = "/var/opt/arakun/update.json";
/// After a start from the image the alarm comes this often, so a container
/// that stopped during the install, or the install's result, is known while
/// the owner waits rather than up to a check late.
export const FIRST_START_CHECK_MS = 20 * 1000;
/// How long those early checks go on with no server answering: the update's
/// limit, and a minute for the container and the server's own start.
export const FIRST_START_MS = UPDATE_SECONDS * 1000 + 60 * 1000;
/// How long saving a copy may hold up a sleep.
export const COPY_MS = 5 * 60 * 1000;
/// How many starts try to put a copy back before one goes on without it.
export const RESTORE_TRIES = 3;
/// How long one `arakun-server status` may take.
const STATUS_TIMEOUT_MS = 10_000;
/// The soonest the alarm comes back, so a machine at its limit does not spin.
const MIN_CHECK_MS = 1000;

/// What the object keeps about its machine.
export interface MachineRecord {
  label: string;
  /// The owner's account ID. Stored under its old name, so records written
  /// before accounts had their own IDs read the same; for those it was the
  /// GitHub ID, which is the account's ID now.
  githubId: number;
  name: string;
  /// The account host the server signs in to and dials, such as
  /// `https://app.arakun.ai`.
  base: string;
  /// The relay key, PKCS#8 in the form `arakun-server` reads (base64url).
  identity: string;
  /// Its public half, the raw point (base64url): the label derives from it.
  identityPublic: string;
}

/// A snapshot restores only on the image it was taken from.
interface Snap {
  id: string;
  size: number;
  image: string;
  at: number;
  /// Opens the plan sign-ins sealed on this snapshot's disk (base64url).
  /// Missing on a snapshot from before they were sealed.
  signin?: string;
}

/// What the object keeps of the machine's update status (machine/update).
export interface ServerRecord {
  version: string | null;
  error: string | null;
  /// Unix milliseconds when it was read.
  at: number;
}

/// The longest update error the object keeps.
const MAX_UPDATE_ERROR = 300;

/// The update status machine/update writes, or null when it does not read as
/// one. The error is cut and kept to printable text: it ends up in a list an
/// operator reads.
export function parseUpdate(text: string): { version: string | null; error: string | null } | null {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof v !== "object" || v === null) return null;
  const { server, error } = v as Record<string, unknown>;
  if (server !== null && (typeof server !== "string" || !SERVER_VERSION.test(server))) return null;
  if (error !== null && typeof error !== "string") return null;
  return { version: server, error: error === null ? null : error.replace(/[^\x20-\x7e]/g, "").slice(0, MAX_UPDATE_ERROR) };
}

/// Where a start stopped: `start`, before the container came up, or
/// `install`, after it came up and before the server ran. `reason` is a short
/// code: `not_up` (the container never came up), `exited` (it stopped during
/// the install), `error`, or why the start was refused (`Refused`).
export interface StartFailed {
  step: "start" | "install";
  reason: string;
  /// Unix milliseconds.
  at: number;
}

/// How long the last start took, so a slow wake shows which part was slow.
export interface LastStart {
  /// Unix milliseconds when the container was asked for.
  at: number;
  /// From a snapshot, not from the image.
  restored: boolean;
  /// Until the container ran a command; null while it has not, or when it
  /// never came up.
  up_ms: number | null;
  /// Until the server came to the relay's door, when devices can reach it;
  /// null while it has not.
  dialed_ms: number | null;
}

/// What `arakun-server status` says about work and devices.
export interface ServerStatus {
  working: number;
  agentsBusy: number;
  connected: number;
}

/// What the owner and the operator see.
export interface MachineState {
  label: string;
  name: string;
  running: boolean;
  /// A snapshot to wake from.
  snapshot: boolean;
  /// Asleep past the 30 days Cloudflare keeps a snapshot: it lost its disk,
  /// and its next start is clean.
  disk_gone: boolean;
  /// Unix milliseconds of the last activity seen, or null before the first.
  last_active: number | null;
  /// Milliseconds the current task has run, as of the last check; the last
  /// task's while it sleeps.
  task_ms: number;
  /// Why it sleeps and will not wake by itself, or null.
  stopped: Limit | null;
  /// Minutes one task may run before the machine sleeps, or null for no
  /// limit (the month's allowance still applies).
  run_limit_minutes: number | null;
  /// Whether that is the plan's, because the owner has not chosen one.
  run_limit_default: boolean;
  /// The size its next start uses.
  size: Size;
  /// The size it runs at, or null while it sleeps.
  running_size: Size | null;
  /// The `arakun-server` release on its disk, as the machine last said, or
  /// null before it has.
  server_version: string | null;
  /// Why the last update at start failed, so it runs what its disk had; null
  /// when it did not.
  update_error: string | null;
  /// The last start the owner asked for that failed, until the next start;
  /// null when it did not.
  start_failed: StartFailed | null;
  /// A start from the image whose install result is not read yet: until it
  /// is, `update_error` does not say whether this start's install failed.
  installing: boolean;
  /// The last start, or null before the first.
  last_start: LastStart | null;
  /// When the copy of its files was saved (cloud_copy.ts), in Unix
  /// milliseconds, or null without one.
  copy_at: number | null;
  /// Whether it has the secrets the owner's keychain gives it (cloud_keychain.ts).
  keychain: KeychainState["state"];
}

/// What a machine may reach when its owner limits it (cloud_hosts.ts).
export interface AllowedHosts {
  /// The owner's list, or null when every host is allowed.
  hosts: string[] | null;
  /// Allowed with any list.
  always: string[];
}

/// A provider the machine has credentials for, never the credentials.
export interface ModelState {
  provider: Provider;
  /// Unix seconds when they were set.
  set_at: number;
}

/// The part of `ctx.container` the lifecycle uses, so tests can stand in for it.
export type Box = Pick<
  Container,
  "running" | "images" | "start" | "monitor" | "destroy" | "snapshotContainer" | "setInactivityTimeout" | "exec" | "getTcpPort" | "interceptOutboundHttp" | "interceptAllOutboundHttp" | "interceptOutboundHttps"
>;

/// Makes the handler a machine's github.com and api.github.com traffic goes to (cloud_github.ts).
export type GitHandler = (label: string) => Fetcher;

/// Makes the handler the rest of its web traffic goes to (cloud_egress.ts).
export type WebHandler = (m: MachineRecord) => Fetcher;

/// The part of the object's storage the lifecycle uses.
export type Store = Pick<DurableObjectStorage, "get" | "put" | "delete" | "deleteAll" | "getAlarm" | "setAlarm" | "deleteAlarm">;

/// The owner's run limit as stored: in an object, so no limit (null) is told
/// apart from never chosen (no entry).
interface StoredRunLimit {
  minutes: number | null;
}

/// Why a start was refused.
/// `no_github`: the owner has no GitHub account linked (see
/// access_requests.ts), which starting a machine needs. `too_often`: a
/// device's wake past the account's rate limit (cloud_meter.ts `countStart`).
export type Refused = "no_machine" | "not_allowed" | "no_github" | "no_container" | "too_often" | Limit;

/// Who wakes the machine: a device at its door, or its owner asking for it.
/// Only the owner starts a new task after the task cap.
export type Origin = "door" | "owner";

/// The account behind a machine, when it may run one.
export interface Owner {
  login: string;
  plan: string;
}

/// A new relay key for a machine: the PKCS#8 that ring, which `arakun-server`
/// uses, reads and writes, and the label it gives. ring takes its own layout
/// only, so the bytes are laid out here rather than exported as WebCrypto's
/// PKCS#8, which may add the curve parameters.
export async function newMachineKey(): Promise<{ identity: string; identityPublic: string; label: string }> {
  const pair = (await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const raw = new Uint8Array((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
  const jwk = (await crypto.subtle.exportKey("jwk", pair.privateKey)) as JsonWebKey;
  const d = fromB64url(jwk.d ?? "");
  if (!d || d.length !== 32 || raw.length !== 65) throw new Error("unexpected P-256 key");
  return { identity: b64url(ringPkcs8(d, raw)), identityPublic: b64url(raw), label: await labelOf(raw) };
}

/// ring's PKCS#8 v1 for a P-256 key: its fixed template around the private
/// scalar and the public point (ecPublicKey_p256_pkcs8_v1_template.der).
export function ringPkcs8(d: Uint8Array, publicRaw: Uint8Array): Uint8Array {
  const head = [
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce,
    0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02, 0x01, 0x01, 0x04, 0x20,
  ];
  const middle = [0xa1, 0x44, 0x03, 0x42, 0x00];
  return Uint8Array.from([...head, ...d, ...middle, ...publicRaw]);
}

/// One open turn in `arakun-server status --json`. Times are Unix seconds.
/// It holds nothing a session says: no text, tool titles or paths.
export interface TurnActivity {
  session: string;
  started: number | null;
  last_event: number | null;
  waiting_on_you: boolean;
  /// The ACP kind of the tool call that has run longest, and its start.
  tool: { kind: string; since: number } | null;
  /// CPU the agent's processes have used so far; it may go down when one ends.
  cpu_seconds: number | null;
}

/// What `arakun-server status --json` says.
export interface Activity {
  connected: number;
  turns: TurnActivity[];
}

/// What the object keeps of a turn from one check to the next.
export interface TurnMemory {
  cpu: number | null;
  /// When the turn last showed work, in milliseconds.
  workedAt: number;
}
export type Turns = Record<string, TurnMemory>;

/// Why the alarm puts a machine to sleep.
export type Asleep = "idle" | "stuck" | "waiting";

/// What the machine's relay says of its use (relay.ts `state`): when a frame
/// last passed between a device and the server, and how many connected
/// devices hold the machine awake by being there (app versions from before
/// `?wake=`).
export interface RelayUse {
  used_at: number | null;
  holding: number;
}

/// What the alarm does next, and what it keeps for the next check.
export interface Step {
  sleep: Asleep | null;
  lastActive: number;
  turns: Turns;
}

const isTime = (v: unknown): v is number | null => v === null || (typeof v === "number" && Number.isFinite(v));

/// `status --json`, or null when it does not read as one.
export function parseActivity(text: string): Activity | null {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof v !== "object" || v === null) return null;
  const { devices_connected: connected, turns } = v as Record<string, unknown>;
  if (!Number.isSafeInteger(connected) || !Array.isArray(turns)) return null;
  const ok = turns.every((t: Record<string, unknown> | null) => {
    if (typeof t !== "object" || t === null || typeof t.session !== "string" || typeof t.waiting_on_you !== "boolean") return false;
    if (!isTime(t.started) || !isTime(t.last_event) || !isTime(t.cpu_seconds)) return false;
    const tool = t.tool as Record<string, unknown> | null;
    return tool === null || (typeof tool === "object" && typeof tool.kind === "string" && isTime(tool.since) && tool.since !== null);
  });
  return ok ? { connected: connected as number, turns: turns as TurnActivity[] } : null;
}

/// What the alarm does with what the server says, and what it remembers of
/// each turn (`before`, from the last check).
///
/// A turn works while its agent sends events, or while a tool runs and the
/// agent's processes used IDLE_CPU_SECONDS since the last check (a build, the
/// tests). A turn seen for the first time works: there is nothing yet to
/// measure its CPU against. One waiting on you does not keep the machine up,
/// so it sleeps IDLE_MS after the rest went quiet. One that has not worked for
/// STUCK_MS is stuck, and the machine sleeps now. A connected device keeps it
/// up through all of these: someone is there to see it.
///
/// With the relay's `use`, a connection alone counts only for a device from
/// before `?wake=` (it cannot wake the machine when its person acts), and
/// use does: the machine sleeps GRACE_MS after the last frame passed or the
/// last wake. Without it (the relay did not answer), every connected device
/// counts and the idle time is IDLE_MS, as before.
export function judge(now: number, lastActive: number, activity: Activity, before: Turns, use: RelayUse | null = null): Step {
  const turns: Turns = {};
  if (use?.used_at != null) lastActive = Math.max(lastActive, use.used_at);
  let working = use ? use.holding > 0 : activity.connected > 0;
  let stuck = false;
  let waiting = false;
  for (const t of activity.turns) {
    const prev = before[t.session];
    let workedAt = Math.max(prev?.workedAt ?? now, (t.started ?? 0) * 1000, (t.last_event ?? 0) * 1000);
    if (t.tool && t.cpu_seconds !== null && prev?.cpu != null) {
      const used = t.cpu_seconds - prev.cpu;
      // Less than before: a process ended, which is work too.
      if (used >= IDLE_CPU_SECONDS || used < 0) workedAt = now;
    }
    // Its clock waits with it, so an answer does not find it stuck.
    if (t.waiting_on_you) workedAt = now;
    turns[t.session] = { cpu: t.cpu_seconds, workedAt };
    if (t.waiting_on_you) waiting = true;
    else if (now - workedAt < STUCK_MS) working = true;
    else stuck = true;
  }
  if (working) return { sleep: null, lastActive: now, turns };
  if (stuck) return { sleep: "stuck", lastActive, turns };
  if (waiting) return { sleep: now - lastActive >= IDLE_MS ? "waiting" : null, lastActive, turns };
  return { sleep: now - lastActive >= (use ? GRACE_MS : IDLE_MS) ? "idle" : null, lastActive, turns };
}

/// What the owner reads when the machine `name` slept for a turn. `saved`
/// says whether the snapshot went through: without one, a wake restores the
/// one before, so the files lose what changed since. The name comes first, so
/// an owner with several machines sees which one.
export function asleepText(why: "stuck" | "waiting", saved: boolean, name: string): string {
  const files = saved ? "Your files are saved." : "Your files could not be saved, so changes since it last slept are lost.";
  return why === "stuck"
    ? `${name} went to sleep: its agent looked stuck, with no progress for ${STUCK_MS / 60_000} minutes. ${files} Wake it and tell the agent to go on.`
    : `${name} went to sleep after a session waited ${IDLE_MS / 60_000} minutes on you. ${files} Wake it and tell the agent to go on.`;
}

/// The counts in `arakun-server status`, or null when it does not read as one.
export function parseStatus(text: string): ServerStatus | null {
  const sessions = /^sessions\s+\d+ \((\d+) working, \d+ waiting on you, (\d+) agents busy\)$/m.exec(text);
  const devices = /^devices\s+\d+ paired, (\d+) connected$/m.exec(text);
  if (!sessions || !devices) return null;
  return { working: Number(sessions[1]), agentsBusy: Number(sessions[2]), connected: Number(devices[1]) };
}

/// When the alarm comes next: at the usual check, or sooner when a limit
/// comes first, so the machine stops on time rather than up to a check late.
export function nextCheck(now: number, leftMs: number): number {
  return now + Math.max(MIN_CHECK_MS, Math.min(CHECK_MS, leftMs));
}

/// Whether the server is doing anything a person waits for: an agent turn, or
/// a device following along.
export function isActive(status: ServerStatus | null): boolean {
  return status !== null && (status.working > 0 || status.agentsBusy > 0 || status.connected > 0);
}

/// What the alarm does next: sleep, or check again. A server that does not
/// answer counts as idle, so a broken one still goes to sleep.
export function nextStep(now: number, lastActive: number, status: ServerStatus | null): { sleep: boolean; lastActive: number } {
  const last = isActive(status) ? now : lastActive;
  return { sleep: now - last >= IDLE_MS, lastActive: last };
}

/// What the label's relay says of the machine's use, or null when it does not
/// answer as one: the check then counts connections, as before.
export async function relayUse(env: Env, label: string): Promise<RelayUse | null> {
  try {
    const res = await env.RELAY.get(env.RELAY.idFromName(label)).fetch("https://relay/_state", { headers: { "x-arakun-label": label } });
    if (!res.ok) {
      await res.body?.cancel();
      return null;
    }
    const { used_at, holding } = (await res.json()) as Record<string, unknown>;
    const at = used_at === null || (typeof used_at === "number" && Number.isFinite(used_at));
    return at && Number.isSafeInteger(holding) ? { used_at: used_at as number | null, holding: holding as number } : null;
  } catch (e) {
    report("cloud machine: could not ask its relay what passed", e, { label });
    return null;
  }
}

/// Whether the account may run a cloud machine at all: it has the `cloud`
/// flag and is not blocked. Its login, for the server's sign-in file, and its
/// plan, for the hours; or null. The hours are cloud_meter.ts's.
export async function allowedOwner(env: Env, accountId: number): Promise<Owner | null> {
  const row = await env.DB.prepare(
    `SELECT u.login, u.plan FROM accounts u JOIN user_flags f ON f.account_id = u.id AND f.flag = ?2
     WHERE u.id = ?1 AND u.blocked_at IS NULL`,
  )
    .bind(accountId, CLOUD_FLAG)
    .first<{ login: string; plan: string | null }>();
  return row ? { login: row.login, plan: row.plan ?? "free" } : null;
}

/// Ends the machine's cloud session, so a token copied out of the container
/// stops working while the machine sleeps or after it is gone.
export async function endCloudSession(env: Env, label: string): Promise<void> {
  await env.DB.prepare("DELETE FROM sessions WHERE kind = 'cloud' AND machine_label = ?").bind(label).run();
}

/// The versions this Worker names for the machine's disk (machine/update),
/// each only when it has the shape it should: the machine puts them in a
/// download URL and an `npm install`.
export function updateVars(env: Env): Record<string, string> {
  const vars: Record<string, string> = {};
  if (env.CLOUD_SERVER_VERSION && SERVER_VERSION.test(env.CLOUD_SERVER_VERSION)) vars["ARAKUN_CLOUD_SERVER_VERSION"] = env.CLOUD_SERVER_VERSION;
  if (env.CLOUD_CLAUDE_ACP && ACP_PACKAGE.test(env.CLOUD_CLAUDE_ACP)) vars["ARAKUN_CLOUD_CLAUDE_ACP"] = env.CLOUD_CLAUDE_ACP;
  if (env.CLOUD_CODEX_ACP && ACP_PACKAGE.test(env.CLOUD_CODEX_ACP)) vars["ARAKUN_CLOUD_CODEX_ACP"] = env.CLOUD_CODEX_ACP;
  vars["ARAKUN_CLOUD_UPDATE_SECONDS"] = String(UPDATE_SECONDS);
  return vars;
}

/// The environment the container starts with: what the entrypoint
/// (machine/entrypoint.sh) needs to sign the server in and, on a start from
/// the image, its relay key, and the owner's model credentials when there are
/// any, and the versions its disk updates to. Makes a new cloud session, which ends the one before. Null when the
/// owner may not run a machine.
/// `known` is the owner the caller just read, so a start asks D1 once.
export async function startEnv(
  env: Env,
  m: MachineRecord,
  withIdentity: boolean,
  stored: Stored = {},
  known?: Owner,
  closed = false,
  keychain?: KeychainStore,
): Promise<Record<string, string> | null> {
  const owner = known ?? (await allowedOwner(env, m.githubId));
  if (owner === null) return null;
  const made = await newCloudSession(env, m.githubId, m.label, m.name);
  if (!made) return null;
  const vars: Record<string, string> = {
    ARAKUN_CLOUD_NAME: m.name,
    ARAKUN_CLOUD_BASE: m.base,
    ARAKUN_CLOUD_SESSION: made.session,
    ARAKUN_CLOUD_SESSION_ID: made.session_id,
    // The account ID, under the name the image reads: it writes it as the
    // login's `github_id`, the name clients still use for the account ID.
    ARAKUN_CLOUD_GITHUB_ID: String(m.githubId),
    ARAKUN_CLOUD_LOGIN: owner.login,
    ...(await modelVars(env, m.label, stored, closed, closed ? keychainVars(keychain) : {})),
    ...updateVars(env),
  };
  if (withIdentity) {
    vars["ARAKUN_CLOUD_IDENTITY"] = m.identity;
    vars["ARAKUN_CLOUD_IDENTITY_PUBLIC"] = m.identityPublic;
  }
  return vars;
}

/// The machine's lifecycle over its storage and its container. The object
/// below is a thin shell around it; tests drive it with a stand-in container.
export class MachineLife {
  /// Wakes that arrive while one start runs wait for it.
  private starting: Promise<"running" | Refused> | null = null;
  /// The sleep under way: a second sleep shares it, and a wake waits for it.
  private sleeping: Promise<boolean> | null = null;
  /// Stops the save of a copy that runs.
  private copying: AbortController | null = null;
  /// Work on the checkpoints, one at a time.
  private queue: Promise<unknown> = Promise.resolve();
  /// The checkpoint work that a sleep waits for: it reads the disk, or
  /// removes copies while a sleep could save one.
  private holding: { done: Promise<unknown>; stop: AbortController } | null = null;
  /// The restore under way, which a wake waits for.
  private restoring: Promise<unknown> | null = null;
  /// Set while `remove` runs: no container may start any more, and one that
  /// stops is no error.
  private removing = false;
  private readonly previews: Previews;
  /// The GitHub tokens of this start, never on disk.
  private readonly tokens = new TokenCache();
  /// The repository the last API request named, and when: a change that
  /// names none is for it (cloud_github.ts).
  private recentRepo: (RepoName & { at: number }) | null = null;
  /// The keychain's values while the machine runs, with what they were opened
  /// from. Read from the disk again after the object was evicted.
  private opened: { sealed: string; values: Record<string, string> } | null = null;

  constructor(
    private readonly storage: Store,
    private readonly box: Box | undefined,
    private readonly env: Env,
    private readonly git?: GitHandler,
    private readonly copies?: Copies,
    private readonly web?: WebHandler,
  ) {
    this.previews = new Previews(storage, env);
  }

  async record(): Promise<MachineRecord | null> {
    return (await this.storage.get<MachineRecord>("machine")) ?? null;
  }

  async create(m: MachineRecord, fork?: Fork): Promise<void> {
    if (await this.record()) throw new Error(`machine ${m.label} exists`);
    await this.storage.put("machine", m);
    if (!fork) return;
    await this.storage.put("fork", fork);
    if (fork.hosts) await this.storage.put("only_hosts", fork.hosts);
    await this.storage.put("size", fork.size);
  }

  async state(): Promise<MachineState | null> {
    const m = await this.record();
    if (!m) return null;
    const [snap, gone, last, task, chosen, owner, server, failed, first, start, copy, keychain, size, runningSize] = await Promise.all([
      this.storage.get<Snap>("snap"),
      this.storage.get<number>("disk_gone"),
      this.storage.get<number>("last_active"),
      this.storage.get<number>("task_ms"),
      this.runLimit(),
      allowedOwner(this.env, m.githubId),
      this.storage.get<ServerRecord>("server"),
      this.storage.get<StartFailed>("start_failed"),
      this.storage.get<number>("first_start"),
      this.storage.get<LastStart>("last_start"),
      this.storage.get<Copy>("copy"),
      this.keychain(),
      this.size(),
      this.runningSize(),
    ]);
    const running = this.box?.running ?? false;
    const disk = snap !== undefined && !diskGone(snap.at, Date.now());
    const runLimit = chosen !== undefined ? chosen : (await planFor(this.env.CONFIG, owner?.plan ?? "free")).cloudTaskMinutes;
    return {
      label: m.label,
      name: m.name,
      running,
      snapshot: disk,
      disk_gone: !running && !disk && (snap !== undefined || gone !== undefined),
      last_active: last ?? null,
      task_ms: task ?? 0,
      stopped: running ? null : await this.stoppedBy(m, owner),
      run_limit_minutes: runLimit,
      run_limit_default: chosen === undefined,
      size,
      running_size: running ? runningSize : null,
      server_version: server?.version ?? null,
      update_error: server?.error ?? null,
      start_failed: failed ?? null,
      installing: running && first !== undefined,
      last_start: start ?? null,
      copy_at: copy?.at ?? null,
      keychain: keychain?.state ?? "locked",
    };
  }

  /// Why a sleeping machine will not wake by itself: a limit of the account,
  /// read now so a lifted one shows at once, or the task cap it stopped at.
  private async stoppedBy(m: MachineRecord, owner: Owner | null): Promise<Limit | null> {
    if (!owner) return null;
    const limit = limitOf(await this.budget(m, owner.plan, Date.now()), 0);
    if (limit) return limit;
    return (await this.storage.get<number>("task_capped")) !== undefined ? "task_cap" : null;
  }

  /// The owner's run limit, or undefined while they have not chosen one.
  private async runLimit(): Promise<RunLimit> {
    return (await this.storage.get<StoredRunLimit>("run_limit"))?.minutes;
  }

  /// The account's budget with this machine's run limit.
  private async budget(m: MachineRecord, plan: string, now: number): Promise<Budget> {
    return budgetOf(this.env, m.githubId, plan, now, await this.runLimit());
  }

  /// Keeps the owner's run limit, in minutes or null for none, and returns
  /// the state. On a running machine it counts for the task that runs: the
  /// alarm comes sooner if the new limit is nearer, and stops it at the next
  /// check if the task already ran that long. Null without a machine.
  async setRunLimit(minutes: number | null): Promise<MachineState | null> {
    const m = await this.record();
    if (!m) return null;
    await this.storage.put("run_limit", { minutes } satisfies StoredRunLimit);
    const owner = this.box?.running ? await allowedOwner(this.env, m.githubId) : null;
    const at = await this.storage.get<number>("metered_at");
    if (owner && at !== undefined) {
      const now = Date.now();
      const task = ((await this.storage.get<number>("task_ms")) ?? 0) + Math.max(0, now - at);
      const next = nextCheck(now, msLeft(await this.budget(m, owner.plan, now), task));
      const alarm = await this.storage.getAlarm();
      if (alarm === null || next < alarm) await this.storage.setAlarm(next);
    }
    return this.state();
  }

  private async size(): Promise<Size> {
    return (await this.storage.get<Size>("size")) ?? DEFAULT_SIZE;
  }

  /// The size of the last start.
  private async runningSize(): Promise<Size> {
    return (await this.storage.get<Size>("running_size")) ?? DEFAULT_SIZE;
  }

  /// Keeps the size for the next start and returns the state. A machine that
  /// runs goes on as it is: an agent may be working. Null without a machine.
  async setSize(size: Size): Promise<MachineState | null> {
    if (!(await this.record())) return null;
    await this.storage.put("size", size);
    return this.state();
  }

  /// The size for a start, written down before it: the rate goes to the
  /// machine's row, where the account's other machines count it (`msLeft`).
  private async takeSize(m: MachineRecord): Promise<Size> {
    const [size, before] = await Promise.all([this.size(), this.runningSize()]);
    if (size !== before) {
      await this.env.DB.prepare("UPDATE cloud_machines SET rate = ?1 WHERE label = ?2").bind(SIZES[size].rate, m.label).run();
      await this.storage.put("running_size", size);
    }
    return size;
  }

  /// The sentence for a wake refused at a limit, with this machine's run limit.
  async limitText(limit: Limit): Promise<string> {
    const m = await this.record();
    const owner = m ? await allowedOwner(this.env, m.githubId) : null;
    const b = m ? await this.budget(m, owner?.plan ?? "free", Date.now()) : await budgetOf(this.env, 0, "free", Date.now());
    return limitText(limit, b, m?.name);
  }

  /// Starts the machine if it sleeps, and counts as activity either way.
  async wake(origin: Origin = "door"): Promise<"running" | Refused> {
    await this.storage.put("last_active", Date.now());
    // A wake during a sleep waits for the container to stop, then starts it
    // from the snapshot just taken; "running" now would be stopped under it.
    // One during a restore starts from the checkpoint, and lets the sleep save
    // the files the restore keeps.
    while (this.sleeping || this.restoring) {
      if (!this.restoring) this.copying?.abort(new Error("woken"));
      await (this.restoring ?? this.sleeping)!.catch(() => undefined);
    }
    if (this.removing) return "no_machine";
    if (this.box?.running) return "running";
    this.starting ??= this.boot(origin)
      .then(
        async (woke) => {
          // The make route does not wait for its start, so a refusal the owner
          // asked for is kept for the list to show. A device's is not theirs.
          if (woke !== "running" && origin === "owner") await this.failed("start", woke);
          return woke;
        },
        async (e: unknown) => {
          if (this.removing) return "no_machine" as const;
          if (!(await this.storage.get<StartFailed>("start_failed"))) await this.failed("start", "error");
          throw e;
        },
      )
      .finally(() => (this.starting = null));
    return this.starting;
  }

  /// Keeps where a start stopped, for `state()`.
  private async failed(step: StartFailed["step"], reason: string): Promise<void> {
    await this.storage.put("start_failed", { step, reason, at: Date.now() } satisfies StartFailed);
  }

  private async boot(origin: Origin): Promise<"running" | Refused> {
    const m = await this.record();
    if (!m) return "no_machine";
    // The account's limits before the container, so a refusal says why.
    // Read at once, then judged in this order.
    const [owner, github, capped] = await Promise.all([
      allowedOwner(this.env, m.githubId),
      hasGitHub(this.env, m.githubId),
      this.storage.get<number>("task_capped"),
    ]);
    if (!owner) return "not_allowed";
    if (!github) return "no_github";
    if (origin === "door" && capped !== undefined) return "task_cap";
    const { instance } = SIZES[await this.takeSize(m)];
    // A new task: its clock starts at zero.
    const budget = await this.budget(m, owner.plan, Date.now());
    const limit = limitOf(budget, 0);
    if (limit) return limit;
    const box = this.box;
    if (!box) return "no_container";
    if (box.running) return "running";
    const image = box.images[IMAGE];
    if (!image) return "no_container";
    // A device's start counts on the account's rate limit, so a stop and a
    // knock in a loop cannot start it over and over. The owner's wake route
    // counts its own; a limit that cannot be asked lets the device in.
    if (origin === "door" && (await countStart(this.env, m.githubId)) === false) return "too_often";
    await this.storage.delete(["task_capped", "start_failed", "first_start"]);
    let snap = await this.storage.get<Snap>("snap");
    if (snap && diskGone(snap.at, Date.now())) {
      await this.storage.delete("snap");
      await this.disk(m, null);
      snap = undefined;
    }
    const stored = await this.stored();
    if (snap && snap.image === image) {
      const closed = trustsStore((await this.storage.get<ServerRecord>("server"))?.version);
      const vars = await startEnv(this.env, m, false, stored, owner, this.shut(closed), await this.keychainStore());
      if (!vars) return "not_allowed";
      if (snap.signin) vars[SIGNIN_VAR] = snap.signin;
      try {
        await this.intercept(box, m, closed);
        const t0 = await this.timeStart(true);
        if (this.removing) return "no_machine";
        box.start({ containerSnapshot: { id: snap.id }, instance, ...this.network(closed, false), env: vars });
        await this.started(box, m, image, t0, msLeft(budget, 0), closed);
        // The restore starts Cloudflare's 30 days again; t0 is before it.
        await this.storage.put("snap", { ...snap, at: t0 } satisfies Snap);
        await this.disk(m, t0);
        // Now, so a disk without the key shows as locked before an agent needs it.
        if (await this.keychainStore()) await this.keychainValues("").catch((e) => report("cloud machine: could not open its keychain", e, { label: m.label }));
        return "running";
      } catch (e) {
        if (this.removing) throw e;
        // Expired (30 days without a restore) or broken: start clean, with
        // the key, so the machine keeps its label.
        report("cloud machine: snapshot did not restore", e, { label: m.label, snapshot: snap.id });
        await this.storage.delete("snap");
        await this.disk(m, null);
        if (box.running) await box.destroy("snapshot restore failed");
      }
    }
    // An empty disk does not have the key to the secrets it was given.
    await this.lose();
    // It gets the server the Worker names.
    const closed = trustsStore(this.env.CLOUD_SERVER_VERSION);
    const vars = await startEnv(this.env, m, true, stored, owner, this.shut(closed));
    if (!vars) return "not_allowed";
    const fork = this.copies && (await this.storage.get<Fork>("fork"));
    if (fork) {
      await this.copies!.adopt(fork.label, m.label, fork.copy);
      await this.storage.put("copy", fork.copy);
      await this.storage.delete("fork");
    }
    await this.intercept(box, m, closed);
    // A new disk: what the update said about the one before is not about it.
    await this.storage.delete("server");
    const t0 = await this.timeStart(false);
    const copy = this.copies && (await this.storage.get<Copy>("copy"));
    if (this.removing) return "no_machine";
    box.start({ image, instance, ...this.network(closed, copy !== undefined), env: vars });
    try {
      await this.started(box, m, image, t0, msLeft(budget, 0), closed);
      if (copy) await this.putBack(box, m, copy);
    } catch (e) {
      // Half started is worse than stopped: the next wake tries again.
      await this.failed("start", "not_up");
      await endCloudSession(this.env, m.label);
      if (box.running) await box.destroy("start failed");
      throw e;
    }
    // An empty disk waits for the install before the server starts: check on
    // it soon, while the owner watches.
    await this.storage.put("first_start", copy ? Date.now() : t0);
    await this.storage.setAlarm(Math.min(nextCheck(Date.now(), msLeft(budget, 0)), Date.now() + FIRST_START_CHECK_MS));
    return "running";
  }

  /// Puts the copy back on a start from the image, and lets the server run.
  /// A failure fails the start, so the next wake tries again and no sleep
  /// saves an empty disk over the copy. One that trying again cannot help, or
  /// the last of RESTORE_TRIES, starts clean: the copy is set aside, where no
  /// save replaces it, and the owner is told.
  private async putBack(box: Box, m: MachineRecord, copy: Copy): Promise<void> {
    try {
      await this.copies!.restore(box, m.label, copy, AbortSignal.timeout(RESTORE_MS));
      await this.storage.delete("restore_tries");
    } catch (e) {
      if (this.removing) throw e;
      const tries = ((await this.storage.get<number>("restore_tries")) ?? 0) + 1;
      report("cloud machine: could not put its copy back", e, { label: m.label, tries });
      if (!lost(e) && tries < RESTORE_TRIES) {
        await this.storage.put("restore_tries", tries);
        throw e;
      }
      await this.storage.put("copy_aside", copy);
      await this.storage.delete(["copy", "restore_tries"]);
      try {
        await addNotice(this.env, m.githubId, `${m.name} started without its files: they could not be put back. Send us feedback from the app before you delete it, and we look into it.`);
      } catch (e) {
        report("cloud machine: could not tell the owner its files are missing", e, { label: m.label });
      }
    }
    await release(box);
  }

  /// Saves the files to R2, in place of the copy before. Never throws: the
  /// snapshot comes next either way, and the copy before stays.
  private async copy(box: Box, m: MachineRecord): Promise<void> {
    if (!this.copies) return;
    const stop = new AbortController();
    this.copying = stop;
    const late = setTimeout(() => stop.abort(new Error("the copy took too long")), COPY_MS);
    try {
      const copy = await this.copies.save(box, m.label, stop.signal);
      await this.storage.put("copy", copy);
      await this.tidy(m);
      const size = Object.values(copy.folders).reduce((n, f) => n + f.size, 0);
      log.info("cloud machine: saved a copy", { label: m.label, size, ms: Date.now() - copy.at });
    } catch (e) {
      if (stop.signal.aborted) log.info("cloud machine: gave up a copy", { label: m.label, reason: String(stop.signal.reason) });
      else report("cloud machine: could not save a copy", e, { label: m.label });
    } finally {
      clearTimeout(late);
      this.copying = null;
    }
  }

  /// Removes every copy that nothing needs any more.
  private async tidy(m: MachineRecord): Promise<void> {
    const [copy, aside, points] = await Promise.all([this.storage.get<Copy>("copy"), this.storage.get<Copy>("copy_aside"), this.points()]);
    await this.copies!.sweep(m.label, [copy, aside, ...points.map((p) => p.copy)].filter((c) => c !== undefined));
  }

  private async points(): Promise<Checkpoint[]> {
    return (await this.storage.get<Checkpoint[]>("checkpoints")) ?? [];
  }

  async checkpoints(): Promise<CheckpointList | null> {
    const m = await this.record();
    if (!m) return null;
    return { checkpoints: (await this.points()).map(stateOf), max: await this.maxCheckpoints(m) };
  }

  private async maxCheckpoints(m: MachineRecord): Promise<number> {
    const owner = await allowedOwner(this.env, m.githubId);
    return (await planFor(this.env.CONFIG, owner?.plan ?? "free")).cloudCheckpoints;
  }

  /// Keeps the files as they are now under a name.
  checkpoint(name: string): Promise<CheckpointState | CheckpointRefused> {
    return this.alone((signal) => this.keep(name, signal));
  }

  private async keep(name: string, signal: AbortSignal): Promise<CheckpointState | CheckpointRefused> {
    const m = await this.record();
    if (!m) return "none";
    if (!this.copies) return "not_set_up";
    if ((await this.points()).filter((p) => p.name !== null).length >= (await this.maxCheckpoints(m))) return "full";
    const box = this.box;
    let copy: Copy;
    if (box?.running) {
      const busy = await this.busy(box);
      if (busy) return busy;
      try {
        copy = await this.copies.save(box, m.label, AbortSignal.any([signal, AbortSignal.timeout(COPY_MS)]));
      } catch (e) {
        report("cloud machine: could not save a checkpoint", e, { label: m.label });
        return "failed";
      }
      // Removed while it saved: nothing may be written any more.
      if (!(await this.record())) return "none";
    } else {
      const now = await this.files();
      if (typeof now === "string") return now;
      copy = now;
    }
    const point: Checkpoint = { id: crypto.randomUUID(), name, copy };
    await this.storage.put("checkpoints", [...(await this.points()), point]);
    return stateOf(point);
  }

  /// Why the disk cannot be copied now, or null. A server that does not
  /// answer is running no agent.
  private async busy(box: Box): Promise<"working" | "starting" | null> {
    if ((await this.storage.get<number>("first_start")) !== undefined) return "starting";
    const read = await this.status(box);
    if (read === null) return null;
    const working = "turns" in read ? read.turns.some((t) => !t.waiting_on_you) : read.working > 0 || read.agentsBusy > 0;
    return working ? "working" : null;
  }

  /// The copy that has the files of a machine that sleeps.
  private async files(): Promise<Copy | "no_files" | "not_saved"> {
    const [copy, snap, start] = await Promise.all([this.storage.get<Copy>("copy"), this.storage.get<Snap>("snap"), this.storage.get<LastStart>("last_start")]);
    if (snap && !diskGone(snap.at, Date.now()) && !(copy && start && copy.at >= start.at)) return "not_saved";
    return copy ?? "no_files";
  }

  removeCheckpoint(id: string): Promise<boolean> {
    return this.alone(async () => {
      const m = await this.record();
      const points = await this.points();
      if (!m || !points.some((p) => p.id === id)) return false;
      await this.storage.put("checkpoints", points.filter((p) => p.id !== id));
      try {
        await this.tidy(m);
      } catch (e) {
        // The next sleep removes it.
        report("cloud machine: could not remove a checkpoint's files", e, { label: m.label });
      }
      return true;
    });
  }

  /// Puts the machine to sleep and makes its next start one from the image
  /// with the checkpoint's files. The files it had are kept as the checkpoint
  /// without a name, in place of the one of the restore before.
  restore(id: string): Promise<MachineState | CheckpointRefused> {
    return this.queued(() => {
      const run = this.goBack(id);
      this.restoring = run;
      return run.finally(() => (this.restoring = null));
    });
  }

  private async goBack(id: string): Promise<MachineState | CheckpointRefused> {
    const m = await this.record();
    if (!m) return "none";
    if (!this.copies) return "not_set_up";
    const target = (await this.points()).find((p) => p.id === id);
    if (!target) return "not_found";
    if (this.box?.running) {
      const busy = await this.busy(this.box);
      if (busy) return busy;
      await this.sleep("restore");
    }
    const now = await this.files();
    if (now === "not_saved") return now;
    // Removed while it went to sleep.
    if (!(await this.record())) return "none";
    const named = (await this.points()).filter((p) => p.name !== null);
    const before: Checkpoint[] = now === "no_files" ? [] : [{ id: crypto.randomUUID(), name: null, copy: now }];
    await Promise.all([
      this.storage.put({ checkpoints: [...named, ...before], copy: target.copy }),
      this.storage.delete(["snap", "disk_gone", "restore_tries"]),
      // The next disk is a new one, without the key to the secrets.
      this.lose(),
    ]);
    await this.disk(m, null);
    return (await this.state())!;
  }

  /// What a machine made from a checkpoint needs of this one.
  async forkOf(id: string): Promise<Fork | null> {
    const m = await this.record();
    const point = (await this.points()).find((p) => p.id === id);
    return m && point
      ? { label: m.label, copy: point.copy, hosts: (await this.storage.get<string[]>("only_hosts")) ?? null, size: await this.size() }
      : null;
  }

  /// Runs after the checkpoint work before it, and after a start or a sleep.
  private queued<T>(work: () => Promise<T>): Promise<T> {
    const run = this.queue.then(async () => {
      while (this.sleeping || this.starting) await (this.sleeping ?? this.starting)!.catch(() => undefined);
      return work();
    });
    this.queue = run.catch(() => undefined);
    return run;
  }

  /// The same, and a sleep waits for it.
  private alone<T>(work: (signal: AbortSignal) => Promise<T>): Promise<T> {
    return this.queued(() => {
      const stop = new AbortController();
      const run = work(stop.signal);
      this.holding = { done: run, stop };
      return run.finally(() => (this.holding = null));
    });
  }

  /// Hands the container's github.com and api.github.com traffic to the
  /// GitHub handler. An intercept lasts until the container stops, so each
  /// start needs its own, and it comes before the start so the entrypoint
  /// finds the CA to trust. Without a GitHub App, GitHub is reached as from
  /// any computer.
  /// With the network closed, the rest of its HTTPS goes to the web handler;
  /// its HTTP does once it runs (`started`). A host named before `*` keeps its
  /// own handler.
  private async intercept(box: Box, m: MachineRecord, closed: boolean): Promise<void> {
    this.tokens.clear();
    this.recentRepo = null;
    if (this.git && appConfigured(this.env)) {
      const handler = this.git(m.label);
      await box.interceptOutboundHttps(GITHUB_HOST, handler);
      await box.interceptOutboundHttps(API_HOST, handler);
    }
    if (closed && this.web) await box.interceptOutboundHttps("*", this.web(m));
    // Before the start, so a key set while it starts does not go in.
    await this.storage.put("closed", this.shut(closed));
  }

  private shut(closed: boolean): boolean {
    return closed && this.web !== undefined;
  }

  /// The part of a start that says what the machine can reach.
  private network(closed: boolean, held: boolean): { enableInternet: boolean; entrypoint: string[] } {
    const shut = this.shut(closed);
    return { enableInternet: !shut, entrypoint: startCommand(shut, held) };
  }

  /// A token for an API request about `target`, or, when it names none, about
  /// the repository the last one named within RECENT_REPO_MS.
  async apiAccess(target: RepoName | null, write: boolean, nowMs = Date.now()): Promise<Access> {
    let repo: RepoName;
    if (target) {
      repo = target;
      this.recentRepo = { owner: target.owner, repo: target.repo, at: nowMs };
    } else if (this.recentRepo && nowMs - this.recentRepo.at <= RECENT_REPO_MS) {
      repo = this.recentRepo;
    } else {
      return { refused: NO_RECENT_REPO };
    }
    return this.gitAccess({ owner: repo.owner, repo: repo.repo, push: write, api: true });
  }

  /// A token for git to reach one repository, from the cache while it has
  /// time left, or why there is none. Only for a machine whose owner may run
  /// one, and only with the owner's GitHub account's own access.
  async gitAccess(req: GitRequest): Promise<Access> {
    const m = await this.record();
    if (!m) return { refused: "Arakun Cloud: this machine is gone.\n" };
    if (!appConfigured(this.env)) return { refused: "Arakun Cloud has no GitHub App here.\n" };
    if (!(await allowedOwner(this.env, m.githubId))) return { refused: "Arakun Cloud: this account may not run a cloud machine.\n" };
    const cached = this.tokens.get(req);
    if (cached) return cached;
    const user = await githubUserOf(this.env, m.githubId);
    const access: Access =
      user === null
        ? {
            refused: `Arakun Cloud: sign in to Arakun with GitHub to give this machine access to ${req.owner}/${req.repo}, then install the app: ${installUrl(this.env)}\n`,
            anonymous: !req.push,
          }
        : await mintToken(this.env, user, req);
    if ("token" in access) this.tokens.put(req, access.token, access.expiresAt);
    else if (access.anonymous) this.tokens.putAnonymous(req, access.refused);
    return access;
  }

  /// Forgets a token GitHub answered 401 to, so the next request gets a new one.
  dropToken(token: string): void {
    this.tokens.drop(token);
  }

  /// After `start()`: `exec` waits for the container to be up, and throws if
  /// it never comes. The server dials the relay by itself; nothing waits for it.
  /// The clock runs from `t0`, when it was started; a start that failed is
  /// not counted.
  private async started(box: Box, m: MachineRecord, image: string, t0: number, leftMs: number, closed: boolean): Promise<void> {
    box.monitor().catch((e) => {
      if (!this.removing) report("cloud machine container exited", e);
    });
    await (await box.exec(["true"], { stdout: "ignore", stderr: "ignore" })).exitCode;
    const up = Date.now() - t0;
    if (closed && this.web) {
      await this.copies?.route(box, m.label);
      await box.interceptAllOutboundHttp(this.web(m));
    }
    // Read again: the server may have dialed while the command waited.
    const start = await this.storage.get<LastStart>("last_start");
    if (start?.at === t0) await this.storage.put("last_start", { ...start, up_ms: up } satisfies LastStart);
    await box.setInactivityTimeout(BACKSTOP_MS);
    await this.storage.put({ image, metered_at: t0, task_ms: 0 });
    await this.storage.delete("disk_gone");
    await this.storage.setAlarm(nextCheck(Date.now(), leftMs));
  }

  /// Keeps a new start's record before the container is asked for, so a
  /// server that dials before the start is over finds it. Returns its time.
  private async timeStart(restored: boolean): Promise<number> {
    const at = Date.now();
    await this.storage.put("last_start", { at, restored, up_ms: null, dialed_ms: null } satisfies LastStart);
    return at;
  }

  /// The machine's server came to the relay's door (machines.ts): the first
  /// time after a start is how long a device waited for it. It dials again
  /// after every lost connection, which changes nothing.
  async dialed(): Promise<void> {
    const start = await this.storage.get<LastStart>("last_start");
    if (!start || start.dialed_ms !== null) return;
    const done: LastStart = { ...start, dialed_ms: Date.now() - start.at };
    await this.storage.put("last_start", done);
    const m = await this.record();
    log.info("cloud machine: started", { label: m?.label, ...done });
  }

  /// Adds the time since the last count to the account's month, times the rate
  /// of the size it runs at, and to the task in real time. Returns the task's
  /// time so far. The mark moves before the D1 write, so a check and a sleep at
  /// once cannot both count the same time; a failed write loses that time
  /// rather than counting it twice.
  private async meter(m: MachineRecord, now: number): Promise<number> {
    const [at, task] = await Promise.all([this.storage.get<number>("metered_at"), this.storage.get<number>("task_ms")]);
    if (at === undefined || now <= at) return task ?? 0;
    const total = (task ?? 0) + (now - at);
    await this.storage.put({ metered_at: now, task_ms: total });
    await addAwake(this.env, m.githubId, at, now, SIZES[await this.runningSize()].rate);
    return total;
  }

  /// The alarm: keep it up while it works or someone watches, else sleep.
  async check(): Promise<void> {
    const box = this.box;
    const m = await this.record();
    if (!m) return;
    // Stopped without a sleep (a crash, or the backstop): its session goes
    // too, and its clock stops at the last check, as when it stopped is unknown.
    if (!box?.running) {
      // Up, then gone before its first start was over: the install, or the
      // server it would start, failed.
      if ((await this.storage.get<number>("first_start")) !== undefined) await this.failed("install", "exited");
      await endCloudSession(this.env, m.label);
      await this.storage.delete(["metered_at", "turns", "first_start"]);
      return;
    }
    // A flag taken away or a block stops the machine at the next check.
    const owner = await allowedOwner(this.env, m.githubId);
    if (owner === null) {
      await this.sleep("access ended");
      return;
    }
    const now = Date.now();
    const task = await this.meter(m, now);
    const budget = await this.budget(m, owner.plan, now);
    const limit = limitOf(budget, task);
    if (limit) {
      await this.stop(limit, budget);
      return;
    }
    const last = (await this.storage.get<number>("last_active")) ?? 0;
    const read = await this.status(box);
    const first = await this.storage.get<number>("first_start");
    if (first !== undefined) {
      // The entrypoint starts the server after the install, so until it
      // answers, the update's status is the one it writes as it begins.
      if (read === null && now - first < FIRST_START_MS) {
        await box.setInactivityTimeout(BACKSTOP_MS);
        await this.storage.setAlarm(Math.min(nextCheck(now, msLeft(budget, task)), now + FIRST_START_CHECK_MS));
        return;
      }
      await this.storage.delete("first_start");
    }
    await this.readUpdate(box);
    let step: Step;
    if (read !== null && "turns" in read) {
      step = judge(now, last, read, (await this.storage.get<Turns>("turns")) ?? {}, await relayUse(this.env, m.label));
    } else {
      // An image from before `status --json`: counts only.
      const old = nextStep(now, last, read);
      step = { sleep: old.sleep ? "idle" : null, lastActive: old.lastActive, turns: {} };
    }
    if (step.sleep) {
      const saved = await this.sleep(step.sleep);
      if (step.sleep !== "idle") {
        try {
          await addNotice(this.env, m.githubId, asleepText(step.sleep, saved, m.name));
        } catch (e) {
          report("cloud machine: could not tell the owner it slept", e, { label: m.label, reason: step.sleep });
        }
      }
      return;
    }
    await this.tellLost(m, now);
    // A failed read says nothing about the turns: keep their clocks.
    if (read !== null && "turns" in read) await this.storage.put("turns", step.turns);
    await this.storage.put("last_active", step.lastActive);
    await box.setInactivityTimeout(BACKSTOP_MS);
    await this.storage.setAlarm(nextCheck(now, msLeft(budget, task)));
  }

  /// Sleeps the machine at a limit and says why. After the task cap only the
  /// owner wakes it again (see `Origin`). The budget is the one that met the
  /// limit, for the notice; without one it is read here.
  async stop(limit: Limit, budget?: Budget): Promise<void> {
    const m = await this.record();
    if (!m) return;
    if (limit === "task_cap") await this.storage.put("task_capped", Date.now());
    const wasRunning = this.box?.running ?? false;
    await this.sleep(limit);
    if (!wasRunning) return;
    try {
      const owner = await allowedOwner(this.env, m.githubId);
      const b = budget ?? (owner ? await this.budget(m, owner.plan, Date.now()) : null);
      if (b) await noticeStop(this.env, m.githubId, limit, b, m.name);
    } catch (e) {
      report("cloud machine: could not tell the owner it stopped", e, { label: m.label, limit });
    }
  }

  /// What the server says it is doing: its turns, or only its counts on an
  /// image from before `status --json`; null when it does not answer.
  private async status(box: Box): Promise<Activity | ServerStatus | null> {
    const run = async (args: string[]): Promise<string | null> => {
      try {
        const proc = await box.exec(["/usr/local/bin/arakun-server", "status", ...args], {
          user: SERVER_USER,
          env: { HOME: `/home/${SERVER_USER}`, ARAKUN_SERVER_DIR: SERVER_DIR },
          stderr: "ignore",
          signal: AbortSignal.timeout(STATUS_TIMEOUT_MS),
        });
        const out = await proc.output();
        return out.exitCode === 0 ? new TextDecoder().decode(out.stdout) : null;
      } catch {
        return null;
      }
    };
    const json = await run(["--json"]);
    const activity = json === null ? null : parseActivity(json);
    if (activity) return activity;
    const text = await run([]);
    return text === null ? null : parseStatus(text);
  }

  /// Keeps what machine/update says the disk runs, for the owner and the
  /// operator; a status that is missing or does not read changes nothing.
  private async readUpdate(box: Box): Promise<void> {
    try {
      const proc = await box.exec(["cat", UPDATE_STATUS], { stderr: "ignore", signal: AbortSignal.timeout(STATUS_TIMEOUT_MS) });
      // A missing file prints nothing, which does not read as a status.
      const out = await proc.output();
      const update = parseUpdate(new TextDecoder().decode(out.stdout));
      if (update) await this.storage.put("server", { ...update, at: Date.now() } satisfies ServerRecord);
    } catch (e) {
      report("cloud machine: could not read the update status", e);
    }
  }

  private async stored(): Promise<Stored> {
    return (await this.storage.get<Stored>("model")) ?? {};
  }

  /// The providers the machine has credentials for, in a fixed order.
  async model(): Promise<ModelState[]> {
    const stored = await this.stored();
    return PROVIDERS.flatMap((provider) => (stored[provider] ? [{ provider, set_at: stored[provider].at }] : []));
  }

  /// Keeps the owner's credentials for a provider, sealed, in place of the
  /// ones it replaces, and gives them to a running machine. Null without a
  /// machine. `applied` is false when the machine runs and did not take them:
  /// they are kept, and its next start has them.
  async setModel(provider: Provider, model: Model): Promise<{ model: ModelState[]; applied: boolean } | null> {
    const m = await this.record();
    if (!m) return null;
    const stored = await this.stored();
    for (const other of replacedBy(provider)) delete stored[other];
    stored[provider] = { sealed: await seal(this.env, m.label, provider, model), at: now() };
    await this.storage.put("model", stored);
    return { model: await this.model(), applied: await this.apply(m, stored) };
  }

  /// Forgets a provider's credentials, on a running machine too.
  async clearModel(provider: Provider): Promise<{ model: ModelState[]; applied: boolean } | null> {
    const m = await this.record();
    if (!m) return null;
    const stored = await this.stored();
    delete stored[provider];
    await this.storage.put("model", stored);
    return { model: await this.model(), applied: await this.apply(m, stored) };
  }

  /// A ticket for a preview (cloud_preview.ts), or null without a machine.
  async previewTicket(port: number, session: string): Promise<string | null> {
    return (await this.record()) ? this.previews.ticket(port, session) : null;
  }

  /// A request to a preview's host. Opening one or using it is use, so the
  /// machine stays up; a page left open that asks for nothing is not.
  async preview(request: Request, port: number): Promise<Response> {
    const m = await this.record();
    if (!m) return closed();
    const url = new URL(request.url);
    if (url.pathname === OPEN_PATH) {
      const secret = await this.previews.trade(url.searchParams.get("ticket") ?? "", port, m.githubId);
      return secret ? opened(secret) : closed();
    }
    if (!(await this.previews.allows(cookie(request, PREVIEW_COOKIE) ?? "", port, m.githubId))) return closed();
    const box = this.box;
    if (!box?.running) return asleep();
    const at = Date.now();
    if (((await this.storage.get<number>("last_active")) ?? 0) < at - PREVIEW_USE_MS) await this.storage.put("last_active", at);
    try {
      return outward(await box.getTcpPort(port).fetch(inward(request, port)), port);
    } catch {
      return silent(port);
    }
  }

  /// The hosts the owner chose, or null for every host, and those allowed
  /// whatever they chose.
  async allowedHosts(): Promise<AllowedHosts | null> {
    const m = await this.record();
    if (!m) return null;
    const stored = await this.stored();
    const models = await Promise.all(PROVIDERS.map((p) => (stored[p] ? open(this.env, m.label, p, stored[p].sealed) : null)));
    const always = [new URL(m.base).hostname, ...ALWAYS, ...models.flatMap((model) => (model ? hostsFor(model) : [])), ...keychainHosts(await this.keychainStore())];
    return { hosts: (await this.storage.get<string[]>("only_hosts")) ?? null, always };
  }

  async setAllowedHosts(hosts: string[] | null): Promise<AllowedHosts | null> {
    if (!(await this.record())) return null;
    if (hosts) await this.storage.put("only_hosts", hosts);
    else await this.storage.delete("only_hosts");
    return this.allowedHosts();
  }

  /// All a closed machine may reach, or null for every host.
  async onlyHosts(): Promise<string[] | null> {
    // Read alone first: most machines have no list.
    if ((await this.storage.get("only_hosts")) === undefined) return null;
    const { hosts, always } = (await this.allowedHosts()) ?? { hosts: [], always: [] };
    return hosts && [...hosts, ...always];
  }

  /// The API key for a request on its way out of the closed machine, or null
  /// when there is none. Read each time, so a new key works at once.
  async modelKey(provider: Outside): Promise<string | null> {
    const m = await this.record();
    const entry = (await this.stored())[provider];
    if (!m || !entry) return null;
    return (await open(this.env, m.label, provider, entry.sealed))?.env[OUTSIDE[provider].name] ?? null;
  }

  private async keychainStore(): Promise<KeychainStore | undefined> {
    return this.storage.get<KeychainStore>("keychain");
  }

  async keychain(): Promise<KeychainState | null> {
    if (!(await this.record())) return null;
    const kept = await this.keychainStore();
    const open = (await this.storage.get<boolean>("closed")) === false;
    return {
      state: open ? "update" : kept ? "unlocked" : "locked",
      secrets: kept?.secrets.map(({ name, variable, hosts }) => ({ name, variable, hosts })) ?? [],
      at: kept?.at ?? null,
    };
  }

  /// Gives the machine these secrets, in place of those it had. One that is
  /// unlocked takes them asleep too; the first time it has to run, for its key
  /// to go on the disk. `update`: see `KeychainState`.
  async unlock(given: Given[]): Promise<Unlocked | "asleep" | "update" | null> {
    while (this.sleeping || this.starting) await (this.sleeping ?? this.starting)!.catch(() => undefined);
    const m = await this.record();
    if (!m) return null;
    if ((await this.storage.get<boolean>("closed")) === false) return "update";
    const had = await this.keychainStore();
    let pub = had?.pub;
    if (!pub) {
      if (!this.box?.running) return "asleep";
      const pair = await newKeyPair();
      const code = await (await this.box.exec(WRITE_KEY, { env: pair.vars, stdout: "ignore", stderr: "ignore" })).exitCode;
      if (code !== 0) throw new Error(`the keychain's key could not be written (exited ${code})`);
      pub = pair.pub;
    }
    const { secrets, values } = keep(given, had?.secrets ?? []);
    const kept: KeychainStore = { pub, secrets, sealed: await sealValues(pub, m.label, values), at: now() };
    await this.storage.put("keychain", kept);
    await this.storage.delete("keychain_lost");
    this.opened = this.box?.running ? { sealed: kept.sealed, values } : null;
    const placeholders = Object.fromEntries(secrets.map((s) => [s.variable, s.placeholder]));
    return { keychain: (await this.keychain())!, applied: await this.apply(m, await this.stored()), placeholders };
  }

  /// Takes every secret back. A session that runs cannot use them any more.
  async clearKeychain(): Promise<KeychainState | null> {
    const m = await this.record();
    if (!m) return null;
    await this.lock();
    if (this.box?.running) {
      await (await this.box.exec(REMOVE_KEY, { stdout: "ignore", stderr: "ignore" })).exitCode.catch(() => undefined);
      await this.apply(m, await this.stored());
    }
    return this.keychain();
  }

  private async lock(): Promise<void> {
    this.opened = null;
    await this.storage.delete(["keychain", "keychain_lost"]);
  }

  /// Locks it because its disk is gone, not because the owner asked: they
  /// hear of it unless one of their devices unlocks it soon.
  private async lose(): Promise<void> {
    const lost = (await this.keychainStore()) !== undefined || (await this.storage.get("keychain_lost")) !== undefined;
    await this.lock();
    if (lost) await this.storage.put("keychain_lost", 0);
  }

  /// Tells the owner's phones once that the machine waits for its secrets,
  /// when it has run for a minute and no device gave them.
  private async tellLost(m: MachineRecord, at: number): Promise<void> {
    // When a device could first have given them: 0 until then.
    const since = await this.storage.get<number>("keychain_lost");
    if (since === undefined) return;
    if (since === 0) return this.storage.put("keychain_lost", at);
    if (at - since < CHECK_MS - MIN_CHECK_MS) return;
    await this.storage.delete("keychain_lost");
    try {
      await tellKeychain(this.env, m.githubId, m.label, m.name);
    } catch (e) {
      report("cloud machine: could not tell the owner it is locked", e, { label: m.label });
    }
  }

  /// The values that may go to `host`, by placeholder, or null while the
  /// machine is locked. Read at each request, so one taken back stops at once.
  async keychainValues(host: string): Promise<Record<string, string> | null> {
    const m = await this.record();
    const kept = await this.keychainStore();
    if (!m || !kept) return null;
    if (this.opened?.sealed !== kept.sealed) {
      const box = this.box;
      if (!box?.running) return null;
      const out = await (await box.exec(READ_KEY, { stderr: "ignore" })).output();
      if (out.exitCode !== 0) throw new Error(`the keychain's key could not be read (exited ${out.exitCode})`);
      const values = await openValues(new TextDecoder().decode(out.stdout), m.label, kept.sealed);
      if (!values) {
        // The disk is one from before the unlock: a sleep whose snapshot failed.
        log.info("cloud machine: its disk does not have the keychain's key", { label: m.label });
        await this.lose();
        return null;
      }
      this.opened = { sealed: kept.sealed, values };
    }
    const { values } = this.opened;
    return Object.fromEntries(usableAt(kept, host).map((s) => [s.placeholder, values[s.placeholder]!]));
  }

  /// Writes the credentials into a running container. The sessions that run
  /// keep the ones they started with; the next one has these.
  private async apply(m: MachineRecord, stored: Stored): Promise<boolean> {
    const box = this.box;
    if (!box?.running) return true;
    try {
      const closed = (await this.storage.get<boolean>("closed")) === true;
      const vars = await modelVars(this.env, m.label, stored, closed, closed ? keychainVars(await this.keychainStore()) : {});
      const code = await (await box.exec([MODEL_ENV], { env: vars, stdout: "ignore", stderr: "ignore" })).exitCode;
      if (code === 0) return true;
      log.error("cloud machine: model-env exited", { label: m.label, code });
    } catch (e) {
      report("cloud machine: could not write the model credentials", e, { label: m.label });
    }
    return false;
  }

  /// Ends the session, snapshots the disk and stops the container. A failed
  /// snapshot (over 20 GB, the API, or model credentials that would not go)
  /// still stops it; the next start is then from the image, and the work
  /// since the last snapshot is lost. Returns whether the snapshot was
  /// saved. Every way to sleep forgets the turns, so time asleep never
  /// counts against them after a wake.
  async sleep(reason: string): Promise<boolean> {
    this.sleeping ??= this.sleepNow(reason).finally(() => (this.sleeping = null));
    return this.sleeping;
  }

  private async sleepNow(reason: string): Promise<boolean> {
    await this.holding?.done.catch(() => undefined);
    const box = this.box;
    const m = await this.record();
    if (!m) return false;
    await endCloudSession(this.env, m.label);
    this.tokens.clear();
    this.recentRepo = null;
    this.opened = null;
    await this.storage.delete(["turns", "first_start"]);
    if (!box?.running) {
      await this.storage.delete("metered_at");
      return false;
    }
    await this.readUpdate(box);
    try {
      // The session is over, but its file has no business in a snapshot.
      await (await box.exec(["rm", "-f", `${SERVER_DIR}/account.json`], { stdout: "ignore", stderr: "ignore" })).exitCode;
    } catch (e) {
      report("cloud machine: could not remove the sign-in before the snapshot", e, { label: m.label });
    }
    const image = await this.storage.get<string>("image");
    let saved = false;
    try {
      if (!image) throw new Error("the image it runs is unknown");
      // The owner's key is worth more than the work since the last snapshot.
      const signin = b64url(crypto.getRandomValues(new Uint8Array(32)));
      const gone = await (await box.exec([MODEL_ENV, "forget"], { env: { [SIGNIN_VAR]: signin }, stdout: "ignore", stderr: "ignore" })).exitCode;
      if (gone !== 0) throw new Error(`the model credentials could not be removed (model-env exited ${gone})`);
      await this.copy(box, m);
      // Before the call, so Cloudflare's 30 days never start before ours.
      const at = Date.now();
      const s = await box.snapshotContainer({ name: `${m.label}-${at}` });
      await this.storage.put("snap", { id: s.id, size: s.size, image, at, signin } satisfies Snap);
      saved = true;
      await this.disk(m, at);
    } catch (e) {
      report("cloud machine: snapshot failed", e, { label: m.label, reason });
    }
    await box.destroy(reason);
    await this.storage.deleteAlarm();
    // The snapshot ran on the clock too: it stops once the container has.
    try {
      await this.meter(m, Date.now());
    } catch (e) {
      report("cloud machine: could not count the last of its time", e, { label: m.label });
    }
    await this.storage.delete("metered_at");
    return saved;
  }

  /// Writes the snapshot's time to the machine's row for the daily check
  /// (cloud_disk.ts). A failed write is logged: the object's own clock still
  /// decides, and the next snapshot or wake writes it again.
  private async disk(m: MachineRecord, at: number | null): Promise<void> {
    try {
      await markDisk(this.env, m.label, at);
    } catch (e) {
      report("cloud machine: could not write the snapshot's time", e, { label: m.label });
    }
  }

  /// When the snapshot was taken or last restored, in Unix milliseconds, or
  /// null without one.
  async diskAt(): Promise<number | null> {
    return (await this.storage.get<Snap>("snap"))?.at ?? null;
  }

  /// Forgets the snapshot once it is past Cloudflare's 30 days, and keeps
  /// that the disk is gone until the next start. Returns the time of the
  /// snapshot it keeps, or null when there is none now.
  async forgetDisk(): Promise<number | null> {
    const snap = await this.storage.get<Snap>("snap");
    if (!snap) return null;
    if (!diskGone(snap.at, Date.now())) return snap.at;
    await this.storage.put("disk_gone", snap.at);
    await this.storage.delete("snap");
    return null;
  }

  /// Stops the container and forgets everything: the key, the snapshot, the
  /// model credentials.
  async remove(): Promise<void> {
    this.removing = true;
    try {
      await this.removeNow();
    } finally {
      this.removing = false;
    }
  }

  private async removeNow(): Promise<void> {
    const m = await this.record();
    this.copying?.abort(new Error("removed"));
    this.holding?.stop.abort(new Error("removed"));
    if (this.box?.running) await this.box.destroy("removed");
    // A start under way fails on the stopped container or ends before it
    // starts one. It makes a session and writes to the storage until then.
    await this.starting?.catch(() => undefined);
    if (m) await endCloudSession(this.env, m.label);
    try {
      if (m) await this.copies?.sweep(m.label, []);
    } catch (e) {
      // The daily run removes them (cloud_copy.ts `sweepCopies`).
      report("cloud machine: could not remove its copies", e, { label: m?.label });
    }
    await this.storage.deleteAlarm();
    await this.storage.deleteAll();
  }
}

/// The Durable Object, one per cloud machine, named by its label. Called over
/// RPC from cloud_machines.ts and machines.ts only.
export class CloudMachine extends DurableObject<Env> {
  private readonly life: MachineLife;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, retryingEnv(env));
    this.life = new MachineLife(ctx.storage, ctx.container, env, (label) => ctx.exports.GitHubGit({ props: { label } }),
      env.COPIES && new R2Copies(ctx.exports.DirectoryBackupGateway, env.COPIES),
      (m) => ctx.exports.CloudEgress({ props: { label: m.label, base: new URL(m.base).hostname } }));
    // The timeout does not outlive the object: after a deploy it restarts
    // without one, and the container would stop shortly after.
    const c = ctx.container;
    if (c?.running) void ctx.blockConcurrencyWhile(() => c.setInactivityTimeout(BACKSTOP_MS));
  }

  create(m: MachineRecord, fork?: Fork): Promise<void> {
    return this.life.create(m, fork);
  }

  checkpoints(): Promise<CheckpointList | null> {
    return this.life.checkpoints();
  }

  checkpoint(name: string): Promise<CheckpointState | CheckpointRefused> {
    return this.life.checkpoint(name);
  }

  removeCheckpoint(id: string): Promise<boolean> {
    return this.life.removeCheckpoint(id);
  }

  restore(id: string): Promise<MachineState | CheckpointRefused> {
    return this.life.restore(id);
  }

  forkOf(id: string): Promise<Fork | null> {
    return this.life.forkOf(id);
  }

  state(): Promise<MachineState | null> {
    return this.life.state();
  }

  wake(origin: Origin = "door"): Promise<"running" | Refused> {
    return this.life.wake(origin);
  }

  async sleep(reason: string): Promise<void> {
    await this.life.sleep(reason);
  }

  dialed(): Promise<void> {
    return this.life.dialed();
  }

  stop(limit: Limit): Promise<void> {
    return this.life.stop(limit);
  }

  setRunLimit(minutes: number | null): Promise<MachineState | null> {
    return this.life.setRunLimit(minutes);
  }

  setSize(size: Size): Promise<MachineState | null> {
    return this.life.setSize(size);
  }

  limitText(limit: Limit): Promise<string> {
    return this.life.limitText(limit);
  }

  remove(): Promise<void> {
    return this.life.remove();
  }

  diskAt(): Promise<number | null> {
    return this.life.diskAt();
  }

  forgetDisk(): Promise<number | null> {
    return this.life.forgetDisk();
  }

  gitAccess(req: GitRequest): Promise<Access> {
    return this.life.gitAccess(req);
  }

  apiAccess(target: RepoName | null, write: boolean): Promise<Access> {
    return this.life.apiAccess(target, write);
  }

  dropToken(token: string): void {
    this.life.dropToken(token);
  }

  model(): Promise<ModelState[]> {
    return this.life.model();
  }

  /// Only previews come here (index.ts).
  override async fetch(request: Request): Promise<Response> {
    const target = previewOf(new URL(request.url).hostname, this.env);
    return target ? this.life.preview(request, target.port) : new Response(null, { status: 404 });
  }

  previewTicket(port: number, session: string): Promise<string | null> {
    return this.life.previewTicket(port, session);
  }

  allowedHosts(): Promise<AllowedHosts | null> {
    return this.life.allowedHosts();
  }

  setAllowedHosts(hosts: string[] | null): Promise<AllowedHosts | null> {
    return this.life.setAllowedHosts(hosts);
  }

  onlyHosts(): Promise<string[] | null> {
    return this.life.onlyHosts();
  }

  modelKey(provider: Outside): Promise<string | null> {
    return this.life.modelKey(provider);
  }

  keychain(): Promise<KeychainState | null> {
    return this.life.keychain();
  }

  unlock(given: Given[]): Promise<Unlocked | "asleep" | "update" | null> {
    return this.life.unlock(given);
  }

  clearKeychain(): Promise<KeychainState | null> {
    return this.life.clearKeychain();
  }

  keychainValues(host: string): Promise<Record<string, string> | null> {
    return this.life.keychainValues(host);
  }

  setModel(provider: Provider, model: Model): Promise<{ model: ModelState[]; applied: boolean } | null> {
    return this.life.setModel(provider, model);
  }

  clearModel(provider: Provider): Promise<{ model: ModelState[]; applied: boolean } | null> {
    return this.life.clearModel(provider);
  }

  /// Copies this object to another Cloudflare account (transfer.ts).
  transfer(op: TransferOp): Promise<unknown> {
    return transferOp(this.ctx.storage, op);
  }

  override async alarm(): Promise<void> {
    await this.life.check();
  }
}

guardClass(CloudMachine, "cloud machine");
