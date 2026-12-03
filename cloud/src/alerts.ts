// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Alerts about cloud machines, sent to the staff's phones through Arakun's
// ntfy server (ntfy.ts). The cron triggers run them; nothing here stops a
// machine.
//
// - Every 15 minutes: an alert when more cloud machines are awake at once than
//   the operator's number, and a notice when they are back under it; an alert
//   the first time in a UTC month that the month's awake hours pass theirs.
//   Alerts are high priority, so the phone buzzes.
// - Once a day: a summary of the month's awake hours, low priority.
//
// The numbers are KV `cloud_alerts`, JSON such as
// `{"monthHours": 100, "awakeAtOnce": 5}`; a missing or bad one is the default
// below. 0 turns that alert off.
//
// An alert that is still on is a KV key, so it is sent once, not every run.
// The key is written only after ntfy took the notice: a failed one is tried
// again on the next run.

import { monthOf } from "./cloud_meter";
import { ntfyConfigured, publish, type Notice } from "./ntfy";
import { GITHUB_LOGIN, type Env } from "./util";

export const ALERTS_KEY = "cloud_alerts";
const AWAKE_KEY = "alert:awake_at_once";
const monthKey = (month: string) => `alert:month_hours:${month}`;

export interface AlertNumbers {
  /// Awake hours of every account together in one UTC month.
  monthHours: number;
  /// Cloud machines awake at the same time.
  awakeAtOnce: number;
}

/// About $13 a month at Cloudflare's list prices, and five machines: well
/// above what the people let in use today, so an alert means a change.
export const DEFAULT_NUMBERS: AlertNumbers = { monthHours: 100, awakeAtOnce: 5 };

const HOUR_MS = 3_600_000;
/// How many accounts the summary names.
const TOP = 3;

/// What the alerts and the summary read, at one time.
export interface CloudFacts {
  /// The UTC month, such as `2026-12`.
  month: string;
  /// Awake time of every account this month.
  monthMs: number;
  /// Accounts with awake time this month.
  accounts: number;
  /// Cloud machines that exist.
  machines: number;
  /// Of those, awake now; null when their objects could not all be asked.
  awake: number | null;
  /// The accounts with the most awake time this month, most first.
  top: { name: string; ms: number }[];
}

export async function alertNumbers(kv: KVNamespace): Promise<AlertNumbers> {
  const given = await kv.get<Partial<Record<keyof AlertNumbers, unknown>>>(ALERTS_KEY, "json").catch(() => null);
  const pick = (key: keyof AlertNumbers): number => {
    const v = given !== null && typeof given === "object" ? given[key] : undefined;
    return typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : DEFAULT_NUMBERS[key];
  };
  return { monthHours: pick("monthHours"), awakeAtOnce: pick("awakeAtOnce") };
}

/// Reads the facts at `nowMs`. Each machine's object is asked whether it is
/// awake: the database does not know.
export async function cloudFacts(env: Env, nowMs: number): Promise<CloudFacts> {
  const month = monthOf(nowMs);
  const [total, top, labels] = await Promise.all([
    env.DB.prepare("SELECT COALESCE(SUM(awake_ms), 0) AS ms, COUNT(*) AS accounts FROM cloud_usage WHERE month = ? AND awake_ms > 0")
      .bind(month)
      .first<{ ms: number; accounts: number }>(),
    env.DB.prepare(
      `SELECT g.account_id, u.login, g.awake_ms FROM cloud_usage g LEFT JOIN accounts u ON u.id = g.account_id
       WHERE g.month = ? AND g.awake_ms > 0 ORDER BY g.awake_ms DESC, g.account_id LIMIT ${TOP}`,
    )
      .bind(month)
      .all<{ account_id: number; login: string | null; awake_ms: number }>(),
    env.DB.prepare("SELECT label FROM cloud_machines ORDER BY label").raw<[string]>(),
  ]);
  return {
    month,
    monthMs: total?.ms ?? 0,
    accounts: total?.accounts ?? 0,
    machines: labels.length,
    awake: await awakeCount(env, labels.map((r) => r[0])),
    top: top.results.map((r) => ({ name: accountName(r.account_id, r.login), ms: r.awake_ms })),
  };
}

async function awakeCount(env: Env, labels: string[]): Promise<number | null> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return 0;
  const states = await Promise.all(labels.map((l) => ns.get(ns.idFromName(l)).state().catch(() => undefined)));
  if (states.some((s) => s === undefined)) return null;
  return states.filter((s) => s?.running).length;
}

/// A GitHub login, or the account's number: an email sign-in has its address
/// for a login, and a notice never carries one.
function accountName(id: number, login: string | null): string {
  return login !== null && GITHUB_LOGIN.test(login) ? login : `account ${id}`;
}

export function hours(ms: number): string {
  return (ms / HOUR_MS).toFixed(1);
}

/// Sends an alert that has begun or ended since the last run.
export async function watchCloud(env: Env, facts: CloudFacts): Promise<void> {
  if (!ntfyConfigured(env)) return;
  const numbers = await alertNumbers(env.CONFIG);

  if (facts.awake !== null) {
    const over = numbers.awakeAtOnce > 0 && facts.awake > numbers.awakeAtOnce;
    const raised = (await env.CONFIG.get(AWAKE_KEY)) !== null;
    if (over && !raised) {
      const sent = await publish(env, {
        title: "Too many cloud machines awake",
        message: `${facts.awake} are awake at once, more than ${numbers.awakeAtOnce}. They keep running; stop them in the admin panel if this is wrong.`,
        priority: 4,
        tags: ["warning"],
      });
      if (sent) await env.CONFIG.put(AWAKE_KEY, String(facts.awake));
    } else if (!over && raised) {
      const sent = await publish(env, {
        title: "Cloud machines back under the limit",
        message: `${facts.awake} are awake now, back under ${numbers.awakeAtOnce}.`,
        priority: 3,
        tags: ["white_check_mark"],
      });
      if (sent) await env.CONFIG.delete(AWAKE_KEY);
    }
  }

  const limitMs = numbers.monthHours * HOUR_MS;
  if (limitMs > 0 && facts.monthMs > limitMs && (await env.CONFIG.get(monthKey(facts.month))) === null) {
    const sent = await publish(env, {
      title: "Cloud awake hours over the month's limit",
      message: `${hours(facts.monthMs)} hours in ${facts.month}, more than ${numbers.monthHours}. Most: ${topText(facts)}. Nothing was stopped.`,
      priority: 4,
      tags: ["warning"],
    });
    // Kept past the month's end, then gone with it.
    if (sent) await env.CONFIG.put(monthKey(facts.month), "1", { expirationTtl: 40 * 86_400 });
  }
}

/// The daily summary.
export function summary(facts: CloudFacts): Notice {
  const awake = facts.awake === null ? "unknown how many" : String(facts.awake);
  const lines = [
    `${hours(facts.monthMs)} awake hours this month, by ${facts.accounts} ${facts.accounts === 1 ? "account" : "accounts"}.`,
    `${facts.machines} cloud ${facts.machines === 1 ? "machine" : "machines"}, ${awake} awake now.`,
  ];
  if (facts.top.length > 0) lines.push(`Most: ${topText(facts)}.`);
  return { title: `Cloud, ${facts.month}`, message: lines.join("\n"), priority: 2, tags: ["bar_chart"] };
}

function topText(facts: CloudFacts): string {
  return facts.top.length === 0 ? "none" : facts.top.map((t) => `${t.name} ${hours(t.ms)} h`).join(", ");
}

/// The daily run: the summary, then the alerts.
export async function dailyCloud(env: Env, nowMs: number): Promise<void> {
  if (!ntfyConfigured(env)) return;
  const facts = await cloudFacts(env, nowMs);
  await publish(env, summary(facts));
  await watchCloud(env, facts);
}

/// The 15-minute run: the alerts only.
export async function checkCloud(env: Env, nowMs: number): Promise<void> {
  if (!ntfyConfigured(env)) return;
  await watchCloud(env, await cloudFacts(env, nowMs));
}
