// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, createScheduledController, env, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { ALERTS_KEY, DEFAULT_NUMBERS, alertNumbers, cloudFacts, summary, watchCloud, type CloudFacts } from "../src/alerts";
import { STOP_ALL_KEY } from "../src/cloud_meter";
import worker, { DAILY } from "../src/index";
import { call, webhook } from "./helpers";

const HOUR = 3_600_000;
const NOW = Date.UTC(2026, 11, 3, 12);
const hooked = { ...env, STAFF_WEBHOOK: webhook.url } as typeof env;
const posts = () => webhook.bodies.map((b) => JSON.parse(b) as { content: string; allowed_mentions: unknown });

function facts(extra: Partial<CloudFacts> = {}): CloudFacts {
  return { month: "2026-12", monthMs: 0, accounts: 0, machines: 0, awake: 0, top: [], ...extra };
}

async function account(id: number, login: string, awakeHours: number, month = "2026-12"): Promise<void> {
  await env.DB.batch([
    env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (?, ?, 1, 0)").bind(id, login),
    env.DB.prepare("INSERT INTO cloud_usage (account_id, month, awake_ms) VALUES (?, ?, ?)").bind(id, month, awakeHours * HOUR),
  ]);
}

describe("the numbers", () => {
  it("are the defaults without KV, and the operator's where they are good", async () => {
    expect(await alertNumbers(env.CONFIG)).toEqual(DEFAULT_NUMBERS);
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ monthHours: 40, awakeAtOnce: -1 }));
    expect(await alertNumbers(env.CONFIG)).toEqual({ monthHours: 40, awakeAtOnce: DEFAULT_NUMBERS.awakeAtOnce });
    await env.CONFIG.put(ALERTS_KEY, "not json");
    expect(await alertNumbers(env.CONFIG)).toEqual(DEFAULT_NUMBERS);
  });
});

describe("the facts", () => {
  it("add up this month's awake time and name the top accounts, never by email", async () => {
    await account(1, "ada", 5);
    await account(2, "someone@example.com", 7.5);
    await account(3, "bob", 1);
    await account(4, "carol", 0.5);
    await account(5, "old", 50, "2026-11");
    await env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at) VALUES ('m1', 1, 'Cloud', 1), ('m2', 2, 'Cloud', 1)").run();
    const f = await cloudFacts(env, NOW);
    expect(f).toEqual({
      month: "2026-12",
      monthMs: 14 * HOUR,
      accounts: 4,
      machines: 2,
      // The tests run without containers, so none is awake.
      awake: 0,
      top: [
        { name: "account 2", ms: 7.5 * HOUR },
        { name: "`ada`", ms: 5 * HOUR },
        { name: "`bob`", ms: 1 * HOUR },
      ],
    });
    expect(summary(f)).toEqual([
      "**Cloud, 2026-12:** 14.0 awake hours this month, by 4 accounts.",
      "2 cloud machines, 0 awake now.",
      "Most: account 2 7.5 h, `ada` 5.0 h, `bob` 1.0 h.",
    ]);
  });

  it("say so when the awake count is unknown, and leave out an empty top", () => {
    expect(summary(facts({ accounts: 1, machines: 1, awake: null }))).toEqual([
      "**Cloud, 2026-12:** 0.0 awake hours this month, by 1 account.",
      "1 cloud machine, unknown how many awake now.",
    ]);
  });
});

describe("the alerts", () => {
  it("post once when too many machines are awake, and once when it is over", async () => {
    await watchCloud(hooked, facts({ awake: 6 }));
    await watchCloud(hooked, facts({ awake: 7 }));
    await watchCloud(hooked, facts({ awake: 5 }));
    await watchCloud(hooked, facts({ awake: 2 }));
    expect(posts().map((p) => p.content)).toEqual([
      "**Alert:** 6 cloud machines are awake at once, more than 5.\nThey keep running; stop them in the admin panel if this is wrong.",
      "**Over:** 5 cloud machines are awake now, back under 5.",
    ]);
    for (const p of posts()) expect(p.allowed_mentions).toEqual({ parse: [] });
  });

  it("leave the awake alert as it is when the count is unknown", async () => {
    await watchCloud(hooked, facts({ awake: 6 }));
    await watchCloud(hooked, facts({ awake: null }));
    expect(posts()).toHaveLength(1);
    await watchCloud(hooked, facts({ awake: 0 }));
    expect(posts()).toHaveLength(2);
  });

  it("post the month's total once a month", async () => {
    const over = facts({ monthMs: 101 * HOUR, top: [{ name: "`ada`", ms: 60 * HOUR }] });
    await watchCloud(hooked, over);
    await watchCloud(hooked, { ...over, monthMs: 150 * HOUR });
    expect(posts().map((p) => p.content)).toEqual([
      "**Alert:** cloud machines have been awake 101.0 hours in 2026-12, more than 100.\nMost: `ada` 60.0 h. Nothing was stopped.",
    ]);
    await watchCloud(hooked, { ...over, month: "2027-01" });
    expect(posts()).toHaveLength(2);
  });

  it("try again on the next run when Discord did not take the post", async () => {
    webhook.outage = 500;
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    webhook.outage = "throw";
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    webhook.outage = null;
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    // Two tries of each failed, then one of each went through.
    expect(posts()).toHaveLength(6);
  });

  it("follow the operator's numbers, and 0 turns one off", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ monthHours: 0, awakeAtOnce: 1 }));
    await watchCloud(hooked, facts({ awake: 2, monthMs: 1000 * HOUR }));
    expect(posts().map((p) => p.content.split("\n")[0])).toEqual(["**Alert:** 2 cloud machines are awake at once, more than 1."]);
  });

  it("post nothing without the staff webhook", async () => {
    await watchCloud({ ...env, STAFF_WEBHOOK: undefined } as typeof env, facts({ awake: 50, monthMs: 1000 * HOUR }));
    expect(webhook.bodies).toHaveLength(0);
  });
});

describe("the cron triggers", () => {
  async function run(cron: string): Promise<void> {
    const ctx = createExecutionContext();
    await worker.scheduled(createScheduledController({ cron, scheduledTime: NOW }), hooked, ctx);
    await waitOnExecutionContext(ctx);
  }

  it("post the summary once a day, and only alerts every 15 minutes", async () => {
    await account(1, "ada", 2);
    await run("*/15 * * * *");
    expect(webhook.bodies).toHaveLength(0);
    await run(DAILY);
    expect(posts().map((p) => p.content.split("\n")[0])).toEqual(["**Cloud, 2026-12:** 2.0 awake hours this month, by 1 account."]);
  });

  it("alert from the 15-minute run", async () => {
    await account(1, "ada", 120);
    await run("*/15 * * * *");
    expect(posts().map((p) => p.content.split("\n")[0])).toEqual(["**Alert:** cloud machines have been awake 120.0 hours in 2026-12, more than 100."]);
  });
});

describe("GET /healthz", () => {
  it("reads the database and the stop switch", async () => {
    let res = await call("GET", "/healthz");
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, cloud_stopped: false });
    await env.CONFIG.put(STOP_ALL_KEY, "a private reason");
    res = await call("GET", "/healthz");
    expect(await res.json()).toEqual({ ok: true, cloud_stopped: true });
  });

  it("answers 503 and names what failed", async () => {
    const broken = {
      ...env,
      DB: {
        prepare: () => {
          throw new Error("D1 is down");
        },
      },
    } as unknown as typeof env;
    const res = await worker.fetch(new Request("https://teams.test/healthz"), broken, createExecutionContext());
    expect(res.status).toBe(503);
    expect(await res.json()).toEqual({ ok: false, failed: ["database"] });
  });
});
