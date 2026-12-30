// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Metering of cloud machines by awake time, times the rate of the size they run
// at (cloud_size.ts). The clock runs from a container's start to the stop after
// its snapshot, and not while it sleeps on one. The
// machine's object (cloud_machine.ts) adds what ran to `cloud_usage` at every
// check and at the sleep, and stops the container at the first limit it meets:
//
//   stopped_all     the operator stopped every cloud machine (KV `cloud_stopped`)
//   held            the operator stopped this account's (`cloud_holds`)
//   allowance_used  the account used its plan's hours for this UTC month
//   task_cap        one task ran its run limit: a task is one stretch
//                   awake, from a wake to the sleep
//
// The first three keep the machine asleep until they lift. After the task cap a
// device that knocks does not wake it, or a phone left open would start the
// next task at once; the owner wakes it with POST /cloud/machines/<label>/wake.
//
// The allowance comes from the account's plan (relay/limits.ts), so KV moves
// it without a deploy. It is the account's, not each machine's: machines awake
// at once draw on the same hours, and each stops when the month is used. The
// run limit is the owner's choice for each machine (RUN_LIMITS, or none), kept
// on the machine's object; until they choose, it is the plan's
// `cloudTaskMinutes`. With none, only the allowance ends a task.

import { planFor } from "./relay/limits";
import { hex, now as nowSeconds, type Env } from "./util";
import { report } from "./telemetry";

export type Limit = "stopped_all" | "held" | "allowance_used" | "task_cap";

/// The run limits an owner may choose for a machine, in minutes. Null, also
/// allowed, is no limit.
export const RUN_LIMITS: readonly number[] = [60, 120, 240, 480];

/// A machine's run limit: minutes, null for none, or undefined while the owner
/// has not chosen and the plan's applies.
export type RunLimit = number | null | undefined;

/// Whether `v` is a run limit an owner may choose.
export function isRunLimit(v: unknown): v is number | null {
  return v === null || (typeof v === "number" && RUN_LIMITS.includes(v));
}

/// What the owner reads when the account starts cloud machines too often.
export const TOO_OFTEN_TEXT = "Too many starts of cloud environments this minute. Try again in a minute.";

/// Counts one start of a cloud machine of the account on CLOUD_MACHINE_LIMIT:
/// true while under it, false past it, and "error" when it cannot be asked.
/// Each start costs a container's boot and a snapshot's restore, so a script
/// that loops on them is stopped here rather than by the allowance.
export async function countStart(env: Env, accountId: number): Promise<boolean | "error"> {
  try {
    return (await env.CLOUD_MACHINE_LIMIT.limit({ key: String(accountId) })).success;
  } catch (e) {
    report("cloud machine limit failed", e);
    return "error";
  }
}

/// The KV key of the switch for everyone: any text stops every cloud machine
/// and is the reason shown; `true` stops them with none.
export const STOP_ALL_KEY = "cloud_stopped";

const MINUTE_MS = 60_000;
/// How long the notice about a stop stays up unread.
const NOTICE_DAYS = 7;

/// What the account may still use, and whether the operator stopped it.
export interface Budget {
  /// Why every cloud machine is stopped, or null while they may run.
  stoppedAll: string | null;
  /// Whether this account's are stopped, and why (the reason may be null).
  held: { reason: string | null } | null;
  /// The UTC month, such as `2026-11`.
  month: string;
  allowanceMs: number;
  usedMs: number;
  /// How long one task may run, or null for no limit.
  taskCapMs: number | null;
  /// Whether the owner chose the run limit, rather than the plan setting it.
  taskCapChosen: boolean;
  /// The rates of the account's cloud machines together (cloud_size.ts): how
  /// fast they use the allowance when all are awake.
  rate: number;
}

/// The UTC month of a time in Unix milliseconds, such as `2026-11`.
export function monthOf(t: number): string {
  return new Date(t).toISOString().slice(0, 7);
}

/// When the UTC month after `t` begins, in Unix milliseconds.
export function nextMonthStart(t: number): number {
  const d = new Date(t);
  return Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + 1, 1);
}

/// The milliseconds between `from` and `to` in each UTC month they cross, so
/// a container awake at midnight on the 1st counts in both months.
export function byMonth(from: number, to: number): [string, number][] {
  const out: [string, number][] = [];
  let at = from;
  while (at < to) {
    const end = Math.min(to, nextMonthStart(at));
    out.push([monthOf(at), end - at]);
    at = end;
  }
  return out;
}

/// Adds the time awake between `from` and `to` to the account's months, as the
/// hours of the allowance it used at `rate`.
export async function addAwake(env: Env, accountId: number, from: number, to: number, rate = 1): Promise<void> {
  const parts = byMonth(from, to);
  if (parts.length === 0) return;
  await env.DB.batch(
    parts.map(([month, ms]) =>
      env.DB.prepare(
        `INSERT INTO cloud_usage (account_id, month, awake_ms) VALUES (?1, ?2, ?3)
         ON CONFLICT (account_id, month) DO UPDATE SET awake_ms = awake_ms + ?3`,
      ).bind(accountId, month, ms * rate),
    ),
  );
}

/// Why the operator stopped every cloud machine, or null while they may run.
export async function stoppedAll(kv: KVNamespace): Promise<string | null> {
  return stopReason(await kv.get(STOP_ALL_KEY).catch(() => null));
}

/// The stop reason in the switch's KV text, "" for none given, or null while
/// machines may run.
export function stopReason(text: string | null): string | null {
  if (text === null || text === "" || text === "false") return null;
  return text === "true" ? "" : text;
}

/// The account's budget at `now` (Unix milliseconds) under its plan, with a
/// machine's run limit when it has one.
export async function budgetOf(env: Env, accountId: number, plan: string, now: number, runLimit?: RunLimit): Promise<Budget> {
  const month = monthOf(now);
  const [all, limits, rows] = await Promise.all([
    stoppedAll(env.CONFIG),
    planFor(env.CONFIG, plan),
    env.DB.batch([
      env.DB.prepare("SELECT awake_ms FROM cloud_usage WHERE account_id = ? AND month = ?").bind(accountId, month),
      env.DB.prepare("SELECT reason FROM cloud_holds WHERE account_id = ?").bind(accountId),
      env.DB.prepare("SELECT COALESCE(SUM(rate), 0) AS n FROM cloud_machines WHERE account_id = ?").bind(accountId),
    ]),
  ]);
  const used = (rows[0]!.results[0] as { awake_ms: number } | undefined)?.awake_ms ?? 0;
  const hold = rows[1]!.results[0] as { reason: string | null } | undefined;
  const rate = (rows[2]!.results[0] as { n: number } | undefined)?.n ?? 0;
  return {
    stoppedAll: all,
    held: hold ? { reason: hold.reason } : null,
    month,
    allowanceMs: limits.cloudMinutes * MINUTE_MS,
    usedMs: used,
    taskCapMs: runLimit === undefined ? limits.cloudTaskMinutes * MINUTE_MS : runLimit === null ? null : runLimit * MINUTE_MS,
    taskCapChosen: runLimit !== undefined,
    rate,
  };
}

/// The first limit the budget meets with `taskMs` run in this task, or null.
export function limitOf(b: Budget, taskMs: number): Limit | null {
  if (b.stoppedAll !== null) return "stopped_all";
  if (b.held) return "held";
  if (b.usedMs >= b.allowanceMs) return "allowance_used";
  if (b.taskCapMs !== null && taskMs >= b.taskCapMs) return "task_cap";
  return null;
}

/// How long the machine may still run before it meets a limit, in real time.
/// What is left of the allowance goes at the rates of all the account's
/// machines, as if all were awake: each checks soon enough that together they
/// stop on time.
export function msLeft(b: Budget, taskMs: number): number {
  const allowance = (b.allowanceMs - b.usedMs) / Math.max(1, b.rate);
  return Math.max(0, b.taskCapMs === null ? allowance : Math.min(allowance, b.taskCapMs - taskMs));
}

/// What the owner reads about a stop: on a refused wake, and in a notice. A
/// task cap is one machine's, so its sentence starts with the machine's name.
export function limitText(limit: Limit, b: Budget, name = "The cloud environment"): string {
  switch (limit) {
    case "stopped_all":
      return `Cloud environments are stopped for now${b.stoppedAll ? `: ${b.stoppedAll}` : "."}`;
    case "held":
      return `The operator stopped this account's cloud environments${b.held?.reason ? `: ${b.held.reason}` : "."}`;
    case "allowance_used":
      return `This account used its ${hours(b.allowanceMs)} of cloud time for this month. Cloud environments can run again on ${new Date(nextMonthStart(Date.parse(`${b.month}-01T00:00:00Z`))).toISOString().slice(0, 10)}.`;
    case "task_cap":
      // No limit now, but it stopped at one chosen before.
      if (b.taskCapMs === null) return `${name} stopped at its run limit. Wake it to go on.`;
      if (b.taskCapChosen) return `${name} stopped after ${hours(b.taskCapMs)}, the run limit chosen for it. Wake it to go on.`;
      return `${name} stopped after ${hours(b.taskCapMs)}, the most one task may run. Wake it to go on.`;
  }
}

/// A limit as people say it: whole minutes under an hour, else hours to a tenth.
function hours(ms: number): string {
  if (ms < 3_600_000) {
    const m = Math.round(ms / MINUTE_MS);
    return m === 1 ? "1 minute" : `${m} minutes`;
  }
  const h = Math.round((ms / 3_600_000) * 10) / 10;
  return h === 1 ? "1 hour" : `${h} hours`;
}

/// Tells the owner why their machine stopped, for the stops they did not ask
/// for and may not be watching: the task cap, named for the machine `name`,
/// and the allowance. The allowance stops every machine of the account, so
/// its notice goes once while an unexpired one says the same. The operator
/// writes their own notice when they stop someone.
export async function noticeStop(env: Env, accountId: number, limit: Limit, b: Budget, name: string): Promise<void> {
  if (limit === "task_cap") await addNotice(env, accountId, limitText(limit, b, name));
  else if (limit === "allowance_used") await addNotice(env, accountId, limitText(limit, b), { once: true });
}

/// A notice for one account that goes after a week. With `once`, none is
/// added while an unexpired notice of the account has the same text: one
/// statement, so machines that stop together add one.
export async function addNotice(env: Env, accountId: number, text: string, opts: { once?: boolean } = {}): Promise<void> {
  const t = nowSeconds();
  const id = hex(crypto.getRandomValues(new Uint8Array(16)));
  const insert = opts.once
    ? env.DB.prepare(
        `INSERT INTO notices (id, account_id, text, url, created_at, expires_at)
         SELECT ?1, ?2, ?3, NULL, ?4, ?5
         WHERE NOT EXISTS (SELECT 1 FROM notices WHERE account_id = ?2 AND text = ?3 AND expires_at > ?4)`,
      )
    : env.DB.prepare("INSERT INTO notices (id, account_id, text, url, created_at, expires_at) VALUES (?1, ?2, ?3, NULL, ?4, ?5)");
  await insert.bind(id, accountId, text, t, t + NOTICE_DAYS * 86_400).run();
}

/// Like `stoppedAll`, but a failed KV read throws rather than counting as no
/// stop: the admin panel must not show an unknown state as off.
export async function readStoppedAll(kv: KVNamespace): Promise<string | null> {
  return stopReason(await kv.get(STOP_ALL_KEY));
}
