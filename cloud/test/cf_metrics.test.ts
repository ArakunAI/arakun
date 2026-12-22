// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, createScheduledController, env, waitOnExecutionContext } from "cloudflare:test";
import { afterEach, describe, expect, it, vi } from "vitest";
import { metricsWindow, type InvocationRow, type otlpMetrics } from "../src/cf_metrics";
import { METRICS_CRON } from "../src/crons";
import worker from "../src/index";
import type { Env } from "../src/util";

const row = (scriptName: string, status: string, requests: number): InvocationRow => ({
  dimensions: { scriptName, status },
  sum: { requests, errors: status === "success" ? 0 : requests, subrequests: 2 },
  quantiles: { cpuTimeP50: 1137, cpuTimeP99: 6988, wallTimeP50: 1314.5, wallTimeP99: 67180 },
});

/// Fakes Cloudflare's GraphQL API with `rows` and PostHog's OTLP endpoint;
/// returns what each was sent.
function fakes(rows: InvocationRow[]) {
  const sent = {
    graphql: [] as { auth: string | null; body: { variables: unknown } }[],
    posthog: [] as { auth: string | null; body: ReturnType<typeof otlpMetrics> }[],
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = new Request(input).url;
    const auth = new Headers(init?.headers).get("authorization");
    const body = JSON.parse(String(init?.body));
    if (url === "https://api.cloudflare.com/client/v4/graphql") {
      sent.graphql.push({ auth, body });
      return Response.json({ data: { viewer: { accounts: [{ workersInvocationsAdaptive: rows }] } }, errors: null });
    }
    if (url === "https://us.i.posthog.com/i/v1/metrics") {
      sent.posthog.push({ auth, body });
      return new Response("{}");
    }
    throw new Error(`unexpected fetch ${url}`);
  });
  return sent;
}

const configured = { ...env, CF_ANALYTICS_TOKEN: "cf-token", CF_ACCOUNT_ID: "acct", POSTHOG_TOKEN: "phc_test" } as Env;

async function runCron(e: Env, scheduledTime: number): Promise<void> {
  const ctx = createExecutionContext();
  await worker.scheduled(createScheduledController({ cron: METRICS_CRON, scheduledTime }), e, ctx);
  await waitOnExecutionContext(ctx);
}

afterEach(() => vi.restoreAllMocks());

describe("Workers metrics in PostHog", () => {
  it("reports the five minutes that ended five minutes before the run", () => {
    const at = Date.parse("2026-12-03T02:10:00.400Z");
    expect(metricsWindow(at)).toEqual({ start: Date.parse("2026-12-03T02:00:00Z"), end: Date.parse("2026-12-03T02:05:00Z") });
  });

  it("reads the account's analytics and posts them to PostHog as OTLP", async () => {
    const sent = fakes([row("arakun-cloud", "success", 3892), row("arakun-cloud", "clientDisconnected", 4), row("arakun-canvas", "success", 1070)]);
    await runCron(configured, Date.parse("2026-12-03T02:10:00Z"));

    expect(sent.graphql).toHaveLength(1);
    expect(sent.graphql[0]!.auth).toBe("Bearer cf-token");
    expect(sent.graphql[0]!.body.variables).toEqual({ account: "acct", start: "2026-12-03T02:00:00.000Z", end: "2026-12-03T02:05:00.000Z" });

    expect(sent.posthog).toHaveLength(1);
    expect(sent.posthog[0]!.auth).toBe("Bearer phc_test");
    const resources = sent.posthog[0]!.body.resourceMetrics;
    expect(resources.map((r) => r.resource.attributes[0]!.value.stringValue)).toEqual(["arakun-cloud", "arakun-canvas"]);

    const metrics = resources[0]!.scopeMetrics[0]!.metrics;
    const requests = metrics.find((m) => m.name === "cloudflare.workers.requests");
    if (!requests || !("sum" in requests)) throw new Error("no request count");
    expect(requests.sum.aggregationTemporality).toBe(1);
    expect(requests.sum.dataPoints.map((p) => [p.attributes[0]!.value.stringValue, p.asInt])).toEqual([
      ["success", "3892"],
      ["clientDisconnected", "4"],
    ]);
    expect(requests.sum.dataPoints[0]!.startTimeUnixNano).toBe(`${Date.parse("2026-12-03T02:00:00Z")}000000`);
    const wall = metrics.find((m) => m.name === "cloudflare.workers.wall_time.p50");
    if (!wall || !("gauge" in wall)) throw new Error("no wall time");
    expect(wall.gauge.dataPoints[0]!.asDouble).toBe(1314.5);
  });

  it("does nothing without the Cloudflare token", async () => {
    const sent = fakes([row("arakun-cloud", "success", 1)]);
    await runCron({ ...configured, CF_ANALYTICS_TOKEN: undefined }, Date.now());
    expect(sent.graphql).toHaveLength(0);
    expect(sent.posthog).toHaveLength(0);
  });

  it("posts nothing for a quiet window", async () => {
    const sent = fakes([]);
    await runCron(configured, Date.now());
    expect(sent.graphql).toHaveLength(1);
    expect(sent.posthog).toHaveLength(0);
  });
});
