// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Workers metrics in PostHog. Cloudflare exports Workers logs over OTLP but not
// their metrics, so every five minutes the cron reads them from the GraphQL
// Analytics API, for every Worker in the account, and posts them to PostHog's
// OTLP metrics endpoint. Off until CF_ANALYTICS_TOKEN, CF_ACCOUNT_ID and
// POSTHOG_TOKEN are all set.

import type { Env } from "./util";
import { log } from "./telemetry";

/// How often the cron runs, and so the window each run reports.
export const METRICS_WINDOW_MS = 5 * 60_000;
/// Analytics data lands a few minutes late: each run reports the window that
/// ended this long ago, so it is complete when read.
const LAG_MS = 5 * 60_000;

const QUERY = `query($account: String!, $start: Time!, $end: Time!) {
  viewer { accounts(filter: { accountTag: $account }) {
    workersInvocationsAdaptive(limit: 10000, filter: { datetime_geq: $start, datetime_lt: $end }) {
      dimensions { scriptName status }
      sum { requests errors subrequests }
      quantiles { cpuTimeP50 cpuTimeP99 wallTimeP50 wallTimeP99 }
    }
  } }
}`;

export interface InvocationRow {
  dimensions: { scriptName: string; status: string };
  sum: { requests: number; errors: number; subrequests: number };
  quantiles: { cpuTimeP50: number; cpuTimeP99: number; wallTimeP50: number; wallTimeP99: number };
}

/// The window a run at `scheduledTime` reports: five whole minutes, ending
/// LAG_MS before the run's slot.
export function metricsWindow(scheduledTime: number): { start: number; end: number } {
  const end = Math.floor(scheduledTime / METRICS_WINDOW_MS) * METRICS_WINDOW_MS - LAG_MS;
  return { start: end - METRICS_WINDOW_MS, end };
}

export async function sendWorkerMetrics(env: Env, scheduledTime: number): Promise<void> {
  if (!env.CF_ANALYTICS_TOKEN || !env.CF_ACCOUNT_ID || !env.POSTHOG_TOKEN) return;
  const window = metricsWindow(scheduledTime);
  const rows = await readInvocations(env.CF_ANALYTICS_TOKEN, env.CF_ACCOUNT_ID, window);
  if (rows.length === 0) return;
  const host = env.POSTHOG_HOST ?? "https://us.i.posthog.com";
  const res = await fetch(`${host}/i/v1/metrics`, {
    method: "POST",
    headers: { authorization: `Bearer ${env.POSTHOG_TOKEN}`, "content-type": "application/json" },
    body: JSON.stringify(otlpMetrics(rows, window)),
  });
  if (!res.ok) log.error("metrics: PostHog answered an error", { status: res.status, body: (await res.text()).slice(0, 200) });
}

async function readInvocations(token: string, account: string, window: { start: number; end: number }): Promise<InvocationRow[]> {
  const res = await fetch("https://api.cloudflare.com/client/v4/graphql", {
    method: "POST",
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    body: JSON.stringify({
      query: QUERY,
      variables: { account, start: new Date(window.start).toISOString(), end: new Date(window.end).toISOString() },
    }),
  });
  const body = (await res.json().catch(() => null)) as {
    data?: { viewer?: { accounts?: { workersInvocationsAdaptive?: InvocationRow[] }[] } };
    errors?: { message: string }[] | null;
  } | null;
  if (!res.ok || !body || body.errors?.length) {
    log.error("metrics: Cloudflare analytics answered an error", { status: res.status, errors: body?.errors?.map((e) => e.message).join("; ") ?? "" });
    return [];
  }
  return body.data?.viewer?.accounts?.[0]?.workersInvocationsAdaptive ?? [];
}

type Attr = { key: string; value: { stringValue: string } };
type Point = { attributes: Attr[]; startTimeUnixNano: string; timeUnixNano: string; asInt?: string; asDouble?: number };

const attr = (key: string, value: string): Attr => ({ key, value: { stringValue: value } });
const nanos = (ms: number) => `${BigInt(ms) * 1_000_000n}`;

/// The rows as an OTLP/JSON metrics request: one resource per Worker, named
/// in `service.name` as its exported logs are, and the status on each point.
/// Counts are delta sums over the window; times are gauges in microseconds.
export function otlpMetrics(rows: InvocationRow[], window: { start: number; end: number }) {
  const byWorker = new Map<string, InvocationRow[]>();
  for (const row of rows) {
    const list = byWorker.get(row.dimensions.scriptName) ?? [];
    list.push(row);
    byWorker.set(row.dimensions.scriptName, list);
  }
  const span = { startTimeUnixNano: nanos(window.start), timeUnixNano: nanos(window.end) };
  const point = (row: InvocationRow): Omit<Point, "asInt" | "asDouble"> => ({ attributes: [attr("cloudflare.worker.status", row.dimensions.status)], ...span });
  const count = (name: string, unit: string, pick: (r: InvocationRow) => number, list: InvocationRow[]) => ({
    name,
    unit,
    sum: { aggregationTemporality: 1, isMonotonic: true, dataPoints: list.map((r) => ({ ...point(r), asInt: `${Math.round(pick(r))}` })) },
  });
  const gauge = (name: string, pick: (r: InvocationRow) => number, list: InvocationRow[]) => ({
    name,
    unit: "us",
    gauge: { dataPoints: list.map((r) => ({ ...point(r), asDouble: pick(r) })) },
  });
  return {
    resourceMetrics: [...byWorker].map(([worker, list]) => ({
      resource: { attributes: [attr("service.name", worker), attr("cloud.provider", "cloudflare")] },
      scopeMetrics: [
        {
          scope: { name: "arakun-cloud/cf_metrics" },
          metrics: [
            count("cloudflare.workers.requests", "{request}", (r) => r.sum.requests, list),
            count("cloudflare.workers.errors", "{request}", (r) => r.sum.errors, list),
            count("cloudflare.workers.subrequests", "{request}", (r) => r.sum.subrequests, list),
            gauge("cloudflare.workers.cpu_time.p50", (r) => r.quantiles.cpuTimeP50, list),
            gauge("cloudflare.workers.cpu_time.p99", (r) => r.quantiles.cpuTimeP99, list),
            gauge("cloudflare.workers.wall_time.p50", (r) => r.quantiles.wallTimeP50, list),
            gauge("cloudflare.workers.wall_time.p99", (r) => r.quantiles.wallTimeP99, list),
          ],
        },
      ],
    })),
  };
}
