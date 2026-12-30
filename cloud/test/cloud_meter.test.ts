// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The arithmetic of cloud machine metering: months, limits, and what the owner
// reads. The lifecycle that uses it is in cloud_machine.test.ts.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import {
  addAwake,
  budgetOf,
  byMonth,
  isRunLimit,
  limitOf,
  limitText,
  monthOf,
  msLeft,
  nextMonthStart,
  readStoppedAll,
  RUN_LIMITS,
  STOP_ALL_KEY,
  stoppedAll,
  type Budget,
} from "../src/cloud_meter";
import { CHECK_MS, nextCheck } from "../src/cloud_machine";
import { signIn } from "./helpers";

const HOUR = 3_600_000;

function budget(over: Partial<Budget> = {}): Budget {
  return { stoppedAll: null, held: null, month: "2026-11", allowanceMs: 20 * HOUR, usedMs: 0, taskCapMs: 2 * HOUR, taskCapChosen: false, rate: 1, ...over };
}

describe("months", () => {
  it("are UTC", () => {
    expect(monthOf(Date.UTC(2026, 10, 30, 23, 59))).toBe("2026-11");
    expect(monthOf(Date.UTC(2026, 11, 1))).toBe("2026-12");
    expect(nextMonthStart(Date.UTC(2026, 11, 31, 12))).toBe(Date.UTC(2027, 0, 1));
  });

  it("split time awake across midnight on the 1st", () => {
    const from = Date.UTC(2026, 10, 30, 23, 30);
    const to = Date.UTC(2026, 11, 1, 0, 15);
    expect(byMonth(from, to)).toEqual([
      ["2026-11", 30 * 60_000],
      ["2026-12", 15 * 60_000],
    ]);
    expect(byMonth(to, to)).toEqual([]);
    expect(byMonth(to, from)).toEqual([]);
  });
});

describe("limits", () => {
  it("come in order: the operator, then the allowance, then the task cap", () => {
    expect(limitOf(budget(), 0)).toBeNull();
    expect(limitOf(budget(), 2 * HOUR)).toBe("task_cap");
    expect(limitOf(budget({ usedMs: 20 * HOUR }), 2 * HOUR)).toBe("allowance_used");
    expect(limitOf(budget({ usedMs: 20 * HOUR, held: { reason: null } }), 0)).toBe("held");
    expect(limitOf(budget({ held: { reason: null }, stoppedAll: "" }), 0)).toBe("stopped_all");
  });

  it("leave the time to the nearer of the allowance and the cap", () => {
    expect(msLeft(budget(), 0)).toBe(2 * HOUR);
    expect(msLeft(budget({ usedMs: 19.5 * HOUR }), 0)).toBe(HOUR / 2);
    expect(msLeft(budget({ usedMs: 21 * HOUR }), 0)).toBe(0);
  });

  it("share what is left of the allowance among the account's machines, so they stop on time together", () => {
    // Three machines awake at once spend the last 30 minutes in 10.
    expect(msLeft(budget({ usedMs: 19.5 * HOUR, rate: 3 }), 0)).toBe(HOUR / 6);
    // The task cap is each machine's own.
    expect(msLeft(budget({ usedMs: 0, rate: 3 }), HOUR)).toBe(HOUR);
    // A count of none still leaves the whole of it.
    expect(msLeft(budget({ usedMs: 19.5 * HOUR, rate: 0 }), 0)).toBe(HOUR / 2);
  });

  it("bring the alarm forward for a limit before the next check, but not to a spin", () => {
    expect(nextCheck(1000, 10 * HOUR)).toBe(1000 + CHECK_MS);
    expect(nextCheck(1000, 60_000)).toBe(1000 + 60_000);
    expect(nextCheck(1000, 0)).toBe(2000);
  });

  it("say why in a sentence", () => {
    expect(limitText("task_cap", budget(), "Builder")).toBe("Builder stopped after 2 hours, the most one task may run. Wake it to go on.");
    expect(limitText("task_cap", budget())).toBe("The cloud environment stopped after 2 hours, the most one task may run. Wake it to go on.");
    expect(limitText("allowance_used", budget())).toBe(
      "This account used its 20 hours of cloud time for this month. Cloud environments can run again on 2026-12-01.",
    );
    expect(limitText("held", budget({ held: { reason: "abuse report 12" } }))).toBe("The operator stopped this account's cloud environments: abuse report 12");
    expect(limitText("stopped_all", budget({ stoppedAll: "" }))).toBe("Cloud environments are stopped for now.");
    expect(limitText("task_cap", budget({ taskCapMs: 90 * 60_000 }))).toMatch(/after 1\.5 hours,/);
    expect(limitText("task_cap", budget({ taskCapMs: 30 * 60_000 }))).toMatch(/after 30 minutes,/);
  });
});

describe("a machine's run limit", () => {
  it("allows the listed minutes and null, nothing else", () => {
    expect(RUN_LIMITS).toEqual([60, 120, 240, 480]);
    for (const m of [...RUN_LIMITS, null]) expect(isRunLimit(m)).toBe(true);
    for (const m of [undefined, 0, 30, 90, 600, -60, 60.5, "60", Number.NaN, Infinity, {}, []]) expect(isRunLimit(m)).toBe(false);
  });

  it("caps a task at the chosen minutes", () => {
    for (const minutes of RUN_LIMITS) {
      const b = budget({ allowanceMs: 100 * HOUR, taskCapMs: minutes * 60_000, taskCapChosen: true });
      expect(limitOf(b, minutes * 60_000 - 1)).toBeNull();
      expect(limitOf(b, minutes * 60_000)).toBe("task_cap");
      expect(msLeft(b, 0)).toBe(minutes * 60_000);
    }
  });

  it("with none, never caps a task, but the allowance still stops it", () => {
    const b = budget({ taskCapMs: null, taskCapChosen: true });
    expect(limitOf(b, 19 * HOUR)).toBeNull();
    expect(msLeft(b, 19 * HOUR)).toBe(20 * HOUR);
    expect(limitOf({ ...b, usedMs: 20 * HOUR }, 0)).toBe("allowance_used");
    expect(msLeft({ ...b, usedMs: 19 * HOUR }, 10 * HOUR)).toBe(HOUR);
  });

  it("names the chosen hours when it stops a task", () => {
    expect(limitText("task_cap", budget({ taskCapMs: 4 * HOUR, taskCapChosen: true }), "Cloud 2")).toBe(
      "Cloud 2 stopped after 4 hours, the run limit chosen for it. Wake it to go on.",
    );
    expect(limitText("task_cap", budget({ taskCapMs: HOUR, taskCapChosen: true }))).toMatch(/after 1 hour, the run limit chosen/);
    expect(limitText("task_cap", budget({ taskCapMs: null, taskCapChosen: true }), "Cloud 2")).toBe("Cloud 2 stopped at its run limit. Wake it to go on.");
  });
});

describe("the switch for everyone", () => {
  it("reads KV: any text but false stops them", async () => {
    expect(await stoppedAll(env.CONFIG)).toBeNull();
    await env.CONFIG.put(STOP_ALL_KEY, "true");
    expect(await stoppedAll(env.CONFIG)).toBe("");
    await env.CONFIG.put(STOP_ALL_KEY, "a provider outage");
    expect(await stoppedAll(env.CONFIG)).toBe("a provider outage");
    await env.CONFIG.put(STOP_ALL_KEY, "false");
    expect(await stoppedAll(env.CONFIG)).toBeNull();
  });

  it("lets machines run when KV fails, but tells the admin panel", async () => {
    const broken = { get: () => Promise.reject(new Error("KV is down")) } as unknown as KVNamespace;
    expect(await stoppedAll(broken)).toBeNull();
    await expect(readStoppedAll(broken)).rejects.toThrow("KV is down");
  });
});

describe("an account's budget", () => {
  it("adds up awake time per month, under the plan's hours from KV", async () => {
    const me = await signIn(71_000, "meter71000");
    const t = Date.UTC(2026, 10, 30, 23, 0);
    await addAwake(env, me.account_id, t, t + 30 * 60_000);
    await addAwake(env, me.account_id, t + 30 * 60_000, t + 90 * 60_000);
    const nov = await budgetOf(env, me.account_id, "free", t);
    expect(nov).toMatchObject({ month: "2026-11", usedMs: HOUR, allowanceMs: 20 * HOUR, taskCapMs: 2 * HOUR, taskCapChosen: false, held: null, stoppedAll: null });
    expect((await budgetOf(env, me.account_id, "free", t + 2 * HOUR)).usedMs).toBe(HOUR / 2);

    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudMinutes: 90, cloudTaskMinutes: 30 } }));
    expect(await budgetOf(env, me.account_id, "free", t)).toMatchObject({ allowanceMs: 90 * 60_000, taskCapMs: 30 * 60_000 });
  });

  it("counts an hour at the rate of the size, and adds up the rates of the machines", async () => {
    const me = await signIn(71_002, "meter71002");
    const t = Date.UTC(2026, 10, 15);
    await addAwake(env, me.account_id, t, t + HOUR, 4);
    expect(await budgetOf(env, me.account_id, "free", t)).toMatchObject({ usedMs: 4 * HOUR, rate: 0 });
    for (const [label, rate] of [["ratea", 1], ["rateb", 4]] as const)
      await env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at, rate) VALUES (?, ?, ?, 0, ?)").bind(label, me.account_id, label, rate).run();
    const b = await budgetOf(env, me.account_id, "free", t, null);
    expect(b.rate).toBe(5);
    // 16 hours are left. Both awake use them in 3.2.
    expect(msLeft(b, 0)).toBe((16 * HOUR) / 5);
  });

  it("takes a machine's run limit over the plan's, and none as no cap", async () => {
    const me = await signIn(71_001, "meter71001");
    const t = Date.UTC(2026, 10, 15);
    expect(await budgetOf(env, me.account_id, "free", t, undefined)).toMatchObject({ taskCapMs: 2 * HOUR, taskCapChosen: false });
    expect(await budgetOf(env, me.account_id, "free", t, 240)).toMatchObject({ allowanceMs: 20 * HOUR, taskCapMs: 4 * HOUR, taskCapChosen: true });
    expect(await budgetOf(env, me.account_id, "free", t, null)).toMatchObject({ allowanceMs: 20 * HOUR, taskCapMs: null, taskCapChosen: true });
  });
});
