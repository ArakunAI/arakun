// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The watch on the total awake time of every cloud machine, posted to the
// staff channel (STAFF_WEBHOOK). Nothing here stops a machine: the operator
// reads it and decides (cloud/README.md, "Watching the cloud").
//
// - Once a day (SUMMARY_CRON): the UTC month's awake hours so far, what was
//   added since the summary before, on how many accounts, how many machines
//   there are and how many are awake, and the three accounts that used most.
// - Every 15 minutes (WATCH_CRON): an alert when the month's total passes
//   the operator's number, once a month, and when more machines than their
//   number are awake at once, again once they are back under it.
//
// The operator's numbers are the KV key `cloud_alerts`:
// `{"month_hours": 300, "awake": 10}`, either or both; a missing or bad one
// alerts on nothing. What was posted is the KV key `cloud_watch`, so an alert
// goes once per crossing and the summary knows yesterday's total. Posts carry
// counts, GitHub logins and account IDs only, as the staff channel's other
// posts do.

import { postToWebhook } from "./access_requests";
import { monthOf } from "./cloud_meter";
import { GITHUB_LOGIN, type Env } from "./util";

export const ALERTS_KEY = "cloud_alerts";
export const WATCH_KEY = "cloud_watch";
/// The cron triggers of wrangler.toml that run these. The summary shares the
/// daily one with linear_keep.ts.
export const SUMMARY_CRON = "17 4 * * *";
export const WATCH_CRON = "*/15 * * * *";

const HOUR_MS = 3_600_000;
/// The accounts the summary names.
const TOP = 3;

/// The operator's numbers; null alerts on nothing.
interface Alerts {
  monthHours: number | null;
  awake: number | null;
}

/// What was posted, kept between runs. An alert keeps the number it was at,
/// so a new number from the operator alerts again.
interface Memory {
  /// The month `month_alerted_over` is about.
  month?: string;
  /// The operator's number of hours the month's total passed, once posted.
  month_alerted_over?: number;
  /// Set while more machines than this number are awake and that was posted.
  awake_alerted_over?: number;
  /// The month's total at the last summary that went out, and its UTC day.
  summary?: { month: string; ms: number; day?: string };
}

/// How many cloud machines run now.
export type AwakeCount = () => Promise<number>;

export async function summary(env: Env, now: number, awake: AwakeCount = () => awakeMachines(env, now)): Promise<void> {
  const webhook = env.STAFF_WEBHOOK;
  if (!webhook) return;
  const month = monthOf(now);
  const [alerts, memory, rows, machines, awakeNow] = await Promise.all([
    alertsOf(env.CONFIG),
    memoryOf(env.CONFIG),
    env.DB.prepare(
      `SELECT g.account_id, u.login, g.awake_ms FROM cloud_usage g LEFT JOIN accounts u ON u.id = g.account_id
       WHERE g.month = ? AND g.awake_ms > 0 ORDER BY g.awake_ms DESC, g.account_id`,
    )
      .bind(month)
      .all<{ account_id: number; login: string | null; awake_ms: number }>(),
    env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_machines").first<number>("n"),
    awake(),
  ]);
  const total = rows.results.reduce((sum, r) => sum + r.awake_ms, 0);
  const day = new Date(now).toISOString().slice(0, 10);
  const yesterday = new Date(now - 86_400_000).toISOString().slice(0, 10);
  // Named by its day when a dropped summary came between.
  const last = memory.summary;
  const since = last?.month === month ? ` (+${hours(total - last.ms)} since ${!last.day || last.day === yesterday ? "yesterday" : last.day})` : "";
  const lines = [
    `**Cloud time, ${month} so far:** ${hours(total)} awake hours${since} on ${count(rows.results.length, "account")}. ${count(machines ?? 0, "cloud machine")}, ${awakeNow} awake now.`,
  ];
  // The first summary of a month has the last hours of the one before.
  const before = memory.summary;
  if (before && before.month !== month) {
    const ended = await monthTotal(env, before.month);
    lines.push(`${before.month} ended at ${hours(ended)} awake hours (+${hours(ended - before.ms)} after the last summary).`);
  }
  const top = rows.results.slice(0, TOP).map((r) => `${r.login !== null && GITHUB_LOGIN.test(r.login) ? `\`${r.login}\`` : `account ${r.account_id}`} ${hours(r.awake_ms)} h`);
  if (top.length) lines.push(`Most this month: ${top.join(", ")}.`);
  lines.push(alertsText(alerts));
  // The total is kept only once a summary with it went out, so a dropped one
  // loses no hours from the next.
  if (await postToWebhook(webhook, "staff", lines)) await env.CONFIG.put(WATCH_KEY, JSON.stringify({ ...memory, summary: { month, ms: total, day } } satisfies Memory));
}

export async function watch(env: Env, now: number, awake: AwakeCount = () => awakeMachines(env, now)): Promise<void> {
  const webhook = env.STAFF_WEBHOOK;
  if (!webhook) return;
  const alerts = await alertsOf(env.CONFIG);
  if (alerts.monthHours === null && alerts.awake === null) return;
  const memory = await memoryOf(env.CONFIG);
  const next: Memory = { ...memory };
  // A change is kept only once Discord took its post, so one it dropped
  // posts again on the next run.
  const say = (line: string) => postToWebhook(webhook, "staff", [line]);

  if (alerts.monthHours !== null) {
    const month = monthOf(now);
    if (next.month !== month) {
      next.month = month;
      delete next.month_alerted_over;
    }
    if (next.month_alerted_over !== alerts.monthHours) {
      const total = await monthTotal(env, month);
      if (total > alerts.monthHours * HOUR_MS && (await say(`**Cloud time:** ${hours(total)} awake hours in ${month}, past the alert at ${alerts.monthHours}. Nothing was stopped.`))) {
        next.month_alerted_over = alerts.monthHours;
      }
    }
  }

  if (alerts.awake !== null) {
    const n = await awake();
    if (n > alerts.awake) {
      if (next.awake_alerted_over !== alerts.awake && (await say(`**Cloud machines:** ${n} awake at once, past the alert at ${alerts.awake}. Nothing was stopped.`))) {
        next.awake_alerted_over = alerts.awake;
      }
    } else if (next.awake_alerted_over !== undefined) {
      // A number the operator moved past the count clears it quietly:
      // nothing went to sleep.
      if (next.awake_alerted_over !== alerts.awake || (await say(`**Cloud machines:** ${n} awake now, back at or under the alert at ${alerts.awake}.`))) {
        delete next.awake_alerted_over;
      }
    }
  }

  // Kept only when it changed: KV takes few writes, and most runs change nothing.
  if (JSON.stringify(next) !== JSON.stringify(memory)) await env.CONFIG.put(WATCH_KEY, JSON.stringify(next));
}

/// The awake time of every account in a UTC month.
async function monthTotal(env: Env, month: string): Promise<number> {
  return (await env.DB.prepare("SELECT COALESCE(SUM(awake_ms), 0) AS ms FROM cloud_usage WHERE month = ?").bind(month).first<number>("ms")) ?? 0;
}

/// The machines with a live cloud session: each start makes one and each
/// sleep ends it (cloud_machine.ts), and a machine that stopped by itself
/// loses it at its next check, within 5 minutes. Read from D1 rather than by
/// asking each machine's object: a call to the object counts as activity and
/// would keep putting off Cloudflare's backstop stop (BACKSTOP_MS).
export async function awakeMachines(env: Env, now = Date.now()): Promise<number> {
  return (
    (await env.DB.prepare("SELECT COUNT(DISTINCT machine_label) AS n FROM sessions WHERE kind = 'cloud' AND expires_at > ?")
      .bind(Math.floor(now / 1000))
      .first<number>("n")) ?? 0
  );
}

async function alertsOf(kv: KVNamespace): Promise<Alerts> {
  let v: unknown = null;
  try {
    v = JSON.parse((await kv.get(ALERTS_KEY)) ?? "null");
  } catch {
    // Bad JSON alerts on nothing, like no key.
  }
  const num = (key: string): number | null => {
    const n = v !== null && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>)[key] : undefined;
    return typeof n === "number" && Number.isFinite(n) && n > 0 ? n : null;
  };
  return { monthHours: num("month_hours"), awake: num("awake") };
}

async function memoryOf(kv: KVNamespace): Promise<Memory> {
  try {
    const v = JSON.parse((await kv.get(WATCH_KEY)) ?? "{}") as unknown;
    return v !== null && typeof v === "object" && !Array.isArray(v) ? (v as Memory) : {};
  } catch {
    return {};
  }
}

function alertsText(a: Alerts): string {
  const parts = [a.monthHours !== null ? `${count(a.monthHours, "hour")} this month` : null, a.awake !== null ? `${count(a.awake, "machine")} awake at once` : null].filter((p) => p !== null);
  return parts.length ? `Alerts at ${parts.join(" and ")}.` : `No alerts are set (KV \`${ALERTS_KEY}\`).`;
}

/// Hours to a tenth.
function hours(ms: number): string {
  return (ms / HOUR_MS).toFixed(1);
}

function count(n: number, noun: string): string {
  return `${n} ${noun}${n === 1 ? "" : "s"}`;
}
