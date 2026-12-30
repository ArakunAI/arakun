// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The account's cloud machines (cloud_machine.ts): `arakun-server` in a
// container we run. Only an account with the `cloud` flag may have them, as
// many as its plan's `cloudMachines` (3 on `free`), and they share the plan's
// awake hours. The app and the phone reach a running machine through the
// usual /machines/<label> doors; these routes only make, wake, put to sleep and
// remove one. The phone's Computers screen (mobile/src/screens/CloudGroup.tsx)
// and the desktop app's Computers tab (src/shell/servers/cloud.rs) call them.
//
//   GET    /cloud/machines                   → [MachineState]
//   POST   /cloud/machines                   → 201 MachineState, { name? }; makes and starts one.
//                                              Without a name it gets the first of Cloud,
//                                              Cloud 2, Cloud 3, … the account does not use.
//                                              Past the plan's count: 403 { error, max_machines }
//   POST   /cloud/machines/<label>/wake      → MachineState, after a start if it slept
//   POST   /cloud/machines/<label>/sleep     → 204, after a snapshot
//   PUT    /cloud/machines/<label>/run-limit → MachineState, { minutes }: how long one task
//                                              may run, 60, 120, 240 or 480, or null for none
//   PUT    /cloud/machines/<label>/size      → MachineState, { size }: standard, large or xlarge
//                                              (cloud_size.ts), from its next start
//   GET    /cloud/machines/<label>/hosts     → [{ day, hosts }]: what it reached (cloud_egress.ts)
//   GET    /cloud/machines/<label>/allowed-hosts → { hosts, always } (cloud_hosts.ts)
//   PUT    /cloud/machines/<label>/allowed-hosts → the same, { hosts }: only these, or null for any
//   POST   /cloud/machines/<label>/preview   → { url }, { port }: a link that works once (cloud_preview.ts)
//   GET    /cloud/machines/<label>/checkpoints → { checkpoints, max } (cloud_checkpoints.ts)
//   POST   /cloud/machines/<label>/checkpoints → 201, { name }: keeps the files as they are
//   DELETE /cloud/machines/<label>/checkpoints/<id> → 204
//   POST   /cloud/machines/<label>/checkpoints/<id>/restore → MachineState, asleep with those files
//   DELETE /cloud/machines/<label>           → 204; the container, its snapshot and key go
//   GET    /cloud/usage                      → Usage: this month's awake time and limits
//
// Making, waking and a device's wake of a sleeping machine count on one rate
// limit per account (CLOUD_MACHINE_LIMIT): past it the routes answer 429 and
// the device's wake does not start it.
//
// A MachineState carries `size` and `running_size` (null while it sleeps),
// `run_limit_minutes` (null for no limit) and
// `run_limit_default`, true while the owner has not chosen and the plan's
// `cloudTaskMinutes` applies, `disk_gone`, true while it sleeps past the
// 30 days Cloudflare keeps its snapshot (cloud_disk.ts), and `start_failed`,
// where the last start failed, or null (cloud_machine.ts `StartFailed`), and
// `last_start`, how long the last start took (`LastStart`).
//
// The owner's model credentials for the agents there (cloud_model.ts). Only
// which providers are set ever comes back, never a key:
//
//   GET    /cloud/machines/<label>/model            → [{provider, set_at}]
//   PUT    /cloud/machines/<label>/model/<provider> → { model, applied }
//   DELETE /cloud/machines/<label>/model/<provider> → { model, applied }
//
// The secrets of the owner's keychain (cloud_keychain.ts), which one of their
// devices gives. No value comes back:
//
//   GET    /cloud/machines/<label>/keychain → { state, secrets: [{name, variable, hosts}], at }
//   PUT    /cloud/machines/<label>/keychain → { keychain, applied }, { secrets: [{name, variable,
//                                             hosts, value}] }: these, in place of those it had.
//                                             409 { error, reason }: `asleep` when it is locked
//                                             and does not run, `update` when its server is too old
//   DELETE /cloud/machines/<label>/keychain → the state, locked
//
// A wake past a limit (cloud_meter.ts) answers 403 with `{ error, limit }`,
// `limit` one of `stopped_all`, `held`, `allowance_used` or `task_cap`, and
// `error` the sentence to show. A machine stopped at the task cap wakes again
// only by the wake route here, not by a device at its door.
//
// The operator's side is in admin.ts: GET /admin/cloud/machines,
// POST /admin/cloud/machines/<label>/sleep, PUT and DELETE /admin/cloud/stop
// for every machine and /admin/users/<account_id>/cloud/stop for one account's,
// which call the functions at the bottom. Without the CLOUD_MACHINE binding
// every route answers 503.

import { record, type Operator } from "./admin_log";
import { session, type Session } from "./auth";
import { CLOUD_FLAG, githubRequired, hasGitHub } from "./access_requests";
import { allowedOwner, newMachineKey, type Refused } from "./cloud_machine";
import {
  RUN_LIMITS,
  STOP_ALL_KEY,
  TOO_OFTEN_TEXT,
  budgetOf,
  countStart,
  isRunLimit,
  limitOf,
  limitText,
  readStoppedAll,
  type Limit,
} from "./cloud_meter";
import { SIZES, isSize } from "./cloud_size";
import { hostsOf } from "./cloud_egress";
import { parseHosts } from "./cloud_hosts";
import { CHECKPOINTS_ROUTE, parseFrom, parseName, refusedCheckpoint, type Fork } from "./cloud_checkpoints";
import { isPort, linkTo } from "./cloud_preview";
import { MAX_KEYCHAIN_BODY, parseGiven } from "./cloud_keychain";
import { isProvider, keyUsable, parseModel } from "./cloud_model";
import { recheckMachine } from "./machines";
import { planFor } from "./relay/limits";
import { accountHosts, error, isObject, jsonBody, now, type Env } from "./util";
import { log, report } from "./telemetry";

const MAX_NAME = 100;
const MAX_BODY = 4096;
const DEFAULT_NAME = "Cloud";
/// A Google credentials file is a few kilobytes.
const MAX_MODEL_BODY = 32 * 1024;
/// A list of hosts: 100 names of at most 253 characters.
const MAX_HOSTS_BODY = 32 * 1024;
const ROUTE =
  /^\/cloud\/machines\/([a-z2-7]{16})(?:\/(wake|sleep|model|run-limit|size|hosts|allowed-hosts|preview|keychain)(?:\/([a-z]+))?)?$/;

/// The answer for a /cloud/machines route, or null when the path is not one.
export async function cloudMachines(
  request: Request,
  env: Env,
  url: URL,
  ctx: ExecutionContext,
): Promise<Response | null> {
  const path = url.pathname;
  const one = ROUTE.exec(path) ?? CHECKPOINTS_ROUTE.exec(path);
  if (path !== "/cloud/machines" && path !== "/cloud/usage" && !one)
    return null;
  const ns = env.CLOUD_MACHINE;
  if (!ns) return error(503, "cloud machines are not set up here");
  const s = await session(request, env, { flag: CLOUD_FLAG });
  if (!s) return error(401, "not signed in");
  if (s.blocked) return error(403, "blocked");
  if (!s.flagged)
    return error(
      403,
      "this account has no access to cloud machines; ask for it at /cloud/access",
    );
  if (path === "/cloud/usage")
    return request.method === "GET"
      ? usage(env, s.accountId)
      : error(404, "not found");
  if (!one) {
    if (request.method === "GET") return list(env, ns, s.accountId);
    if (request.method === "POST") return create(request, env, ns, url, s, ctx);
    return error(404, "not found");
  }
  const label = one[1]!;
  const action = one[2];
  const provider = one[3];
  if (provider !== undefined && action !== "model" && action !== "checkpoints")
    return error(404, "not found");
  const owner = await env.DB.prepare(
    "SELECT account_id FROM cloud_machines WHERE label = ?",
  )
    .bind(label)
    .first<number>("account_id");
  if (owner !== s.accountId) return error(404, "no such cloud machine");
  const stub = ns.get(ns.idFromName(label));
  if (action === "wake" && request.method === "POST") {
    const slow = await rateLimited(env, s.accountId);
    if (slow) return slow;
    let woke = await stub.wake("owner");
    // Joined a device's start that the limit refused: this route counted
    // the owner's own wake already, so it asks once more as the owner.
    if (woke === "too_often") woke = await stub.wake("owner");
    if (woke !== "running") return refusal(stub, woke);
    return Response.json(await stub.state());
  }
  if (action === "sleep" && request.method === "POST") {
    await stub.sleep("asked by the owner");
    return new Response(null, { status: 204 });
  }
  if (action === "hosts" && request.method === "GET")
    return Response.json(await hostsOf(env, label));
  if (action === "preview") {
    if (request.method !== "POST") return error(404, "not found");
    if (!env.PREVIEW_HOST) return error(503, "previews are not set up here");
    const body = await jsonBody(request, MAX_BODY);
    const port = isObject(body) ? body["port"] : undefined;
    if (!isPort(port)) return error(400, 'expected {"port": 1024 to 65535}, and not 7474');
    const ticket = await stub.previewTicket(port, s.id);
    return ticket ? Response.json({ url: linkTo(env.PREVIEW_HOST, { label, port }, ticket) }) : error(404, "no such cloud machine");
  }
  if (action === "checkpoints") {
    const id = one[3];
    if (id === undefined) {
      if (request.method === "GET") return Response.json(await stub.checkpoints());
      if (request.method !== "POST") return error(404, "not found");
      const name = parseName(await jsonBody(request, MAX_BODY));
      if (name === null) return error(400, `name must be 1 to ${MAX_NAME} characters`);
      const slow = await rateLimited(env, s.accountId);
      if (slow) return slow;
      const made = await stub.checkpoint(name);
      return typeof made === "string" ? refusedCheckpoint(made) : Response.json(made, { status: 201 });
    }
    if (one[4] === "restore") {
      if (request.method !== "POST") return error(404, "not found");
      const state = await stub.restore(id);
      return typeof state === "string" ? refusedCheckpoint(state) : Response.json(state);
    }
    if (request.method !== "DELETE") return error(404, "not found");
    return (await stub.removeCheckpoint(id)) ? new Response(null, { status: 204 }) : refusedCheckpoint("not_found");
  }
  if (action === "allowed-hosts") {
    if (request.method === "GET") return Response.json(await stub.allowedHosts());
    if (request.method !== "PUT") return error(404, "not found");
    const body = await jsonBody(request, MAX_HOSTS_BODY);
    const hosts = parseHosts(isObject(body) ? body["hosts"] : undefined);
    if (hosts && "wrong" in hosts) return error(400, hosts.wrong);
    const set = await stub.setAllowedHosts(hosts);
    return set ? Response.json(set) : error(404, "no such cloud machine");
  }
  if (action === "keychain") {
    if (request.method === "GET") return Response.json(await stub.keychain());
    if (request.method === "DELETE") return Response.json(await stub.clearKeychain());
    if (request.method !== "PUT") return error(404, "not found");
    const given = parseGiven(await jsonBody(request, MAX_KEYCHAIN_BODY), [url.hostname, ...accountHosts(env)]);
    if (typeof given === "string") return error(400, given);
    const set = await stub.unlock(given);
    if (set === null) return error(404, "no such cloud machine");
    if (typeof set !== "string") return Response.json(set);
    const why = set === "asleep" ? "wake the cloud environment first" : "the cloud environment has to update first: put it to sleep and wake it";
    return Response.json({ error: why, reason: set }, { status: 409 });
  }
  if (action === "run-limit") {
    if (request.method !== "PUT") return error(404, "not found");
    const body = await jsonBody(request, MAX_BODY);
    const minutes = isObject(body) ? body["minutes"] : undefined;
    if (!isRunLimit(minutes))
      return error(
        400,
        `expected {"minutes": ${RUN_LIMITS.join(", ")} or null}`,
      );
    const state = await stub.setRunLimit(minutes);
    return state ? Response.json(state) : error(404, "no such cloud machine");
  }
  if (action === "size") {
    if (request.method !== "PUT") return error(404, "not found");
    const body = await jsonBody(request, MAX_BODY);
    const size = isObject(body) ? body["size"] : undefined;
    if (!isSize(size)) return error(400, `expected {"size": one of ${Object.keys(SIZES).join(", ")}}`);
    const state = await stub.setSize(size);
    return state ? Response.json(state) : error(404, "no such cloud machine");
  }
  if (action === "model") {
    if (provider === undefined)
      return request.method === "GET"
        ? Response.json(await stub.model())
        : error(404, "not found");
    if (!isProvider(provider)) return error(404, "no such provider");
    if (request.method === "DELETE") {
      const cleared = await stub.clearModel(provider);
      return cleared
        ? Response.json(cleared)
        : error(404, "no such cloud machine");
    }
    if (request.method !== "PUT") return error(404, "not found");
    if (!keyUsable(env))
      return error(503, "cloud machines take no API key here");
    const parsed = parseModel(
      provider,
      await jsonBody(request, MAX_MODEL_BODY),
    );
    if (typeof parsed === "string") return error(400, parsed);
    const set = await stub.setModel(provider, parsed);
    return set ? Response.json(set) : error(404, "no such cloud machine");
  }
  if (!action && request.method === "DELETE") {
    await removeMachine(env, ns, label, s.accountId);
    return new Response(null, { status: 204 });
  }
  return error(404, "not found");
}

async function list(
  env: Env,
  ns: DurableObjectNamespace<import("./cloud_machine").CloudMachine>,
  accountId: number,
): Promise<Response> {
  // In the order they were made; rowid orders two made in the same second.
  const rows = await env.DB.prepare(
    "SELECT label FROM cloud_machines WHERE account_id = ? ORDER BY created_at, rowid",
  )
    .bind(accountId)
    .all<{ label: string }>();
  const states = await Promise.all(
    rows.results.map((r) => ns.get(ns.idFromName(r.label)).state()),
  );
  return Response.json(states.filter((s) => s !== null));
}

async function create(
  request: Request,
  env: Env,
  ns: DurableObjectNamespace<import("./cloud_machine").CloudMachine>,
  url: URL,
  me: Session,
  ctx: ExecutionContext,
): Promise<Response> {
  const { accountId, plan } = me;
  const body =
    request.headers.get("Content-Length") === "0" || !request.body
      ? {}
      : await jsonBody(request, MAX_BODY);
  if (!isObject(body)) return error(400, 'expected {"name": "..."} or no body');
  const given = body["name"];
  if (
    given !== undefined &&
    (typeof given !== "string" ||
      given.trim().length === 0 ||
      given.trim().length > MAX_NAME)
  ) {
    return error(400, `name must be 1 to ${MAX_NAME} characters`);
  }
  let fork: Fork | undefined;
  if (body["from"] !== undefined) {
    const from = parseFrom(body["from"]);
    if (!from) return error(400, 'expected {"from": {"label": "...", "checkpoint": "..."}}');
    if (!env.COPIES) return refusedCheckpoint("not_set_up");
    const own = await env.DB.prepare("SELECT 1 FROM cloud_machines WHERE label = ? AND account_id = ?").bind(from.label, accountId).first();
    const found = own && (await ns.get(ns.idFromName(from.label)).forkOf(from.checkpoint));
    if (!found) return refusedCheckpoint("not_found");
    fork = found;
  }
  const limits = await planFor(env.CONFIG, plan);
  // The count of cloud machines first, so a full account hears that limit and
  // a refused make takes nothing from the rate limit. The insert below checks
  // it again, at once with the write.
  if ((await cloudCount(env, accountId)) >= limits.cloudMachines)
    return tooMany(limits.cloudMachines);
  if (!(await hasGitHub(env, accountId))) return githubRequired();
  // The machine registers like any computer of the account once it runs, so
  // it needs room under the plan's limit, and so do the account's other cloud
  // machines that have not registered yet.
  const count = await env.DB.prepare(MACHINES_TAKEN)
    .bind(accountId)
    .first<number>("n");
  if ((count ?? 0) >= limits.machines) return error(409, MACHINES_FULL);
  // Counted only once nothing else refuses it.
  const slow = await rateLimited(env, accountId);
  if (slow) return slow;
  const key = await newMachineKey();
  // The counts and the insert in one statement, so two requests at once
  // cannot both get under a limit. A default name is checked in it too, so
  // two made at once do not both become Cloud 2: the one that loses tries the
  // next free name. The session is checked in it too: deleting the account
  // ends its sessions first, so no row lands after it read what to remove.
  let name = "";
  for (let tries = 0; ; tries++) {
    const own = typeof given === "string";
    name = own ? given.trim() : await defaultName(env, accountId);
    const made = await env.DB.prepare(
      `INSERT INTO cloud_machines (label, account_id, name, created_at)
       SELECT ?1, ?2, ?3, ?4 WHERE (SELECT COUNT(*) FROM cloud_machines WHERE account_id = ?2) < ?5
         AND (${MACHINES_TAKEN.replaceAll("?1", "?2")}) < ?7
         AND (?6 OR NOT EXISTS (SELECT 1 FROM cloud_machines WHERE account_id = ?2 AND name = ?3))
         AND EXISTS (SELECT 1 FROM sessions WHERE token_hash = ?8)`,
    )
      .bind(
        key.label,
        accountId,
        name,
        now(),
        limits.cloudMachines,
        own ? 1 : 0,
        limits.machines,
        me.hash,
      )
      .run();
    if (made.meta.changes > 0) break;
    if (
      !(await env.DB.prepare("SELECT 1 FROM sessions WHERE token_hash = ?")
        .bind(me.hash)
        .first())
    )
      return error(401, "not signed in");
    if ((await cloudCount(env, accountId)) >= limits.cloudMachines)
      return tooMany(limits.cloudMachines);
    if (
      ((await env.DB.prepare(MACHINES_TAKEN)
        .bind(accountId)
        .first<number>("n")) ?? 0) >= limits.machines
    )
      return error(409, MACHINES_FULL);
    if (own)
      return error(503, "Could not make the cloud environment. Try again.");
    // Each lost name is a machine another make got, so the count stops this
    // within the plan's count of tries; the 503 is only a backstop.
    if (tries >= limits.cloudMachines)
      return error(503, "Could not make the cloud environment. Try again.");
  }
  const stub = ns.get(ns.idFromName(key.label));
  await stub.create({
    label: key.label,
    githubId: accountId,
    name,
    base: accountBase(env, url),
    identity: key.identity,
    identityPublic: key.identityPublic,
  }, fork);
  // An account deleted since the insert took the row, and may have removed
  // the object before this made it.
  const kept = await env.DB.prepare(
    "SELECT 1 FROM cloud_machines WHERE label = ? AND account_id = ?",
  )
    .bind(key.label, accountId)
    .first();
  if (!kept) {
    await stub.remove();
    return error(404, "the account is gone");
  }
  // The first start pulls the image, which takes a while: the answer does not
  // wait for it. GET /cloud/machines shows when it runs.
  ctx.waitUntil(
    stub.wake("owner").then(
      (woke) => {
        // `no_machine`: its owner removed it while it started.
        if (woke !== "running" && woke !== "no_machine")
          log.error("cloud machine did not start", {
            label: key.label,
            state: woke,
          });
      },
      (e) => report("cloud machine did not start", e, { label: key.label }),
    ),
  );
  return Response.json(await stub.state(), { status: 201 });
}

/// The account's registered machines and its cloud machines that have not
/// registered yet, which will. `?1` is the account.
const MACHINES_TAKEN = `SELECT (SELECT COUNT(*) FROM machines WHERE account_id = ?1)
  + (SELECT COUNT(*) FROM cloud_machines c WHERE c.account_id = ?1 AND NOT EXISTS (SELECT 1 FROM machines m WHERE m.label = c.label)) AS n`;
const MACHINES_FULL = "the account has as many machines as its plan allows";

/// How many cloud machines the account has.
async function cloudCount(env: Env, accountId: number): Promise<number> {
  return (
    (await env.DB.prepare(
      "SELECT COUNT(*) AS n FROM cloud_machines WHERE account_id = ?",
    )
      .bind(accountId)
      .first<number>("n")) ?? 0
  );
}

/// The 403 for one cloud machine past the plan's count, with the count.
function tooMany(max: number): Response {
  const them = max === 1 ? "1 cloud environment" : `${max} cloud environments`;
  return Response.json(
    {
      error: `This account has ${them}, the most it may have. Remove one to make another.`,
      max_machines: max,
    },
    { status: 403 },
  );
}

/// The first of Cloud, Cloud 2, Cloud 3, … that none of the account's
/// machines is called, so the apps can tell them apart by name.
async function defaultName(env: Env, accountId: number): Promise<string> {
  const rows = await env.DB.prepare(
    "SELECT name FROM cloud_machines WHERE account_id = ?",
  )
    .bind(accountId)
    .all<{ name: string }>();
  const taken = new Set(rows.results.map((r) => r.name));
  for (let n = 1; ; n++) {
    const name = n === 1 ? DEFAULT_NAME : `${DEFAULT_NAME} ${n}`;
    if (!taken.has(name)) return name;
  }
}

/// The 429 when the account makes or wakes machines too often, or null
/// (cloud_meter.ts `countStart`). The apps show the `error` as it is.
export async function rateLimited(
  env: Env,
  accountId: number,
): Promise<Response | null> {
  const counted = await countStart(env, accountId);
  if (counted === "error")
    return error(
      503,
      "Could not check how often this account starts cloud environments. Try again.",
    );
  return counted ? null : error(429, TOO_OFTEN_TEXT);
}

/// The account host the machine's server signs in to and dials: the canonical
/// one, whichever name the app asked on.
function accountBase(env: Env, url: URL): string {
  const canonical = accountHosts(env)[0];
  return canonical ? `https://${canonical}` : url.origin;
}

async function refusal(
  stub: DurableObjectStub<import("./cloud_machine").CloudMachine>,
  why: Refused,
): Promise<Response> {
  switch (why) {
    case "not_allowed":
      return error(403, "this account may not run a cloud machine now");
    case "no_github":
      return githubRequired();
    case "no_machine":
      return error(404, "no such cloud machine");
    case "no_container":
      return error(503, "cloud machines are not set up here");
    case "too_often":
      return error(429, TOO_OFTEN_TEXT);
    default:
      return Response.json(
        { error: await stub.limitText(why), limit: why },
        { status: 403 },
      );
  }
}

/// GET /cloud/usage: what the account's cloud machines used this UTC month,
/// what it may use, and the account-wide limit that stops them, if any. The
/// task cap is per machine: its `stopped` and `run_limit_minutes` in
/// GET /cloud/machines. `task_cap_ms` here is the plan's, which a machine
/// has until its owner chooses.
export interface Usage {
  month: string;
  used_ms: number;
  allowance_ms: number;
  left_ms: number;
  task_cap_ms: number;
  /// How many cloud machines the plan gives the account.
  max_machines: number;
  stopped: Exclude<Limit, "task_cap"> | null;
  /// The sentence to show for `stopped`, or null.
  message: string | null;
}

async function usage(env: Env, accountId: number): Promise<Response> {
  const owner = await allowedOwner(env, accountId);
  const plan = owner?.plan ?? "free";
  const [b, limits] = await Promise.all([
    budgetOf(env, accountId, plan, Date.now()),
    planFor(env.CONFIG, plan),
  ]);
  const limit = limitOf(b, 0);
  const stopped = limit === "task_cap" ? null : limit;
  // Never null here: the plan's cap, without a machine's choice.
  const taskCapMs = b.taskCapMs ?? 0;
  return Response.json({
    month: b.month,
    used_ms: b.usedMs,
    allowance_ms: b.allowanceMs,
    left_ms: Math.max(0, b.allowanceMs - b.usedMs),
    task_cap_ms: taskCapMs,
    max_machines: limits.cloudMachines,
    stopped,
    message: stopped ? limitText(stopped, b) : null,
  } satisfies Usage);
}

/// Stops the machine and forgets it: its object's key and snapshot, its row,
/// its registration on the relay and its cloud session.
export async function removeMachine(
  env: Env,
  ns: DurableObjectNamespace<import("./cloud_machine").CloudMachine>,
  label: string,
  accountId: number,
): Promise<void> {
  await ns.get(ns.idFromName(label)).remove();
  await env.DB.batch([
    env.DB.prepare(
      "DELETE FROM cloud_machines WHERE label = ? AND account_id = ?",
    ).bind(label, accountId),
    env.DB.prepare(
      "DELETE FROM machines WHERE label = ? AND account_id = ?",
    ).bind(label, accountId),
    env.DB.prepare("DELETE FROM cloud_hosts WHERE label = ?").bind(label),
  ]);
  await recheckMachine(env, label);
}

/// Wakes the label's machine if it is a cloud machine, for a device that
/// came to its door. Errors are logged: the device's socket goes on either way,
/// and the relay tells it the computer is offline until the server dials in.
export async function wakeIfCloud(env: Env, label: string): Promise<void> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return;
  try {
    const woke = await ns.get(ns.idFromName(label)).wake();
    if (woke !== "running")
      log.error("cloud machine did not wake", { label, state: woke });
  } catch (e) {
    report("cloud machine did not wake", e, { label });
  }
}

/// Tells the label's machine that its server came to the relay's door, for
/// the time its start took. Only a number is lost when it fails.
export async function dialedIfCloud(env: Env, label: string): Promise<void> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return;
  try {
    await ns.get(ns.idFromName(label)).dialed();
  } catch (e) {
    report("cloud machine: could not note that its server dialed", e, {
      label,
    });
  }
}

/// Wakes the label's cloud machine for work Linear sent it, and says why when
/// it will not start: the sentence to show, or null once it runs.
///
/// Linear says who delegated, never whether an automation did it for them,
/// so the delegator's hours pay either way. The wake is a door's, not the
/// owner's: it starts nothing past the month's allowance, a hold or the stop
/// for everyone, and does not restart a machine stopped at the task cap. Only
/// the owner's wake does that, so an automation cannot keep a long task going.
export async function wakeForWork(
  env: Env,
  label: string,
): Promise<string | null> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return null;
  const stub = ns.get(ns.idFromName(label));
  let woke: "running" | Refused;
  try {
    woke = await stub.wake("door");
  } catch (e) {
    report("cloud machine did not wake", e, { label });
    return COULD_NOT_START;
  }
  if (woke === "running") return null;
  log.error("cloud machine did not wake", { label, state: woke });
  return workRefusal(woke) ?? stub.limitText(woke as Limit);
}

/// What Linear's delegator reads for a refusal that is not a limit of the
/// account, or null for one that is (its sentence comes from the machine).
export function workRefusal(woke: Refused): string | null {
  if (
    woke === "no_machine" ||
    woke === "not_allowed" ||
    woke === "no_github" ||
    woke === "no_container"
  )
    return COULD_NOT_START;
  // Nobody can retry from Linear, so the sentence says what to do there.
  if (woke === "too_often") return LINEAR_TOO_OFTEN;
  return null;
}

const COULD_NOT_START = "The cloud environment could not start.";
const LINEAR_TOO_OFTEN =
  "The cloud environment was started too often this minute, so it did not start for this issue. Delegate the issue again in a minute.";

/// GET /admin/cloud/machines: every cloud machine, with its owner, its
/// state, why it is stopped, the server it runs, why its last update failed,
/// and the owner's awake time this UTC month.
export async function listAllMachines(env: Env): Promise<Response> {
  const rows = await env.DB.prepare(
    `SELECT c.label, c.account_id, u.login, c.name, c.created_at, COALESCE(g.awake_ms, 0) AS month_ms
     FROM cloud_machines c JOIN accounts u ON u.id = c.account_id
     LEFT JOIN cloud_usage g ON g.account_id = c.account_id AND g.month = ?
     ORDER BY c.created_at DESC, c.label`,
  )
    .bind(new Date().toISOString().slice(0, 7))
    .all<{
      label: string;
      account_id: number;
      login: string;
      name: string;
      created_at: number;
      month_ms: number;
    }>();
  const ns = env.CLOUD_MACHINE;
  const states = await Promise.all(
    rows.results.map((r) =>
      ns ? ns.get(ns.idFromName(r.label)).state() : null,
    ),
  );
  return Response.json(
    rows.results.map((r, i) => ({
      ...r,
      running: states[i]?.running ?? false,
      snapshot: states[i]?.snapshot ?? false,
      size: states[i]?.size ?? null,
      running_size: states[i]?.running_size ?? null,
      stopped: states[i]?.stopped ?? null,
      server_version: states[i]?.server_version ?? null,
      update_error: states[i]?.update_error ?? null,
      last_start: states[i]?.last_start ?? null,
    })),
  );
}

/// POST /admin/cloud/machines/<label>/sleep: the operator stops one machine
/// now, with a snapshot. To keep it down, take the account's `cloud` flag or
/// block it: the next wake is refused then.
export async function sleepMachine(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  label: string,
): Promise<Response> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return error(503, "cloud machines are not set up here");
  const owner = await env.DB.prepare(
    "SELECT account_id FROM cloud_machines WHERE label = ?",
  )
    .bind(label)
    .first<number>("account_id");
  if (owner === null) return error(404, "no such cloud machine");
  await ns.get(ns.idFromName(label)).sleep("stopped by the operator");
  await record(env, ctx, op, "cloud.machine.sleep", owner, { label });
  return new Response(null, { status: 204 });
}

const MAX_REASON = 500;
const MAX_BODY_STOP = 4096;

/// `{ reason? }` of a stop, or a Response for a bad one.
async function stopReason(request: Request): Promise<string | null | Response> {
  const body =
    request.headers.get("Content-Length") === "0" || !request.body
      ? {}
      : await jsonBody(request, MAX_BODY_STOP);
  if (!isObject(body))
    return error(400, 'expected {"reason": "..."} or no body');
  const reason = body["reason"];
  if (
    reason !== undefined &&
    reason !== null &&
    (typeof reason !== "string" || reason.length > MAX_REASON)
  ) {
    return error(
      400,
      `reason must be text of at most ${MAX_REASON} characters`,
    );
  }
  return typeof reason === "string" && reason.trim() !== ""
    ? reason.trim()
    : null;
}

/// Puts the machines to sleep with a snapshot, all at once. One that fails is
/// logged; its next check sees the limit and stops it then.
async function stopAll(
  env: Env,
  labels: string[],
  limit: Limit,
): Promise<number> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return 0;
  const done = await Promise.allSettled(
    labels.map((label) => ns.get(ns.idFromName(label)).stop(limit)),
  );
  done.forEach((d, i) => {
    if (d.status === "rejected")
      report("cloud machine did not stop", d.reason, {
        label: labels[i],
        limit,
      });
  });
  return done.filter((d) => d.status === "fulfilled").length;
}

/// PUT /admin/cloud/stop: the switch for everyone. Every cloud machine sleeps
/// now and none wakes until DELETE. Answers `{ machines }`, how many stopped
/// here; the rest stop at their next check, within CHECK_MS.
export async function stopEveryone(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
): Promise<Response> {
  const reason = await stopReason(request);
  if (reason instanceof Response) return reason;
  // KV first, so a machine that wakes while the others stop is refused.
  await env.CONFIG.put(STOP_ALL_KEY, reason ?? "true");
  const rows = await env.DB.prepare("SELECT label FROM cloud_machines").all<{
    label: string;
  }>();
  const machines = await stopAll(
    env,
    rows.results.map((r) => r.label),
    "stopped_all",
  );
  await record(env, ctx, op, "cloud.stop_all", null, { reason, machines });
  return Response.json({ machines });
}

/// GET /admin/cloud/stop: whether the switch for everyone is on, and why.
/// `reason` is null when the operator gave none.
export async function stopState(env: Env): Promise<Response> {
  const reason = await readStoppedAll(env.CONFIG);
  return Response.json({ stopped: reason !== null, reason: reason || null });
}

/// The hold on one account's cloud machines, or null: for GET /admin/users/<id>.
export async function holdOf(
  env: Env,
  accountId: number,
): Promise<{ reason: string | null; held_at: number } | null> {
  return env.DB.prepare(
    "SELECT reason, held_at FROM cloud_holds WHERE account_id = ?",
  )
    .bind(accountId)
    .first<{ reason: string | null; held_at: number }>();
}

/// DELETE /admin/cloud/stop: lifts the switch. Machines wake as before, at a
/// device's knock or their owner's wake.
export async function resumeEveryone(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
): Promise<Response> {
  await env.CONFIG.delete(STOP_ALL_KEY);
  await record(env, ctx, op, "cloud.resume_all", null);
  return new Response(null, { status: 204 });
}

/// PUT /admin/users/<account_id>/cloud/stop: the switch for one account. Its
/// cloud machines sleep now and do not wake until DELETE; its flag stays.
export async function holdAccount(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  accountId: number,
): Promise<Response> {
  const reason = await stopReason(request);
  if (reason instanceof Response) return reason;
  if (
    !(await env.DB.prepare("SELECT 1 FROM accounts WHERE id = ?")
      .bind(accountId)
      .first())
  )
    return error(404, "no such account");
  await env.DB.prepare(
    `INSERT INTO cloud_holds (account_id, reason, held_at) VALUES (?1, ?2, ?3)
     ON CONFLICT (account_id) DO UPDATE SET reason = ?2, held_at = ?3`,
  )
    .bind(accountId, reason, now())
    .run();
  const rows = await env.DB.prepare(
    "SELECT label FROM cloud_machines WHERE account_id = ?",
  )
    .bind(accountId)
    .all<{ label: string }>();
  const machines = await stopAll(
    env,
    rows.results.map((r) => r.label),
    "held",
  );
  await record(env, ctx, op, "cloud.hold", accountId, { reason, machines });
  return Response.json({ machines });
}

/// DELETE /admin/users/<account_id>/cloud/stop: lifts it.
export async function releaseAccount(
  env: Env,
  ctx: ExecutionContext,
  op: Operator,
  accountId: number,
): Promise<Response> {
  const result = await env.DB.prepare(
    "DELETE FROM cloud_holds WHERE account_id = ?",
  )
    .bind(accountId)
    .run();
  if (result.meta.changes === 0)
    return error(404, "this account's cloud machines are not stopped");
  await record(env, ctx, op, "cloud.release", accountId);
  return new Response(null, { status: 204 });
}
