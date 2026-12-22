// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, createScheduledController, env, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { ALERTS_KEY, DEFAULT_NUMBERS, alertNumbers, cloudFacts, dailyCloud, summary, watchCloud, type CloudFacts } from "../src/alerts";
import { STOP_ALL_KEY } from "../src/cloud_meter";
import { DAILY } from "../src/crons";
import worker from "../src/index";
import { call, pushover } from "./helpers";

const HOUR = 3_600_000;
const NOW = Date.UTC(2026, 11, 3, 12);
const hooked = { ...env, PUSHOVER_TOKEN: "app_test", PUSHOVER_USER: "group_test", ADMIN_URL: "https://admin.example/" } as typeof env;
const MACHINES = "https://admin.example/machines";
const titles = () => pushover.sent.map((n) => n["title"]);

function facts(extra: Partial<CloudFacts> = {}): CloudFacts {
  return { month: "2026-12", monthMs: 0, accounts: 0, machines: 0, awake: 0, ...extra };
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
  it("add up this month's awake time and name no account", async () => {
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
    });
    expect(summary(hooked, f)).toEqual({
      title: "Cloud, 2026-12",
      message: "14.0 awake hours this month, by 4 accounts.\n2 cloud machines, 0 awake now.",
      priority: -1,
      url: MACHINES,
    });
  });

  it("say so when the awake count is unknown, and have no link without ADMIN_URL", () => {
    const s = summary(env, facts({ accounts: 1, machines: 1, awake: null }));
    expect(s.url).toBeUndefined();
    expect(summary(env, facts({ accounts: 1, machines: 1, awake: null })).message).toBe(
      "0.0 awake hours this month, by 1 account.\n1 cloud machine, unknown how many awake now.",
    );
  });
});

describe("the alerts", () => {
  it("send once when too many machines are awake, and once when it is over", async () => {
    await watchCloud(hooked, facts({ awake: 6 }));
    await watchCloud(hooked, facts({ awake: 7 }));
    await watchCloud(hooked, facts({ awake: 5 }));
    await watchCloud(hooked, facts({ awake: 2 }));
    expect(pushover.sent).toEqual([
      {
        token: "app_test",
        user: "group_test",
        title: "Too many cloud machines awake",
        message: "6 are awake at once, more than 5. They keep running; stop them in the admin panel if this is wrong.",
        priority: "1",
        url: MACHINES,
      },
      {
        token: "app_test",
        user: "group_test",
        title: "Cloud machines back under the limit",
        message: "5 are awake now, back under 5.",
        priority: "0",
        url: MACHINES,
      },
    ]);
  });

  it("leave the awake alert as it is when the count is unknown", async () => {
    await watchCloud(hooked, facts({ awake: 6 }));
    await watchCloud(hooked, facts({ awake: null }));
    expect(pushover.sent).toHaveLength(1);
    await watchCloud(hooked, facts({ awake: 0 }));
    expect(pushover.sent).toHaveLength(2);
  });

  it("send the month's total once a month", async () => {
    const over = facts({ monthMs: 101 * HOUR, accounts: 3 });
    await watchCloud(hooked, over);
    await watchCloud(hooked, { ...over, monthMs: 150 * HOUR });
    expect(pushover.sent.map((n) => [n["title"], n["message"], n["priority"]])).toEqual([
      ["Cloud awake hours over the month's limit", "101.0 hours in 2026-12, more than 100, by 3 accounts. Nothing was stopped.", "1"],
    ]);
    await watchCloud(hooked, { ...over, month: "2027-01" });
    expect(pushover.sent).toHaveLength(2);
  });

  it("try again on the next run when Pushover did not take the notice", async () => {
    pushover.outage = 500;
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    pushover.outage = "throw";
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    pushover.outage = null;
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    await watchCloud(hooked, facts({ awake: 6, monthMs: 101 * HOUR }));
    // Two tries of each failed, then one of each went through.
    expect(pushover.sent).toHaveLength(6);
  });

  it("follow the operator's numbers, and 0 turns one off", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ monthHours: 0, awakeAtOnce: 1 }));
    await watchCloud(hooked, facts({ awake: 2, monthMs: 1000 * HOUR }));
    expect(titles()).toEqual(["Too many cloud machines awake"]);
  });

  it("send nothing without the Pushover token or the user key", async () => {
    await watchCloud({ ...hooked, PUSHOVER_TOKEN: undefined } as typeof env, facts({ awake: 50, monthMs: 1000 * HOUR }));
    await watchCloud({ ...hooked, PUSHOVER_USER: undefined } as typeof env, facts({ awake: 50, monthMs: 1000 * HOUR }));
    expect(pushover.sent).toHaveLength(0);
  });
});

describe("the cron triggers", () => {
  async function run(cron: string): Promise<void> {
    const ctx = createExecutionContext();
    await worker.scheduled(createScheduledController({ cron, scheduledTime: NOW }), hooked, ctx);
    await waitOnExecutionContext(ctx);
  }

  it("name no account and no email in any notice", async () => {
    await account(1, "ada-lovelace", 80);
    await account(2, "someone@example.com", 70);
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ monthHours: 1, awakeAtOnce: 5 }));
    await dailyCloud(hooked, NOW);
    expect(titles()).toEqual(["Cloud, 2026-12", "Cloud awake hours over the month's limit"]);
    for (const n of pushover.sent) {
      const text = JSON.stringify(n);
      for (const secret of ["ada-lovelace", "someone", "example.com", "account 1", "account 2"]) expect(text).not.toContain(secret);
    }
  });

  it("send the summary once a day, and only alerts every 15 minutes", async () => {
    await account(1, "ada", 2);
    await run("*/15 * * * *");
    expect(pushover.sent).toHaveLength(0);
    await run(DAILY);
    expect(titles()).toEqual(["Cloud, 2026-12"]);
  });

  it("alert from the 15-minute run", async () => {
    await account(1, "ada", 120);
    await run("*/15 * * * *");
    expect(titles()).toEqual(["Cloud awake hours over the month's limit"]);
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
        // The request's D1 session (d1_replicas.ts) is the same broken database.
        withSession() {
          return this;
        },
        getBookmark: () => null,
      },
    } as unknown as typeof env;
    const res = await worker.fetch(new Request("https://teams.test/healthz"), broken, createExecutionContext());
    expect(res.status).toBe(503);
    expect(await res.json()).toEqual({ ok: false, failed: ["database"] });
  });
});
