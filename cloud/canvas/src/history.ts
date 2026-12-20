// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * A canvas as it was at an earlier seq: a starting state (a snapshot from R2, or the empty
 * canvas POST /canvases makes) with the kept ops after it replayed over a MemoryStore. Ops are
 * stored normalized, so the replay gives what the server had at each seq.
 */
import { applyOp, type Component, type Frame, MemoryStore, type Page, type Token } from "./model";
import type { Op } from "./ops";
import type { NumberedOp } from "./protocol";
import { rowToInstance } from "./sql-store";

type Row = Record<string, SqlStorageValue>;

/**
 * What the DO's snapshot() writes to R2 (canvas-do.ts `exported`), as far as a replay needs:
 * frames, components and tokens in the model's shape, the other tables as raw rows.
 */
export interface SnapshotState {
  seq: number;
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

/** The pages an op names. */
function pagesOf(op: Op): string[] {
  switch (op.op) {
    case "create_frame":
    case "create_scene_frame":
      return op.page ? [op.page] : [];
    case "set_page":
    case "rename_page":
    case "delete_page":
      return [op.page];
    case "reorder_pages":
      return op.order;
    default:
      return [];
  }
}

/**
 * The canvas POST /canvases made, before seq 1: one page, "Page 1", made without an op. Its id
 * is the one page that no create_page in the log made but that an op names or the canvas still
 * has. Only valid when the log goes back to seq 1. Null when it cannot be told apart.
 */
export function emptyStart(log: NumberedOp[], pagesNow: string[]): MemoryStore | null {
  const made = new Set<string>();
  const named = new Set(pagesNow);
  for (const { op } of log) {
    if (op.op === "create_page" && op.id) made.add(op.id);
    for (const p of pagesOf(op)) named.add(p);
  }
  const first = [...named].filter((p) => !made.has(p));
  if (first.length !== 1) return null;
  const store = new MemoryStore();
  store.putPage({ id: first[0] as string, name: "Page 1", position: 0 });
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

export type FrameAt =
  | { ok: true; frame: Frame; version: string | null }
  | { ok: false; code: "future" | "history_gone" | "not_found"; message: string };
