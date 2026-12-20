// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * A canvas as it was at an earlier seq: a starting state (a snapshot from R2, or the empty
 * canvas POST /canvases makes) with the kept ops after it replayed over a MemoryStore. Ops are
 * stored normalized, so the replay gives what the server had at each seq.
 */

import { report } from "../../src/telemetry";
import { applyOp, type Component, type Frame, MemoryStore, type Page, type Token } from "./model";
import type { NumberedOp } from "./protocol";
import { rowToInstance } from "./sql-store";

type Row = Record<string, SqlStorageValue>;

/**
 * What the DO's snapshot() writes to R2 (canvas-do.ts `exported`), as far as a replay needs:
 * frames, components and tokens in the model's shape, the other tables as raw rows.
 */
export interface SnapshotState {
  seq: number;
  /** Missing in snapshots from before generations. */
  generation?: string;
  pages: Page[];
  frames: Frame[];
  components: Component[];
  instances: Row[];
  tokens: Token[];
  themes: string[];
  guidelines: Row[];
  decisions: Row[];
}

const text = (v: SqlStorageValue | undefined) => (v === null || v === undefined ? null : String(v));

export function storeFromSnapshot(s: SnapshotState): MemoryStore {
  const store = new MemoryStore();
  for (const p of s.pages) store.putPage(p);
  for (const f of s.frames) store.putFrame(f);
  for (const c of s.components) store.putComponent(c);
  for (const i of s.instances) store.putInstance(rowToInstance(i));
  for (const t of s.tokens) store.putToken(t);
  store.setThemes(s.themes);
  for (const g of s.guidelines)
    store.putGuideline({
      name: String(g.name),
      title: String(g.title),
      summary: text(g.summary),
      body: text(g.body),
      updatedAt: Number(g.updated_at),
    });
  for (const d of s.decisions)
    store.putDecision({
      id: String(d.id),
      title: String(d.title),
      body: String(d.body),
      frame: text(d.frame),
      createdAt: Number(d.created_at),
      createdBy: text(d.created_by),
    });
  return store;
}

/** The empty canvas POST /canvases makes: one page, "Page 1", made without an op. */
export function emptyStart(firstPage: string): MemoryStore {
  const store = new MemoryStore();
  store.putPage({ id: firstPage, name: "Page 1", position: 0 });
  return store;
}

/** Applies the ops after the store's state up to and including `at`. */
export function replay(store: MemoryStore, log: NumberedOp[], at: number): MemoryStore {
  for (const n of log) {
    if (n.seq > at) break;
    applyOp(store, n.op, { seq: n.seq, client: n.client, account: n.account, now: n.at });
  }
  return store;
}

/** What CanvasDO.history() answers. */
export interface History {
  seq: number;
  generation: string;
  /** Whether every op between the starting point and `at` is still in the log. */
  kept: boolean;
  ops: NumberedOp[];
  /** At the current seq: the frame as it is, without a replay. */
  now?: Frame | null;
  /** Starting from the empty canvas: its first page, or null when it cannot be told. */
  firstPage?: string | null;
}

/**
 * Snapshots bigger than this (gzipped) are not loaded to rebuild from: unpacked and parsed they
 * would come close to a Worker's memory.
 */
export const MAX_REBUILD_BYTES = 2 * 1024 * 1024;

export interface Base {
  id: string;
  seq: number;
  key: string;
  /** Gzipped. */
  bytes: number;
}

export type FrameAt =
  | { ok: true; frame: Frame; version: string | null }
  | { ok: false; code: "future" | "history_gone" | "not_found" | "too_large"; message: string };

/**
 * The frame as it was at `at`, rebuilt here in the Worker from `base` (or the empty canvas) and
 * the ops `history` brings.
 */
export async function frameAt(
  assets: R2Bucket,
  id: string,
  at: number,
  base: Base | null,
  history: History,
): Promise<FrameAt> {
  if (at > history.seq)
    return {
      ok: false,
      code: "future",
      message: `seq ${at} is after the canvas's seq ${history.seq}`,
    };
  const gone = (why: string) =>
    ({
      ok: false,
      code: "history_gone",
      message: `the canvas's history at seq ${at} is no longer kept: ${why}`,
    }) as const;
  let frame: Frame | null;
  if (history.now !== undefined) {
    frame = history.now;
    base = null;
  } else {
    if (!history.kept)
      return gone("the ops between the latest version at or before it and it are gone");
    let store: MemoryStore;
    if (base) {
      if (base.bytes > MAX_REBUILD_BYTES)
        return {
          ok: false,
          code: "too_large",
          message: `version ${base.id} is ${base.bytes} bytes gzipped; frames are rebuilt only from versions up to ${MAX_REBUILD_BYTES}`,
        };
      const obj = await assets.get(base.key);
      if (!obj) {
        report("a version's snapshot is missing", new Error(base.key));
        return gone(`version ${base.id} is missing its snapshot`);
      }
      const state = (await new Response(
        obj.body.pipeThrough(new DecompressionStream("gzip")),
      ).json()) as SnapshotState;
      // A snapshot without a generation predates them and could belong to an earlier canvas
      // under this id, so it is not used.
      if (state.generation !== history.generation)
        return gone(`version ${base.id} is not from this canvas's current life`);
      store = storeFromSnapshot(state);
    } else {
      if (!history.firstPage) return gone("there is no version at or before it");
      store = emptyStart(history.firstPage);
    }
    frame = replay(store, history.ops, at).frame(id);
  }
  if (!frame)
    return { ok: false, code: "not_found", message: `frame ${id} not found at seq ${at}` };
  return { ok: true, frame, version: base?.id ?? null };
}
