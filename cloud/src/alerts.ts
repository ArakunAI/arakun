// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Alerts about cloud machines, sent to the staff's phones through Pushover
// (pushover.ts) and to the Discord webhook connected in the admin panel
// (discord_alerts.ts). The cron triggers run them; nothing here stops a
// machine.
//
// - Every 15 minutes: an alert when more cloud machines are awake at once than
//   the operator's number, and a notice when they are back under it; an alert
//   the first time in a UTC month that the month's awake hours pass theirs.
//   Alerts are high priority, so they sound even in quiet hours.
// - Once a day: a summary of the month's awake hours, quiet, on phones only.
//
// The numbers are KV `cloud_alerts`, JSON such as
// `{"monthHours": 100, "awakeAtOnce": 5}`; a missing or bad one is the default
// below. 0 turns that alert off.
//
// A notice shows on a lock screen and stays on the phone, so it carries totals
// only, never an account: the detail is behind the link to the admin panel,
// which needs a sign-in.
//
// An alert that is still on is a KV key, so it is sent once, not every run.
// Pushover and Discord have keys of their own, written only after each took the
// notice: a failed one is tried again on the next run.

import { monthOf } from "./cloud_meter";
import { SENT_PREFIX, discord, panelUrl } from "./discord_alerts";
import { publish, pushoverConfigured, type Notice } from "./pushover";
import type { Env } from "./util";

export const ALERTS_KEY = "cloud_alerts";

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
/// The admin panel's page that shows each machine and its account.
const MACHINES_PAGE = "/machines";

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
  const [total, labels] = await Promise.all([
    env.DB.prepare("SELECT COALESCE(SUM(awake_ms), 0) AS ms, COUNT(*) AS accounts FROM cloud_usage WHERE month = ? AND awake_ms > 0")
      .bind(month)
      .first<{ ms: number; accounts: number }>(),
    env.DB.prepare("SELECT label FROM cloud_machines ORDER BY label").raw<[string]>(),
  ]);
  return {
    month,
    monthMs: total?.ms ?? 0,
    accounts: total?.accounts ?? 0,
    machines: labels.length,
    awake: await awakeCount(env, labels.map((r) => r[0])),
  };
}

async function awakeCount(env: Env, labels: string[]): Promise<number | null> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return 0;
  const states = await Promise.all(labels.map((l) => ns.get(ns.idFromName(l)).state().catch(() => undefined)));
  if (states.some((s) => s === undefined)) return null;
  return states.filter((s) => s?.running).length;
}

/// Where a notice's tap goes: the admin panel, behind its sign-in. Without
/// ADMIN_URL the notice has no link.
function detailLink(env: Env): { url?: string } {
  const url = panelUrl(env, MACHINES_PAGE);
  return url ? { url } : {};
}

export function hours(ms: number): string {
  return (ms / HOUR_MS).toFixed(1);
}

/// Where the alerts go. Each place keeps its own keys, so one that failed is
/// tried again without the other hearing twice.
interface Place {
  prefix: string;
  send(notice: Notice): Promise<boolean>;
}

async function places(env: Env): Promise<Place[]> {
  const to: Place[] = [];
  if (pushoverConfigured(env)) to.push({ prefix: "alert:", send: (n) => publish(env, n) });
  const chat = await discord(env);
  if (chat?.kinds.cloud) {
    to.push({
      prefix: SENT_PREFIX,
      send: (n) => chat.post({ title: n.title, text: n.message, page: MACHINES_PAGE, tone: n.priority > 0 ? "error" : "quiet" }),
    });
  }
  return to;
}

/// Sends the alerts that have begun or ended since the last run.
export async function watchCloud(env: Env, facts: CloudFacts): Promise<void> {
  const numbers = await alertNumbers(env.CONFIG);
  for (const place of await places(env)) await watchFor(env, facts, numbers, place);
}

async function watchFor(env: Env, facts: CloudFacts, numbers: AlertNumbers, { prefix, send }: Place): Promise<void> {
  const awakeKey = `${prefix}awake_at_once`;
  if (facts.awake !== null) {
    const over = numbers.awakeAtOnce > 0 && facts.awake > numbers.awakeAtOnce;
    const raised = (await env.CONFIG.get(awakeKey)) !== null;
    if (over && !raised) {
      const sent = await send({
        title: "Too many cloud machines awake",
        message: `${facts.awake} are awake at once, more than ${numbers.awakeAtOnce}. They keep running; stop them in the admin panel if this is wrong.`,
        priority: 1,
        ...detailLink(env),
      });
      if (sent) await env.CONFIG.put(awakeKey, String(facts.awake));
    } else if (!over && raised) {
      const sent = await send({
        title: "Cloud machines back under the limit",
        message: `${facts.awake} are awake now, back under ${numbers.awakeAtOnce}.`,
        priority: 0,
        ...detailLink(env),
      });
      if (sent) await env.CONFIG.delete(awakeKey);
    }
  }

  const monthKey = `${prefix}month_hours:${facts.month}`;
  const limitMs = numbers.monthHours * HOUR_MS;
  if (limitMs > 0 && facts.monthMs > limitMs && (await env.CONFIG.get(monthKey)) === null) {
    const sent = await send({
      title: "Cloud awake hours over the month's limit",
      message: `${hours(facts.monthMs)} hours in ${facts.month}, more than ${numbers.monthHours}, by ${accountsText(facts.accounts)}. Nothing was stopped.`,
      priority: 1,
      ...detailLink(env),
    });
    // Kept past the month's end, then gone with it.
    if (sent) await env.CONFIG.put(monthKey, "1", { expirationTtl: 40 * 86_400 });
  }
}

/// The daily summary.
export function summary(env: Env, facts: CloudFacts): Notice {
  const awake = facts.awake === null ? "unknown how many" : String(facts.awake);
  const lines = [
    `${hours(facts.monthMs)} awake hours this month, by ${accountsText(facts.accounts)}.`,
    `${facts.machines} cloud ${facts.machines === 1 ? "machine" : "machines"}, ${awake} awake now.`,
  ];
  return { title: `Cloud, ${facts.month}`, message: lines.join("\n"), priority: -1, ...detailLink(env) };
}

function accountsText(n: number): string {
  return `${n} ${n === 1 ? "account" : "accounts"}`;
}

/// The daily run: the summary, on phones only, then the alerts.
export async function dailyCloud(env: Env, nowMs: number): Promise<void> {
  if ((await places(env)).length === 0) return;
  const facts = await cloudFacts(env, nowMs);
  await publish(env, summary(env, facts));
  await watchCloud(env, facts);
}

/// The 15-minute run: the alerts only.
export async function checkCloud(env: Env, nowMs: number): Promise<void> {
  if ((await places(env)).length === 0) return;
  await watchCloud(env, await cloudFacts(env, nowMs));
}
