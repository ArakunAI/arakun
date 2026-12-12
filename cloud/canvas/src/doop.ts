// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * Doop's canvas export (a folder with canvas.json, frames/<id>.html, assets/<file> and
 * export-report.json) turned into an import bundle. Pure: the caller reads the files and
 * uploads the assets, and passes what it got.
 *
 * Frames point at their pictures as `../assets/<file>`; each becomes the uploaded asset's
 * `/assets/<sha256>.<ext>`, which the backend serves. References to files the export does not
 * have are left as they are and counted.
 */
import type { BundleFrame, BundleInput, BundleInstance } from "./bundle";

export interface DoopFrame {
  id: string;
  pageId: string;
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
  updatedAt?: string | null;
  updatedBy?: string | null;
  htmlBytes?: number;
  html_path: string;
  approvalStatus?: string;
  /** get_frame's instance list: the instances placed in this frame. */
  instances?: {
    instance_id: string;
    component_id: string;
    component?: string;
    props?: Record<string, unknown>;
    overridden_parts?: unknown[];
  }[];
}

export interface DoopExport {
  id: string;
  name: string;
  source?: string;
  exportedAt?: string;
  note?: string;
  pages: { id: string; name: string }[];
  frames: DoopFrame[];
  guidelines?: { name: string; title?: string; summary?: string | null; body?: string | null }[];
  references?: unknown[];
  components?: {
    id: string;
    name: string;
    signature?: string | null;
    description?: string | null;
    usage?: string | null;
    instances?: number;
    code?: Record<string, unknown> | null;
    /** The component's CSS and template (get_component), as one piece of HTML. */
    html?: string | null;
    /** The frame that holds the component's main (get_component's main_frame_id). */
    frame?: string | null;
    props?: unknown[];
    slots?: unknown[];
    rev?: number;
  }[];
  webFonts?: string[];
  tokens?: {
    name: string;
    type: string;
    value: string;
    themes?: Record<string, string>;
    description?: string | null;
  }[];
  tokenThemes?: string[];
  existingStyle?: unknown;
}

export interface RewriteStats {
  /** References replaced with an uploaded asset's path. */
  rewritten: number;
  /** `../assets/…` references to files the export does not have. */
  missing: string[];
}

export interface DoopStats extends RewriteStats {
  /** Instances of components the canvas no longer has (deleted in Doop): not loaded. */
  orphanInstances: number;
}

// The name is the export's (a hash, then an extension): a period after it ends a sentence.
const ASSET_REF = /\.\.\/assets\/([A-Za-z0-9_-]+(?:\.[A-Za-z0-9]+)?)/g;

export function rewriteAssets(html: string, paths: Map<string, string>, stats: RewriteStats) {
  return html.replace(ASSET_REF, (whole, file: string) => {
    const path = paths.get(file);
    if (!path) {
      if (!stats.missing.includes(file)) stats.missing.push(file);
      return whole;
    }
    stats.rewritten++;
    return path;
  });
}

const MASTER = /data-doop-component="([^"]+)"/g;

function findMasters(html: string, frameId: string, master: Map<string, string>): string {
  for (const m of html.matchAll(MASTER)) if (m[1] && !master.has(m[1])) master.set(m[1], frameId);
  return html;
}

/**
 * The bundle for a Doop export. `html(path)` returns a frame's file (`frames/<id>.html`);
 * `assets` maps a file name in `assets/` to the path the upload answered.
 */
export function bundleFromDoop(
  doc: DoopExport,
  html: (path: string) => string,
  assets: Map<string, string>,
): {
  bundle: BundleInput & { frames: BundleFrame[]; instances: BundleInstance[] };
  stats: DoopStats;
} {
  const stats: DoopStats = { rewritten: 0, missing: [], orphanInstances: 0 };
  // A component's definition is the frame whose HTML marks an element with its id.
  const master = new Map<string, string>();
  const frames: BundleFrame[] = doc.frames.map((f) => ({
    id: f.id,
    page: f.pageId,
    name: f.name,
    kind: "html",
    x: f.x,
    y: f.y,
    w: Math.max(1, f.width),
    h: Math.max(1, f.height),
    source: rewriteAssets(findMasters(html(f.html_path), f.id, master), assets, stats),
    ...(f.updatedAt && !Number.isNaN(Date.parse(f.updatedAt))
      ? { updatedAt: Date.parse(f.updatedAt) }
      : {}),
    updatedBy: f.updatedBy ?? null,
  }));
  // Doop numbers instances per frame, so the row id carries the frame's.
  const componentIds = new Set((doc.components ?? []).map((c) => c.id));
  const instances: BundleInstance[] = [];
  for (const f of doc.frames)
    for (const i of f.instances ?? []) {
      if (!componentIds.has(i.component_id)) {
        stats.orphanInstances++;
        continue;
      }
      const props: Record<string, string> = {};
      for (const [k, v] of Object.entries(i.props ?? {}))
        props[k] = rewriteAssets(typeof v === "string" ? v : JSON.stringify(v), assets, stats);
      instances.push({
        id: `${f.id}.${i.instance_id}`,
        component: i.component_id,
        frame: f.id,
        props,
      });
    }
  return {
    stats,
    bundle: {
      id: doc.id,
      name: doc.name,
      source: doc.source ?? null,
      webFonts: doc.webFonts ?? [],
      info: {
        origin: "doop",
        doopId: doc.id,
        exportedAt: doc.exportedAt ?? null,
        note: doc.note ?? null,
        references: doc.references?.length ?? 0,
        existingStyle: doc.existingStyle ?? null,
      },
      pages: doc.pages.map((p) => ({ id: p.id, name: p.name })),
      frames,
      instances,
      components: (doc.components ?? []).map((c) => ({
        id: c.id,
        name: c.name,
        source: c.html ? rewriteAssets(c.html, assets, stats) : "",
        signature: c.signature ?? null,
        description: c.description ?? null,
        usage: c.usage ?? null,
        code: doopCode(c),
        frame: c.frame ?? master.get(c.id) ?? null,
        instances: c.instances ?? 0,
      })),
      tokens: (doc.tokens ?? []).map((t) => ({
        name: t.name,
        type: t.type,
        value: t.value,
        themes: t.themes ?? {},
        description: t.description ?? null,
      })),
      themes: doc.tokenThemes ?? [],
      guidelines: (doc.guidelines ?? []).map((g) => ({
        name: g.name,
        title: g.title ?? g.name,
        summary: g.summary ?? null,
        body: g.body ? rewriteAssets(g.body, assets, stats) : null,
      })),
    },
  };
}

/**
 * Where the component lives in code (Doop's `code`), with Doop's prop and slot definitions
 * under `doop`: the backend has no columns for them, and its `{{prop}}` placeholders are not
 * how a Doop template marks its props (`data-doop-prop`).
 */
function doopCode(
  c: NonNullable<DoopExport["components"]>[number],
): Record<string, unknown> | null {
  const doop = {
    ...(c.props ? { props: c.props } : {}),
    ...(c.slots ? { slots: c.slots } : {}),
    ...(c.rev !== undefined ? { rev: c.rev } : {}),
  };
  if (!c.code && !Object.keys(doop).length) return null;
  return { ...(c.code ?? {}), ...(Object.keys(doop).length ? { doop } : {}) };
}

/** The instances of the frames in `part`. */
export function instancesFor<T extends { frame: string }>(
  instances: T[],
  part: { id: string }[],
): T[] {
  const ids = new Set(part.map((f) => f.id));
  return instances.filter((i) => ids.has(i.frame));
}

/**
 * Splits frames into parts of about `maxBytes` of source each (a frame bigger than that goes
 * alone), so each import request stays small.
 */
export function chunkFrames<T extends { source: string }>(frames: T[], maxBytes: number): T[][] {
  const parts: T[][] = [];
  let part: T[] = [];
  let bytes = 0;
  for (const f of frames) {
    const b = f.source.length * 2;
    if (part.length && bytes + b > maxBytes) {
      parts.push(part);
      part = [];
      bytes = 0;
    }
    part.push(f);
    bytes += b;
  }
  if (part.length) parts.push(part);
  return parts;
}
