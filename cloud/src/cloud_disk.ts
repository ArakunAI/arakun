// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// How long a sleeping cloud machine keeps its disk, and the daily check that
// tells its owner before the disk goes.
//
// Cloudflare removes a snapshot 30 days after it was made or last restored,
// and cannot be asked whether one still exists or to keep one longer. So the
// machine's object (cloud_machine.ts) keeps its own clock: the time it asked
// for the snapshot or for the restore, taken before the call so it is never
// later than Cloudflare's. KEPT_SECONDS less MARGIN_SECONDS after it, the
// object treats the snapshot as gone: it no longer offers it, and its next
// start is clean.
//
// The object writes that time to the machine's row in D1 (`disk_at`) when it
// takes, restores or loses a snapshot, so the daily run (index.ts
// `scheduled`) finds the machines to warn with one query and wakes no
// container. Per machine and snapshot it adds the owner a notice, named for
// the machine:
//
//   week  when the disk goes within WEEK_SECONDS and a run
//   day   when it goes before the next run could tell
//   gone  once it has gone, only when the day's notice never went (a run
//         that failed, or a machine read from its object late)
//
// and once the disk has gone it has the object forget the snapshot. Any wake
// restores the snapshot, which starts the 30 days again: the object writes the
// new time, and the notices start over. Machines made before `disk_at` are
// read from their object once (`disk_synced`).

import { addNotice } from "./cloud_meter";
import { DAY, now as nowSeconds, type Env } from "./util";
import { report } from "./telemetry";

/// How long Cloudflare keeps a snapshot after it was made or last restored.
export const KEPT_SECONDS = 30 * DAY;
/// How much sooner than that the snapshot counts as gone here, for a clock
/// that is a little behind Cloudflare's.
export const MARGIN_SECONDS = 3600;
/// The first notice comes this long before the disk goes, at the latest.
export const WEEK_SECONDS = 7 * DAY;
/// How far ahead one run looks: the day until the next (the schedules in
/// cloudflare.config.ts), and an hour for a run that comes late.
export const RUN_SECONDS = DAY + 3600;
/// The most machines each step of one run looks at, oldest snapshot first:
/// each may cost a call to its object. The rest wait for the next run.
const MAX_PER_RUN = 200;

/// When the disk with the snapshot taken or restored at `at` (Unix seconds)
/// goes, in Unix seconds.
export function goneAt(at: number): number {
  return at + KEPT_SECONDS - MARGIN_SECONDS;
}

/// Whether the snapshot taken or restored at `atMs` is gone at `nowMs`, both
/// Unix milliseconds, as the object keeps them.
export function diskGone(atMs: number, nowMs: number): boolean {
  return goneAt(Math.floor(atMs / 1000)) * 1000 <= nowMs;
}

/// What the notice says. The machine's name comes first, so an owner with
/// several sees which one. `gone` is Unix seconds.
export function diskText(stage: "week" | "day" | "gone", name: string, gone: number): string {
  const when = `${new Date(gone * 1000).toISOString().slice(0, 16).replace("T", " ")} UTC`;
  switch (stage) {
    case "week":
      return `${name} loses its disk on ${when}, 30 days after it last slept or woke. Wake it before then to keep its files.`;
    case "day":
      return `${name} loses its disk at ${when}. Wake it before then to keep its files. After that it starts clean.`;
    case "gone":
      return `${name} lost its disk at ${when}, 30 days after it last slept or woke. Its next wake starts clean.`;
  }
}

/// Writes the machine's snapshot clock to its row: `atMs` when a snapshot was
/// taken or restored, null when there is none. A new time starts the notices
/// over. A machine with no row (gone meanwhile) changes nothing.
export async function markDisk(env: Env, label: string, atMs: number | null): Promise<void> {
  const at = atMs === null ? null : Math.floor(atMs / 1000);
  await env.DB.prepare("UPDATE cloud_machines SET disk_at = ?1, disk_notice = 0, disk_synced = 1 WHERE label = ?2").bind(at, label).run();
}

interface Row {
  label: string;
  account_id: number;
  name: string;
  disk_at: number;
  disk_notice: number;
}

/// The daily check. Never throws, so one machine cannot stop the others, and
/// a step that fails is tried again by the next run.
export async function checkDisks(env: Env, now = nowSeconds()): Promise<void> {
  const ns = env.CLOUD_MACHINE;
  if (!ns) return;
  const stub = (label: string) => ns.get(ns.idFromName(label));
  await step("read", async () => {
    const rows = await env.DB.prepare(`SELECT label FROM cloud_machines WHERE disk_synced = 0 ORDER BY created_at LIMIT ${MAX_PER_RUN}`).all<{
      label: string;
    }>();
    for (const { label } of rows.results) {
      await step(label, async () => {
        const atMs = await stub(label).diskAt();
        // Only while nothing wrote it meanwhile: the object's own write is newer.
        await env.DB.prepare("UPDATE cloud_machines SET disk_at = ?1, disk_notice = 0, disk_synced = 1 WHERE label = ?2 AND disk_synced = 0")
          .bind(atMs === null ? null : Math.floor(atMs / 1000), label)
          .run();
      });
    }
  });
  await step("gone", async () => {
    for (const r of await due(env, now + MARGIN_SECONDS - KEPT_SECONDS)) {
      await step(r.label, async () => {
        // The object's clock decides: a wake this row has not seen keeps it.
        const atMs = await stub(r.label).forgetDisk();
        const at = atMs === null ? null : Math.floor(atMs / 1000);
        const moved = await env.DB.prepare(
          `UPDATE cloud_machines SET disk_at = ?1, disk_notice = CASE WHEN ?1 IS ?3 THEN disk_notice ELSE 0 END
           WHERE label = ?2 AND disk_at = ?3 AND disk_notice = ?4`,
        )
          .bind(at, r.label, r.disk_at, r.disk_notice)
          .run();
        if (at === null && r.disk_notice < 2 && moved.meta.changes > 0) await addNotice(env, r.account_id, diskText("gone", r.name, goneAt(r.disk_at)));
      });
    }
  });
  await warn(env, now, "day", 2, now + RUN_SECONDS + MARGIN_SECONDS - KEPT_SECONDS);
  await warn(env, now, "week", 1, now + WEEK_SECONDS + RUN_SECONDS + MARGIN_SECONDS - KEPT_SECONDS);
}

/// The machines with a snapshot taken or restored at or before `at`, oldest first.
async function due(env: Env, at: number, notice = 3): Promise<Row[]> {
  const rows = await env.DB.prepare(
    `SELECT label, account_id, name, disk_at, disk_notice FROM cloud_machines
     WHERE disk_at IS NOT NULL AND disk_at <= ?1 AND disk_notice < ?2 ORDER BY disk_at, label LIMIT ${MAX_PER_RUN}`,
  )
    .bind(at, notice)
    .all<Row>();
  return rows.results;
}

/// Sends the `stage` notice for each snapshot taken or restored at or before
/// `at` that has not had it. The row is marked first, in one statement with
/// the check, so two runs at once send it once; a notice that then fails is
/// lost rather than sent twice.
async function warn(env: Env, now: number, stage: "week" | "day", level: number, at: number): Promise<void> {
  await step(stage, async () => {
    for (const r of await due(env, at, level)) {
      // Gone already: the next run's `gone` step says so.
      if (goneAt(r.disk_at) <= now) continue;
      await step(r.label, async () => {
        const marked = await env.DB.prepare("UPDATE cloud_machines SET disk_notice = ?1 WHERE label = ?2 AND disk_at = ?3 AND disk_notice < ?1")
          .bind(level, r.label, r.disk_at)
          .run();
        if (marked.meta.changes > 0) await addNotice(env, r.account_id, diskText(stage, r.name, goneAt(r.disk_at)));
      });
    }
  });
}

/// Runs one part of the check, and logs it if it fails.
async function step(what: string, body: () => Promise<void>): Promise<void> {
  try {
    await body();
  } catch (e) {
    report("cloud disk check failed", e, { step: what });
  }
}
