// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The watch on the total awake time (src/cloud_watch.ts): the daily summary
// and the alerts at the operator's numbers, posted to the staff webhook.
import { createExecutionContext, createScheduledController, env, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import worker from "../src/index";
import { ALERTS_KEY, SUMMARY_CRON, WATCH_CRON, WATCH_KEY, awakeMachines, summary, watch } from "../src/cloud_watch";
import { webhook } from "./helpers";

const HOUR = 3_600_000;
const DEC = Date.UTC(2026, 11, 10, 4, 17);
const hooked = { ...env, STAFF_WEBHOOK: webhook.url } as typeof env;

async function account(id: number, login: string): Promise<void> {
  await env.DB.prepare("INSERT INTO accounts (id, login, created_at, last_seen_at) VALUES (?, ?, 1, 0)").bind(id, login).run();
}

async function used(id: number, month: string, hours: number): Promise<void> {
  await env.DB.prepare("INSERT INTO cloud_usage (account_id, month, awake_ms) VALUES (?, ?, ?) ON CONFLICT (account_id, month) DO UPDATE SET awake_ms = excluded.awake_ms")
    .bind(id, month, Math.round(hours * HOUR))
    .run();
}

async function machine(label: string, id: number): Promise<void> {
  await env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at) VALUES (?, ?, 'Cloud', 1)").bind(label, id).run();
}

function posts(): string[] {
  return webhook.bodies.map((b) => {
    const body = JSON.parse(b) as { content: string; allowed_mentions: unknown };
    expect(body.allowed_mentions).toEqual({ parse: [] });
    return body.content;
  });
}

const awakeAt = (n: number) => async () => n;

describe("the daily summary", () => {
  it("posts the month's awake hours, the accounts, the machines and who used most", async () => {
    await account(1, "alice");
    await account(2, "bob");
    // An account that signs in by email has its address as the login.
    await account(3, "carol@example.com");
    await account(4, "dave");
    await account(5, "erin");
    await used(1, "2026-12", 12);
    await used(2, "2026-12", 8.14);
    await used(3, "2026-12", 5);
    await used(4, "2026-12", 0.5);
    await used(5, "2026-11", 40);
    await machine("aaaa", 1);
    await machine("bbbb", 2);
    await summary(hooked, DEC, awakeAt(1));
    const [text, ...rest] = posts();
    expect(rest).toEqual([]);
    expect(text).toContain("2026-12");
    expect(text).toContain("25.6 awake hours");
    expect(text).toContain("on 4 accounts");
    expect(text).toContain("2 cloud machines, 1 awake now");
    expect(text).toContain("`alice` 12.0 h, `bob` 8.1 h, account 3 5.0 h");
    expect(text).not.toContain("dave");
    expect(text).not.toContain("carol");
    expect(text).toContain(`No alerts are set (KV \`${ALERTS_KEY}\`)`);
  });

  it("says what was added since the day before, and the alerts set", async () => {
    await account(1, "alice");
    await used(1, "2026-12", 10);
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 300, awake: 10 }));
    await summary(hooked, DEC, awakeAt(0));
    await used(1, "2026-12", 14.25);
    await summary(hooked, DEC + 24 * HOUR, awakeAt(0));
    const [first, second] = posts();
    expect(first).not.toContain("since yesterday");
    expect(second).toContain("14.3 awake hours (+4.3 since yesterday)");
    expect(second).toContain("Alerts at 300 hours this month and 10 machines awake at once.");
  });

  it("starts the count again in a new month, and says how the month before ended", async () => {
    await account(1, "alice");
    await used(1, "2026-11", 30);
    await summary(hooked, Date.UTC(2026, 10, 30, 4, 17), awakeAt(0));
    await used(1, "2026-11", 33.5);
    await used(1, "2026-12", 2);
    await summary(hooked, Date.UTC(2026, 11, 1, 4, 17), awakeAt(0));
    const second = posts()[1]!;
    expect(second).toContain("2026-12");
    expect(second).toContain("2.0 awake hours on 1 account.");
    expect(second).toContain("2026-11 ended at 33.5 awake hours (+3.5 after the last summary).");
  });

  it("keeps the day before's total when Discord does not take the summary", async () => {
    await account(1, "alice");
    await used(1, "2026-11", 30);
    await summary(hooked, Date.UTC(2026, 10, 30, 4, 17), awakeAt(0));
    await used(1, "2026-11", 33.5);
    webhook.outage = 503;
    await summary(hooked, Date.UTC(2026, 11, 1, 4, 17), awakeAt(0));
    webhook.outage = null;
    await summary(hooked, Date.UTC(2026, 11, 2, 4, 17), awakeAt(0));
    expect(posts()[2]).toContain("2026-11 ended at 33.5 awake hours (+3.5 after the last summary).");
  });

  it("names the day of the last summary that went out when it was not yesterday", async () => {
    await account(1, "alice");
    await used(1, "2026-12", 10);
    await summary(hooked, DEC, awakeAt(0));
    await used(1, "2026-12", 12);
    webhook.outage = 503;
    await summary(hooked, DEC + 24 * HOUR, awakeAt(0));
    webhook.outage = null;
    await used(1, "2026-12", 15);
    await summary(hooked, DEC + 48 * HOUR, awakeAt(0));
    expect(posts()[2]).toContain("15.0 awake hours (+5.0 since 2026-12-10)");
  });

  it("says one hour and one machine, not ones", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 1, awake: 1 }));
    await summary(hooked, DEC, awakeAt(0));
    expect(posts()[0]).toContain("Alerts at 1 hour this month and 1 machine awake at once.");
  });

  it("counts the machines with a live cloud session as awake", async () => {
    await account(1, "alice");
    await machine("aaaa", 1);
    await machine("bbbb", 1);
    await machine("cccc", 1);
    const t = Math.floor(DEC / 1000);
    const session = (label: string, expires: number) =>
      env.DB.prepare(
        "INSERT INTO sessions (token_hash, id, name, kind, machine_label, account_id, created_at, expires_at, last_used_at) VALUES (?, ?, 'Cloud', 'cloud', ?, 1, ?, ?, ?)",
      )
        .bind(`hash-${label}`, `id-${label}`, label, t, expires, t)
        .run();
    await session("aaaa", t + 3600);
    await session("bbbb", t + 3600);
    await session("cccc", t - 1);
    expect(await awakeMachines(env, DEC)).toBe(2);
  });

  it("says so when nothing ran", async () => {
    await summary(hooked, DEC, awakeAt(0));
    expect(posts()[0]).toContain("0.0 awake hours on 0 accounts. 0 cloud machines, 0 awake now.");
  });

  it("posts nothing without the webhook", async () => {
    await summary(env, DEC, awakeAt(0));
    expect(webhook.bodies).toEqual([]);
  });
});

describe("the alerts", () => {
  it("posts once when the month's total passes the operator's number, and again next month", async () => {
    await account(1, "alice");
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 20 }));
    await used(1, "2026-12", 20);
    await watch(hooked, DEC, awakeAt(0));
    expect(posts()).toEqual([]);
    await used(1, "2026-12", 21.5);
    await watch(hooked, DEC, awakeAt(0));
    await used(1, "2026-12", 25);
    await watch(hooked, DEC + HOUR, awakeAt(0));
    expect(posts()).toEqual(["**Cloud time:** 21.5 awake hours in 2026-12, past the alert at 20. Nothing was stopped."]);
    await used(1, "2027-01", 22);
    await watch(hooked, Date.UTC(2027, 0, 2), awakeAt(0));
    expect(posts()[1]).toBe("**Cloud time:** 22.0 awake hours in 2027-01, past the alert at 20. Nothing was stopped.");
  });

  it("posts when more machines than the operator's number are awake, and when they are back under", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ awake: 2 }));
    await watch(hooked, DEC, awakeAt(2));
    expect(posts()).toEqual([]);
    await watch(hooked, DEC, awakeAt(3));
    await watch(hooked, DEC, awakeAt(4));
    await watch(hooked, DEC, awakeAt(2));
    await watch(hooked, DEC, awakeAt(1));
    await watch(hooked, DEC, awakeAt(3));
    expect(posts()).toEqual([
      "**Cloud machines:** 3 awake at once, past the alert at 2. Nothing was stopped.",
      "**Cloud machines:** 2 awake now, back at or under the alert at 2.",
      "**Cloud machines:** 3 awake at once, past the alert at 2. Nothing was stopped.",
    ]);
  });

  it("asks no machine whether it is awake when no number is set for it", async () => {
    let asked = 0;
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 5 }));
    await watch(hooked, DEC, async () => {
      asked++;
      return 0;
    });
    await env.CONFIG.delete(ALERTS_KEY);
    await watch(hooked, DEC, async () => {
      asked++;
      return 9;
    });
    expect(asked).toBe(0);
    expect(webhook.bodies).toEqual([]);
  });

  it("ignores numbers that are not positive", async () => {
    for (const bad of ["{", JSON.stringify({ month_hours: -1, awake: "3" }), JSON.stringify([1]), JSON.stringify({ awake: 0 })]) {
      await env.CONFIG.put(ALERTS_KEY, bad);
      await watch(hooked, DEC, awakeAt(50));
    }
    expect(webhook.bodies).toEqual([]);
  });

  it("keeps what it posted in KV, and posts nothing without the webhook", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ awake: 1 }));
    await watch(env, DEC, awakeAt(5));
    expect(webhook.bodies).toEqual([]);
    expect(await env.CONFIG.get(WATCH_KEY)).toBeNull();
    await watch(hooked, DEC, awakeAt(5));
    expect(JSON.parse((await env.CONFIG.get(WATCH_KEY))!)).toMatchObject({ awake_alerted_over: 1 });
  });

  it("posts again on the next run when Discord did not take the alert", async () => {
    await account(1, "alice");
    await used(1, "2026-12", 30);
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 20, awake: 1 }));
    webhook.outage = 503;
    await watch(hooked, DEC, awakeAt(3));
    webhook.outage = null;
    await watch(hooked, DEC, awakeAt(3));
    await watch(hooked, DEC, awakeAt(3));
    expect(webhook.bodies).toHaveLength(4);
    expect(posts().slice(2)).toEqual([
      "**Cloud time:** 30.0 awake hours in 2026-12, past the alert at 20. Nothing was stopped.",
      "**Cloud machines:** 3 awake at once, past the alert at 1. Nothing was stopped.",
    ]);
  });

  it("posts no 'back under' when only the operator's number went up", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ awake: 2 }));
    await watch(hooked, DEC, awakeAt(5));
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ awake: 10 }));
    await watch(hooked, DEC, awakeAt(5));
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ awake: 4 }));
    await watch(hooked, DEC, awakeAt(5));
    expect(posts()).toEqual([
      "**Cloud machines:** 5 awake at once, past the alert at 2. Nothing was stopped.",
      "**Cloud machines:** 5 awake at once, past the alert at 4. Nothing was stopped.",
    ]);
  });

  it("alerts again when the operator changes the number", async () => {
    await account(1, "alice");
    await used(1, "2026-12", 30);
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 20, awake: 2 }));
    await watch(hooked, DEC, awakeAt(5));
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 25, awake: 4 }));
    await watch(hooked, DEC, awakeAt(5));
    await watch(hooked, DEC, awakeAt(5));
    expect(posts()).toEqual([
      "**Cloud time:** 30.0 awake hours in 2026-12, past the alert at 20. Nothing was stopped.",
      "**Cloud machines:** 5 awake at once, past the alert at 2. Nothing was stopped.",
      "**Cloud time:** 30.0 awake hours in 2026-12, past the alert at 25. Nothing was stopped.",
      "**Cloud machines:** 5 awake at once, past the alert at 4. Nothing was stopped.",
    ]);
  });
});

describe("the cron triggers", () => {
  it("watch every 15 minutes and sum up once a day", async () => {
    await env.CONFIG.put(ALERTS_KEY, JSON.stringify({ month_hours: 1 }));
    await account(1, "alice");
    await used(1, "2026-12", 2);
    await machine("cccc", 1);
    const run = async (cron: string) => {
      const ctx = createExecutionContext();
      await worker.scheduled(createScheduledController({ cron, scheduledTime: DEC }), hooked, ctx);
      await waitOnExecutionContext(ctx);
    };
    await run(WATCH_CRON);
    expect(posts()).toHaveLength(1);
    expect(posts()[0]).toContain("past the alert at 1");
    await run(SUMMARY_CRON);
    expect(posts()).toHaveLength(2);
    // The machine has no cloud session, so it is asleep.
    expect(posts()[1]).toContain("1 cloud machine, 0 awake now");
  });
});
