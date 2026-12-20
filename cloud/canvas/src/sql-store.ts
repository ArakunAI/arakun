// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * The canvas inside its Durable Object's SQLite. Every write also marks the row dirty, so the
 * next flush copies it to the D1 index (canvas-do.ts).
 */
import type {
  Component,
  Decision,
  Frame,
  FrameKind,
  Guideline,
  Instance,
  Page,
  Store,
  Token,
} from "./model";
import { byteLength } from "./model";

export const DO_SCHEMA = `
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pages (id TEXT PRIMARY KEY, name TEXT NOT NULL, position INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS frames (
  id TEXT PRIMARY KEY, page TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
  x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL, z INTEGER NOT NULL,
  locked INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL, bytes INTEGER NOT NULL,
  rev INTEGER NOT NULL, rev_client TEXT, updated_at INTEGER NOT NULL, updated_by TEXT
);
CREATE INDEX IF NOT EXISTS frames_page ON frames (page, z);
CREATE TABLE IF NOT EXISTS components (
  id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, source TEXT NOT NULL, signature TEXT,
  description TEXT, usage TEXT, code TEXT, frame TEXT, instances INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS instances (
  id TEXT PRIMARY KEY, component TEXT NOT NULL, frame TEXT NOT NULL, props TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS tokens (
  name TEXT PRIMARY KEY, type TEXT NOT NULL, value TEXT NOT NULL, themes TEXT NOT NULL,
  description TEXT, position INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS themes (name TEXT PRIMARY KEY, position INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS guidelines (
  name TEXT PRIMARY KEY, title TEXT NOT NULL, summary TEXT, body TEXT, updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS decisions (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT NOT NULL, frame TEXT,
  created_at INTEGER NOT NULL, created_by TEXT
);
CREATE TABLE IF NOT EXISTS ops (
  seq INTEGER PRIMARY KEY, client TEXT, account TEXT, at INTEGER NOT NULL, op TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dirty (kind TEXT NOT NULL, id TEXT NOT NULL, mark INTEGER NOT NULL, PRIMARY KEY (kind, id));
`;

export type DirtyKind =
  | "frame"
  | "page"
  | "component"
  | "instance"
  | "token"
  | "themes"
  | "guideline"
  | "decision";

type Row = Record<string, SqlStorageValue>;
const str = (v: SqlStorageValue | undefined) => (v === null || v === undefined ? null : String(v));
const num = (v: SqlStorageValue | undefined) => Number(v ?? 0);
function json<T>(v: SqlStorageValue | undefined, fallback: T): T {
  if (v === null || v === undefined) return fallback;
  try {
    return JSON.parse(String(v)) as T;
  } catch {
    return fallback;
  }
}

export const rowToFrame = (r: Row): Frame => ({
  id: String(r.id),
  page: String(r.page),
  name: String(r.name),
  kind: String(r.kind) as FrameKind,
  x: num(r.x),
  y: num(r.y),
  w: num(r.w),
  h: num(r.h),
  z: num(r.z),
  locked: num(r.locked) === 1,
  source: String(r.source ?? ""),
  rev: num(r.rev),
  revClient: str(r.rev_client),
  updatedAt: num(r.updated_at),
  updatedBy: str(r.updated_by),
});

export const rowToComponent = (r: Row): Component => ({
  id: String(r.id),
  name: String(r.name),
  source: String(r.source ?? ""),
  signature: str(r.signature),
  description: str(r.description),
  usage: str(r.usage),
  code: json(r.code, null),
  frame: str(r.frame),
  instances: num(r.instances),
  updatedAt: num(r.updated_at),
});

export const rowToToken = (r: Row): Token => ({
  name: String(r.name),
  type: String(r.type),
  value: String(r.value),
  themes: json(r.themes, {}),
  description: str(r.description),
  position: num(r.position),
});

export const rowToInstance = (r: Row): Instance => ({
  id: String(r.id),
  component: String(r.component),
  frame: String(r.frame),
  props: json(r.props, {}),
  createdAt: num(r.created_at),
});

export class SqlStore implements Store {
  /** Seq the dirty marks carry; the flush clears a mark only if no later write replaced it. */
  mark = 0;

  constructor(private sql: SqlStorage) {}

  private dirty(kind: DirtyKind, id: string) {
    this.sql.exec(
      "INSERT INTO dirty (kind, id, mark) VALUES (?, ?, ?) ON CONFLICT (kind, id) DO UPDATE SET mark = excluded.mark",
      kind,
      id,
      this.mark,
    );
  }

  frame(id: string) {
    const r = this.sql.exec("SELECT * FROM frames WHERE id = ?", id).toArray()[0];
    return r ? rowToFrame(r) : null;
  }
  putFrame(f: Frame) {
    this.sql.exec(
      `INSERT OR REPLACE INTO frames (id, page, name, kind, x, y, w, h, z, locked, source, bytes, rev, rev_client, updated_at, updated_by)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      f.id,
      f.page,
      f.name,
      f.kind,
      f.x,
      f.y,
      f.w,
      f.h,
      f.z,
      f.locked ? 1 : 0,
      f.source,
      byteLength(f.source),
      f.rev,
      f.revClient,
      f.updatedAt,
      f.updatedBy,
    );
    this.dirty("frame", f.id);
  }
  deleteFrame(id: string) {
    this.sql.exec("DELETE FROM frames WHERE id = ?", id);
    this.dirty("frame", id);
  }
  maxZ(page: string) {
    const r = this.sql.exec("SELECT MAX(z) AS z FROM frames WHERE page = ?", page).one();
    return r.z === null ? -1 : Number(r.z);
  }
  frameCount(page: string) {
    return num(this.sql.exec("SELECT COUNT(*) AS n FROM frames WHERE page = ?", page).one().n);
  }

  pages(): Page[] {
    return this.sql
      .exec("SELECT id, name, position FROM pages ORDER BY position")
      .toArray()
      .map((r) => ({ id: String(r.id), name: String(r.name), position: num(r.position) }));
  }
  putPage(p: Page) {
    this.sql.exec(
      "INSERT OR REPLACE INTO pages (id, name, position) VALUES (?, ?, ?)",
      p.id,
      p.name,
      p.position,
    );
    this.dirty("page", p.id);
  }
  deletePage(id: string) {
    this.sql.exec("DELETE FROM pages WHERE id = ?", id);
    this.dirty("page", id);
  }

  component(idOrName: string) {
    const r =
      this.sql.exec("SELECT * FROM components WHERE id = ?", idOrName).toArray()[0] ??
      this.sql.exec("SELECT * FROM components WHERE name = ?", idOrName).toArray()[0];
    return r ? rowToComponent(r) : null;
  }
  putComponent(c: Component) {
    this.sql.exec(
      `INSERT OR REPLACE INTO components (id, name, source, signature, description, usage, code, frame, instances, updated_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      c.id,
      c.name,
      c.source,
      c.signature,
      c.description,
      c.usage,
      c.code ? JSON.stringify(c.code) : null,
      c.frame,
      c.instances,
      c.updatedAt,
    );
    this.dirty("component", c.id);
  }
  deleteComponent(id: string) {
    this.sql.exec("DELETE FROM components WHERE id = ?", id);
    this.dirty("component", id);
  }
  instance(id: string): Instance | null {
    const r = this.sql.exec("SELECT * FROM instances WHERE id = ?", id).toArray()[0];
    return r ? rowToInstance(r) : null;
  }
  putInstance(i: Instance) {
    this.sql.exec(
      "INSERT OR REPLACE INTO instances (id, component, frame, props, created_at) VALUES (?, ?, ?, ?, ?)",
      i.id,
      i.component,
      i.frame,
      JSON.stringify(i.props),
      i.createdAt,
    );
    this.dirty("instance", i.id);
  }
  deleteInstances(by: { component?: string; frame?: string }) {
    const rows = this.sql
      .exec(
        "SELECT * FROM instances WHERE component = ? OR frame = ?",
        by.component ?? null,
        by.frame ?? null,
      )
      .toArray()
      .map(rowToInstance);
    for (const r of rows) {
      this.sql.exec("DELETE FROM instances WHERE id = ?", r.id);
      this.dirty("instance", r.id);
    }
    return rows;
  }

  tokens() {
    return this.sql.exec("SELECT * FROM tokens ORDER BY position").toArray().map(rowToToken);
  }
  putToken(t: Token) {
    this.sql.exec(
      "INSERT OR REPLACE INTO tokens (name, type, value, themes, description, position) VALUES (?, ?, ?, ?, ?, ?)",
      t.name,
      t.type,
      t.value,
      JSON.stringify(t.themes),
      t.description,
      t.position,
    );
    this.dirty("token", t.name);
  }
  deleteToken(name: string) {
    this.sql.exec("DELETE FROM tokens WHERE name = ?", name);
    this.dirty("token", name);
  }
  themes() {
    return this.sql
      .exec("SELECT name FROM themes ORDER BY position")
      .toArray()
      .map((r) => String(r.name));
  }
  setThemes(names: string[]) {
    this.sql.exec("DELETE FROM themes");
    names.forEach((n, i) => {
      this.sql.exec("INSERT OR REPLACE INTO themes (name, position) VALUES (?, ?)", n, i);
    });
    this.dirty("themes", "*");
  }

  guideline(name: string): Guideline | null {
    const r = this.sql.exec("SELECT * FROM guidelines WHERE name = ?", name).toArray()[0];
    return r
      ? {
          name: String(r.name),
          title: String(r.title),
          summary: str(r.summary),
          body: str(r.body),
          updatedAt: num(r.updated_at),
        }
      : null;
  }
  guidelines(): Guideline[] {
    return this.sql
      .exec("SELECT * FROM guidelines ORDER BY name")
      .toArray()
      .map((r) => ({
        name: String(r.name),
        title: String(r.title),
        summary: str(r.summary),
        body: str(r.body),
        updatedAt: num(r.updated_at),
      }));
  }
  putGuideline(g: Guideline) {
    this.sql.exec(
      "INSERT OR REPLACE INTO guidelines (name, title, summary, body, updated_at) VALUES (?, ?, ?, ?, ?)",
      g.name,
      g.title,
      g.summary,
      g.body,
      g.updatedAt,
    );
    this.dirty("guideline", g.name);
  }
  deleteGuideline(name: string) {
    this.sql.exec("DELETE FROM guidelines WHERE name = ?", name);
    this.dirty("guideline", name);
  }

  decisions(): Decision[] {
    return this.sql
      .exec("SELECT * FROM decisions ORDER BY created_at, id")
      .toArray()
      .map((r) => ({
        id: String(r.id),
        title: String(r.title),
        body: String(r.body),
        frame: str(r.frame),
        createdAt: num(r.created_at),
        createdBy: str(r.created_by),
      }));
  }
  putDecision(d: Decision) {
    this.sql.exec(
      "INSERT OR REPLACE INTO decisions (id, title, body, frame, created_at, created_by) VALUES (?, ?, ?, ?, ?, ?)",
      d.id,
      d.title,
      d.body,
      d.frame,
      d.createdAt,
      d.createdBy,
    );
    this.dirty("decision", d.id);
  }
}
