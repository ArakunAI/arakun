// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The daily check of sleeping cloud machines' disks: the notices a week
// before and on the day Cloudflare removes a snapshot, and forgetting it then.
// The clock is moved by putting the snapshot's time back.
import { createExecutionContext, createScheduledController, env, runInDurableObject, waitOnExecutionContext } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import worker from "../src/index";
import { KEPT_SECONDS, MARGIN_SECONDS, checkDisks, diskText, goneAt, markDisk } from "../src/cloud_disk";
import { newMachineKey, type MachineRecord } from "../src/cloud_machine";
import { nowSeconds, signIn } from "./helpers";

const DAY = 86_400;
let nextId = 90_000;

/// A machine of a new account, with a row and an object, and a snapshot
/// taken `age` seconds ago, or none.
async function machine(age: number | null, name = "Cloud 2"): Promise<MachineRecord & { accountId: number }> {
  const me = await signIn(nextId, `disk${nextId++}`);
  const key = await newMachineKey();
  const m: MachineRecord = { ...key, githubId: me.account_id, name, base: "https://app.arakun.dev" };
  await env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at) VALUES (?, ?, ?, ?)")
    .bind(m.label, m.githubId, name, nowSeconds())
    .run();
  await inObject(m, async (storage) => {
    await storage.put("machine", m);
    if (age !== null) await storage.put("snap", { id: "snap-1", size: 1000, image: "img", at: (nowSeconds() - age) * 1000 });
  });
  await markDisk(env, m.label, age === null ? null : (nowSeconds() - age) * 1000);
  return { ...m, accountId: me.account_id };
}

function inObject<T>(m: MachineRecord, body: (storage: DurableObjectStorage) => Promise<T>): Promise<T> {
  const ns = env.CLOUD_MACHINE!;
  return runInDurableObject(ns.get(ns.idFromName(m.label)), (_i, state) => body(state.storage));
}

async function noticesOf(accountId: number): Promise<string[]> {
  const rows = await env.DB.prepare("SELECT text FROM notices WHERE account_id = ? ORDER BY created_at, rowid").bind(accountId).all<{ text: string }>();
  return rows.results.map((r) => r.text);
}

async function rowOf(label: string): Promise<{ disk_at: number | null; disk_notice: number }> {
  return (await env.DB.prepare("SELECT disk_at, disk_notice FROM cloud_machines WHERE label = ?").bind(label).first<{ disk_at: number | null; disk_notice: number }>())!;
}

const stateOf = (m: MachineRecord) => {
  const ns = env.CLOUD_MACHINE!;
  return ns.get(ns.idFromName(m.label)).state();
};

/// How old a snapshot is when its disk goes `left` seconds from now.
const ageFor = (left: number) => KEPT_SECONDS - MARGIN_SECONDS - left;

describe("the daily disk check", () => {
  it("leaves a machine with weeks left, or with no snapshot", async () => {
    const fresh = await machine(2 * DAY);
    const none = await machine(null);
    await checkDisks(env);
    expect(await noticesOf(fresh.accountId)).toEqual([]);
    expect(await noticesOf(none.accountId)).toEqual([]);
    expect((await rowOf(fresh.label)).disk_notice).toBe(0);
  });

  it("tells the owner a week before, once, with the machine's name and the time", async () => {
    const m = await machine(ageFor(7 * DAY + 3600));
    const at = (await rowOf(m.label)).disk_at!;
    await checkDisks(env);
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toEqual([diskText("week", "Cloud 2", goneAt(at))]);
    expect(diskText("week", "Cloud 2", goneAt(at))).toMatch(/^Cloud 2 loses its disk on \d{4}-\d\d-\d\d \d\d:\d\d UTC, 30 days after/);
    // Not yet with 9 days left.
    const later = await machine(ageFor(9 * DAY));
    await checkDisks(env);
    expect(await noticesOf(later.accountId)).toEqual([]);
  });

  it("tells the owner on the last run before the disk goes, and keeps the snapshot till then", async () => {
    const m = await machine(ageFor(6 * 3600));
    const at = (await rowOf(m.label)).disk_at!;
    await checkDisks(env);
    await checkDisks(env);
    // The day's notice only: the week's would say less, later.
    expect(await noticesOf(m.accountId)).toEqual([diskText("day", "Cloud 2", goneAt(at))]);
    expect(await stateOf(m)).toMatchObject({ snapshot: true, disk_gone: false });
    expect(await rowOf(m.label)).toEqual({ disk_at: at, disk_notice: 2 });
  });

  it("forgets the snapshot once the disk has gone, without a third notice", async () => {
    const m = await machine(ageFor(6 * 3600));
    await checkDisks(env);
    await inObject(m, async (storage) => {
      await storage.put("snap", { ...(await storage.get<object>("snap")), at: (nowSeconds() - ageFor(-60)) * 1000 });
    });
    await env.DB.prepare("UPDATE cloud_machines SET disk_at = ? WHERE label = ?").bind(nowSeconds() - ageFor(-60), m.label).run();
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toHaveLength(1);
    expect(await rowOf(m.label)).toEqual({ disk_at: null, disk_notice: 0 });
    expect(await inObject(m, (storage) => storage.get("snap"))).toBeUndefined();
    expect(await stateOf(m)).toMatchObject({ running: false, snapshot: false, disk_gone: true });
  });

  it("says the disk is gone when the day's notice never went", async () => {
    const m = await machine(ageFor(-3600));
    const at = (await rowOf(m.label)).disk_at!;
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toEqual([diskText("gone", "Cloud 2", goneAt(at))]);
    expect(await stateOf(m)).toMatchObject({ snapshot: false, disk_gone: true });
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toHaveLength(1);
  });

  it("follows the object when a wake it did not see started the 30 days again", async () => {
    const m = await machine(ageFor(-3600));
    const woke = nowSeconds() - 60;
    await inObject(m, async (storage) => {
      await storage.put("snap", { ...(await storage.get<object>("snap")), at: woke * 1000 });
    });
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toEqual([]);
    expect(await rowOf(m.label)).toEqual({ disk_at: woke, disk_notice: 0 });
    expect(await stateOf(m)).toMatchObject({ snapshot: true, disk_gone: false });
  });

  it("starts the notices over after a wake", async () => {
    const m = await machine(ageFor(6 * DAY));
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toHaveLength(1);
    // The wake's restore, then 23 days asleep.
    await markDisk(env, m.label, (nowSeconds() - ageFor(6 * DAY)) * 1000 + 1000);
    await checkDisks(env);
    expect(await noticesOf(m.accountId)).toHaveLength(2);
  });

  it("reads the snapshot of a machine from before the check from its object, once", async () => {
    const m = await machine(null);
    const at = nowSeconds() - ageFor(3 * DAY);
    await inObject(m, (storage) => storage.put("snap", { id: "snap-1", size: 1000, image: "img", at: at * 1000 + 500 }));
    await env.DB.prepare("UPDATE cloud_machines SET disk_at = NULL, disk_synced = 0 WHERE label = ?").bind(m.label).run();
    await checkDisks(env);
    expect(await rowOf(m.label)).toEqual({ disk_at: at, disk_notice: 1 });
    expect(await noticesOf(m.accountId)).toEqual([diskText("week", "Cloud 2", goneAt(at))]);
    expect((await env.DB.prepare("SELECT disk_synced FROM cloud_machines WHERE label = ?").bind(m.label).first<number>("disk_synced"))).toBe(1);
  });

  it("runs from the cron", async () => {
    const m = await machine(ageFor(3 * DAY));
    const ctx = createExecutionContext();
    await worker.scheduled(createScheduledController({ cron: "17 4 * * *" }), env, ctx);
    await waitOnExecutionContext(ctx);
    expect(await noticesOf(m.accountId)).toHaveLength(1);
  });
});
