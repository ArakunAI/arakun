// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * D1: the index and control plane. The live state of a canvas (HTML, scene source, the
 * order of edits) is in its Durable Object; these tables are a copy the DO writes back in
 * batches, so lists and lookups across canvases never wake every DO.
 *
 * - Ids: text. Imported rows keep Doop's ids; new ones are random. Rows that belong to a
 *   canvas are keyed by (canvas_id, id), so the same id in two canvases (a re-import under
 *   another id) cannot collide.
 * - Times: integer ms since the epoch.
 * - Account ids: Arakun's (the GitHub id the account Worker's GET /me answers), as text.
 */
import { index, integer, primaryKey, real, sqliteTable, text } from "drizzle-orm/sqlite-core";

const ts = () => integer({ mode: "number" });

/** Who may use the backend at all. Being here is necessary, not sufficient. */
export const allowlist = sqliteTable("allowlist", {
  accountId: text().primaryKey(),
  note: text(),
  createdAt: ts().notNull(),
});

export const workspaces = sqliteTable("workspaces", {
  id: text().primaryKey(),
  name: text().notNull(),
  ownerId: text().notNull(),
  createdAt: ts().notNull(),
  updatedAt: ts().notNull(),
});

export const canvases = sqliteTable(
  "canvases",
  {
    id: text().primaryKey(),
    workspaceId: text()
      .notNull()
      .references(() => workspaces.id),
    name: text().notNull(),
    ownerId: text().notNull(),
    /** Where it was imported from (a Doop URL), if anywhere. */
    source: text(),
    /** Last operation number the index reflects. */
    seq: integer().notNull().default(0),
    pageCount: integer().notNull().default(0),
    frameCount: integer().notNull().default(0),
    bytes: integer().notNull().default(0),
    createdAt: ts().notNull(),
    updatedAt: ts().notNull(),
  },
  (t) => [index("canvases_owner").on(t.ownerId)],
);

export const ROLES = ["owner", "editor", "viewer"] as const;

export const permissions = sqliteTable(
  "permissions",
  {
    canvasId: text()
      .notNull()
      .references(() => canvases.id, { onDelete: "cascade" }),
    accountId: text().notNull(),
    role: text({ enum: ROLES }).notNull(),
    createdAt: ts().notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.canvasId, t.accountId] }),
    index("permissions_account").on(t.accountId),
  ],
);

export const pages = sqliteTable(
  "pages",
  {
    id: text().notNull(),
    canvasId: text().notNull(),
    name: text().notNull(),
    position: integer().notNull(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.id] })],
);

export const FRAME_KINDS = ["html", "scene"] as const;

export const frames = sqliteTable(
  "frames",
  {
    id: text().notNull(),
    canvasId: text().notNull(),
    pageId: text().notNull(),
    name: text().notNull(),
    kind: text({ enum: FRAME_KINDS }).notNull(),
    x: real().notNull(),
    y: real().notNull(),
    w: real().notNull(),
    h: real().notNull(),
    z: integer().notNull(),
    locked: integer({ mode: "boolean" }).notNull().default(false),
    bytes: integer().notNull(),
    updatedAt: ts().notNull(),
    updatedBy: text(),
  },
  (t) => [
    primaryKey({ columns: [t.canvasId, t.id] }),
    index("frames_id").on(t.id),
    index("frames_canvas_page").on(t.canvasId, t.pageId),
  ],
);

/** Snapshots of a canvas: the state itself is gzipped JSON in R2 at `r2Key`. */
export const versions = sqliteTable(
  "versions",
  {
    id: text().primaryKey(),
    canvasId: text().notNull(),
    seq: integer().notNull(),
    label: text(),
    r2Key: text().notNull(),
    bytes: integer().notNull(),
    createdAt: ts().notNull(),
    createdBy: text(),
  },
  (t) => [index("versions_canvas").on(t.canvasId, t.seq)],
);

export const decisions = sqliteTable(
  "decisions",
  {
    id: text().notNull(),
    canvasId: text().notNull(),
    title: text().notNull(),
    body: text().notNull(),
    frameId: text(),
    createdAt: ts().notNull(),
    createdBy: text(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.id] })],
);

export const guidelines = sqliteTable(
  "guidelines",
  {
    canvasId: text().notNull(),
    name: text().notNull(),
    title: text().notNull(),
    summary: text(),
    /** Null when the import only knew its title (Doop's export lists them without a body). */
    body: text(),
    updatedAt: ts().notNull(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.name] })],
);

export const tokens = sqliteTable(
  "tokens",
  {
    canvasId: text().notNull(),
    name: text().notNull(),
    type: text().notNull(),
    value: text().notNull(),
    /** JSON object: theme name → value. */
    themes: text().notNull().default("{}"),
    description: text(),
    position: integer().notNull(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.name] })],
);

export const tokenThemes = sqliteTable(
  "token_themes",
  {
    canvasId: text().notNull(),
    name: text().notNull(),
    position: integer().notNull(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.name] })],
);

export const components = sqliteTable(
  "components",
  {
    id: text().notNull(),
    canvasId: text().notNull(),
    name: text().notNull(),
    signature: text(),
    description: text(),
    usage: text(),
    bytes: integer().notNull().default(0),
    /** The frame that shows the component itself (its definition), if any. */
    frameId: text(),
    /** Instances Doop counted at import plus the ones placed here since. */
    instances: integer().notNull().default(0),
    /** JSON: where it lives in Arakun's code ({name, path, snippet}), if known. */
    code: text(),
    updatedAt: ts().notNull(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.id] })],
);

export const componentInstances = sqliteTable(
  "component_instances",
  {
    id: text().notNull(),
    canvasId: text().notNull(),
    componentId: text().notNull(),
    frameId: text().notNull(),
    /** JSON object of the props it was placed with. */
    props: text().notNull().default("{}"),
    createdAt: ts().notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.canvasId, t.id] }),
    index("instances_component").on(t.canvasId, t.componentId),
  ],
);

/** Uploaded files, content-addressed: `hash` is the SHA-256 of the bytes (hex). */
export const assets = sqliteTable("assets", {
  hash: text().primaryKey(),
  contentType: text().notNull(),
  bytes: integer().notNull(),
  name: text(),
  createdAt: ts().notNull(),
  createdBy: text(),
});
