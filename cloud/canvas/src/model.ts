// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * What an operation does, written once against a small Store interface. The Durable Object
 * runs it over its SQLite (canvas-do.ts); a client runs the same code over memory
 * (MemoryStore) to replay the numbered ops the server broadcasts. Ops come back normalized
 * (generated ids, resolved z and positions filled in), so a replay needs no randomness and
 * gives the same state everywhere.
 */
import { MAX_SOURCE_BYTES, type Op, OpError } from "./ops";

export type FrameKind = "html" | "scene";

export interface Frame {
  id: string;
  page: string;
  name: string;
  kind: FrameKind;
  x: number;
  y: number;
  w: number;
  h: number;
  z: number;
  locked: boolean;
  /** HTML for an html frame, Rhai for a scene frame. */
  source: string;
  /** Seq of the last change to `source`, and the client that made it. */
  rev: number;
  revClient: string | null;
  updatedAt: number;
  updatedBy: string | null;
}

export interface Page {
  id: string;
  name: string;
  position: number;
}

export interface Component {
  id: string;
  name: string;
  source: string;
  signature: string | null;
  description: string | null;
  usage: string | null;
  code: Record<string, unknown> | null;
  /** The frame that shows the component itself (its definition), if any. */
  frame: string | null;
  instances: number;
  updatedAt: number;
}

export interface Instance {
  id: string;
  component: string;
  frame: string;
  props: Record<string, string>;
  createdAt: number;
}

export interface Token {
  name: string;
  type: string;
  value: string;
  themes: Record<string, string>;
  description: string | null;
  position: number;
}

export interface Guideline {
  name: string;
  title: string;
  summary: string | null;
  body: string | null;
  updatedAt: number;
}

export interface Decision {
  id: string;
  title: string;
  body: string;
  frame: string | null;
  createdAt: number;
  createdBy: string | null;
}

export interface Store {
  frame(id: string): Frame | null;
  putFrame(f: Frame): void;
  deleteFrame(id: string): void;
  /** Highest z on the page, or -1 when it is empty. */
  maxZ(page: string): number;
  frameCount(page: string): number;

  pages(): Page[];
  putPage(p: Page): void;
  deletePage(id: string): void;

  component(idOrName: string): Component | null;
  putComponent(c: Component): void;
  deleteComponent(id: string): void;
  instance(id: string): Instance | null;
  putInstance(i: Instance): void;
  /** Removes the instances of a component or in a frame, and answers the ones removed. */
  deleteInstances(by: { component?: string; frame?: string }): Instance[];

  tokens(): Token[];
  putToken(t: Token): void;
  deleteToken(name: string): void;
  themes(): string[];
  setThemes(names: string[]): void;

  guideline(name: string): Guideline | null;
  putGuideline(g: Guideline): void;
  deleteGuideline(name: string): void;

  putDecision(d: Decision): void;
}

export interface ApplyContext {
  seq: number;
  /** Who sent it: the client id (one per app window or CLI run) and the account. */
  client: string | null;
  account: string | null;
  now: number;
  /** The last seq the client had seen. Absent on replay, where nothing can conflict. */
  base?: number;
  /** The first seq of the batch this op is in: earlier ops in it are the sender's own. */
  batch?: number;
  newId?: () => string;
}

const ALPHABET = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/** A 10-character random id, the shape Doop used, so imported and new ids look alike. */
export function newId(): string {
  // Bytes from 248 up are dropped: 248 is the largest multiple of 62 below
  // 256, so every character is equally likely.
  const limit = 256 - (256 % ALPHABET.length);
  let s = "";
  while (s.length < 10) {
    for (const b of crypto.getRandomValues(new Uint8Array(16))) {
      if (b < limit && s.length < 10) s += ALPHABET[b % ALPHABET.length];
    }
  }
  return s;
}

const encoder = new TextEncoder();
export const byteLength = (s: string) => encoder.encode(s).length;

export function checkSize(source: string, what: string) {
  const bytes = byteLength(source);
  if (bytes > MAX_SOURCE_BYTES)
    throw new OpError("too_large", `${what} is ${bytes} bytes; the limit is ${MAX_SOURCE_BYTES}`);
}

function countOf(haystack: string, needle: string, stopAt = 2): number {
  let n = 0;
  let i = haystack.indexOf(needle);
  while (i !== -1 && n < stopAt) {
    n++;
    i = haystack.indexOf(needle, i + needle.length);
  }
  return n;
}

/**
 * Applies find/replace edits in order, each to the result of the one before. Every `find`
 * must occur exactly once at its turn; otherwise nothing is applied and the error names the
 * edit.
 */
export function applyEdits(source: string, edits: { find: string; replace: string }[]): string {
  let out = source;
  edits.forEach((e, i) => {
    const n = countOf(out, e.find);
    if (n === 0) throw new OpError("no_match", `edit ${i}: find text not found`, { edit: i });
    if (n > 1)
      throw new OpError("ambiguous", `edit ${i}: find text occurs more than once`, { edit: i });
    const at = out.indexOf(e.find);
    // A string never has more UTF-16 units than UTF-8 bytes, so this cheap check stops an
    // edit that grows the source past the limit, even when a later edit would shrink it.
    if (out.length - e.find.length + e.replace.length > MAX_SOURCE_BYTES)
      throw new OpError("too_large", `edit ${i}: the source would pass ${MAX_SOURCE_BYTES} bytes`, {
        edit: i,
      });
    out = out.slice(0, at) + e.replace + out.slice(at + e.find.length);
  });
  return out;
}

const escapeHtml = (s: string) =>
  s.replace(
    /[&<>"']/g,
    (c) => `&${{ "&": "amp", "<": "lt", ">": "gt", '"': "quot", "'": "#39" }[c]};`,
  );

/** A component's source with `{{prop}}` placeholders filled (escaped) and unknown ones emptied. */
export function renderInstance(c: Component, instanceId: string, props: Record<string, string>) {
  const body = c.source.replace(/\{\{\s*([\w-]+)\s*\}\}/g, (_, k: string) =>
    escapeHtml(props[k] ?? ""),
  );
  return `<div data-component="${escapeHtml(c.name)}" data-instance="${escapeHtml(instanceId)}">${body}</div>`;
}

export interface Applied {
  /** The op as numbered and broadcast: ids, z and positions resolved. */
  op: Op;
  /** The id the op created or touched, when it has one. */
  id?: string;
}

function needFrame(s: Store, id: string, kind?: FrameKind): Frame {
  const f = s.frame(id);
  if (!f) throw new OpError("not_found", `frame ${id} not found`, { frame: id });
  if (kind && f.kind !== kind)
    throw new OpError("wrong_kind", `frame ${id} is a ${f.kind} frame`, { frame: id });
  return f;
}

function needPage(s: Store, id: string): Page {
  const p = s.pages().find((p) => p.id === id);
  if (!p) throw new OpError("not_found", `page ${id} not found`, { page: id });
  return p;
}

function firstPage(s: Store): Page {
  const p = s.pages()[0];
  if (!p) throw new OpError("not_found", "the canvas has no pages");
  return p;
}

function touch(f: Frame, ctx: ApplyContext): Frame {
  return { ...f, updatedAt: ctx.now, updatedBy: ctx.account };
}

function setSource(f: Frame, source: string, ctx: ApplyContext): Frame {
  checkSize(source, `frame ${f.id}`);
  return { ...touch(f, ctx), source, rev: ctx.seq, revClient: ctx.client };
}

/**
 * patch_html made against an old view of a frame that someone else has since changed is
 * refused with the frame's current HTML, so the client can redo its edits on it. Edits from
 * the same client, or earlier in the same batch, are its own history and never conflict. A
 * sender without a client id cannot show a change was its own, so only its batch counts.
 */
function checkBase(f: Frame, ctx: ApplyContext) {
  if (ctx.base === undefined || f.rev <= ctx.base) return;
  if (ctx.batch !== undefined && f.rev >= ctx.batch) return;
  if (ctx.client === null || f.revClient !== ctx.client)
    throw new OpError("conflict", `frame ${f.id} changed since seq ${ctx.base}`, {
      frame: f.id,
      rev: f.rev,
      html: f.source,
    });
}

function reposition(pages: Page[], s: Store) {
  pages.forEach((p, i) => {
    if (p.position !== i) s.putPage({ ...p, position: i });
  });
}

export function applyOp(s: Store, op: Op, ctx: ApplyContext): Applied {
  const mint = ctx.newId ?? newId;
  switch (op.op) {
    case "create_frame":
    case "create_scene_frame": {
      const fid = op.id ?? mint();
      if (s.frame(fid)) throw new OpError("exists", `frame ${fid} already exists`, { frame: fid });
      const page = op.page ? needPage(s, op.page).id : firstPage(s).id;
      const z = op.z ?? s.maxZ(page) + 1;
      const kind: FrameKind = op.op === "create_frame" ? "html" : "scene";
      const source = op.op === "create_frame" ? op.html : op.scene;
      checkSize(source, `frame ${fid}`);
      s.putFrame({
        id: fid,
        page,
        name: op.name,
        kind,
        x: op.x,
        y: op.y,
        w: op.w,
        h: op.h,
        z,
        locked: false,
        source,
        rev: ctx.seq,
        revClient: ctx.client,
        updatedAt: ctx.now,
        updatedBy: ctx.account,
      });
      return { op: { ...op, id: fid, page, z }, id: fid };
    }
    case "set_html": {
      const f = needFrame(s, op.frame, "html");
      s.putFrame(setSource(f, op.html, ctx));
      return { op, id: f.id };
    }
    case "patch_html": {
      const f = needFrame(s, op.frame, "html");
      checkBase(f, ctx);
      s.putFrame(setSource(f, applyEdits(f.source, op.edits), ctx));
      return { op, id: f.id };
    }
    case "set_scene": {
      const f = needFrame(s, op.frame, "scene");
      s.putFrame(setSource(f, op.scene, ctx));
      return { op, id: f.id };
    }
    case "move": {
      const f = needFrame(s, op.frame);
      s.putFrame({ ...touch(f, ctx), x: op.x, y: op.y });
      return { op, id: f.id };
    }
    case "resize": {
      const f = needFrame(s, op.frame);
      s.putFrame({ ...touch(f, ctx), w: op.w, h: op.h });
      return { op, id: f.id };
    }
    case "set_page": {
      const f = needFrame(s, op.frame);
      needPage(s, op.page);
      s.putFrame({ ...touch(f, ctx), page: op.page });
      return { op, id: f.id };
    }
    case "set_z": {
      const f = needFrame(s, op.frame);
      s.putFrame({ ...touch(f, ctx), z: op.z });
      return { op, id: f.id };
    }
    case "set_name": {
      const f = needFrame(s, op.frame);
      s.putFrame({ ...touch(f, ctx), name: op.name });
      return { op, id: f.id };
    }
    case "lock": {
      const f = needFrame(s, op.frame);
      s.putFrame({ ...touch(f, ctx), locked: op.locked });
      return { op, id: f.id };
    }
    case "delete": {
      const f = needFrame(s, op.frame);
      const gone = new Map<string, number>();
      for (const i of s.deleteInstances({ frame: f.id }))
        gone.set(i.component, (gone.get(i.component) ?? 0) + 1);
      for (const [cid, n] of gone) {
        const c = s.component(cid);
        if (c) s.putComponent({ ...c, instances: Math.max(0, c.instances - n) });
      }
      s.deleteFrame(f.id);
      return { op, id: f.id };
    }

    case "create_page": {
      const pid = op.id ?? mint();
      const pages = s.pages();
      if (pages.some((p) => p.id === pid))
        throw new OpError("exists", `page ${pid} already exists`, { page: pid });
      const index = Math.min(op.index ?? pages.length, pages.length);
      const page = { id: pid, name: op.name, position: index };
      pages.splice(index, 0, page);
      s.putPage(page);
      reposition(pages, s);
      return { op: { ...op, id: pid, index }, id: pid };
    }
    case "rename_page": {
      const p = needPage(s, op.page);
      s.putPage({ ...p, name: op.name });
      return { op, id: p.id };
    }
    case "reorder_pages": {
      const pages = s.pages();
      const byId = new Map(pages.map((p) => [p.id, p]));
      const same =
        op.order.length === pages.length &&
        new Set(op.order).size === op.order.length &&
        op.order.every((id) => byId.has(id));
      if (!same) throw new OpError("invalid", "order must list every page exactly once");
      reposition(
        op.order.map((id) => byId.get(id) as Page),
        s,
      );
      return { op };
    }
    case "delete_page": {
      needPage(s, op.page);
      const pages = s.pages();
      if (pages.length === 1) throw new OpError("invalid", "a canvas keeps at least one page");
      const n = s.frameCount(op.page);
      if (n > 0)
        throw new OpError("invalid", `page ${op.page} still has ${n} frames; move or delete them`);
      s.deletePage(op.page);
      reposition(
        pages.filter((p) => p.id !== op.page),
        s,
      );
      return { op, id: op.page };
    }

    case "upsert_component": {
      const byName = s.component(op.name);
      const existing = op.id ? s.component(op.id) : byName;
      // A new id with a taken name would replace that component under its instances.
      if (byName && byName.id !== existing?.id)
        throw new OpError("exists", `another component is named ${op.name}`, {
          component: byName.id,
        });
      const cid = existing?.id ?? op.id ?? mint();
      const source = op.source ?? existing?.source ?? "";
      checkSize(source, `component ${op.name}`);
      s.putComponent({
        id: cid,
        name: op.name,
        source,
        signature: op.signature !== undefined ? op.signature : (existing?.signature ?? null),
        description:
          op.description !== undefined ? op.description : (existing?.description ?? null),
        usage: op.usage !== undefined ? op.usage : (existing?.usage ?? null),
        code: op.code !== undefined ? op.code : (existing?.code ?? null),
        frame: op.frame !== undefined ? op.frame : (existing?.frame ?? null),
        instances: existing?.instances ?? 0,
        updatedAt: ctx.now,
      });
      return { op: { ...op, id: cid }, id: cid };
    }
    case "delete_component": {
      const c = s.component(op.component);
      if (!c) throw new OpError("not_found", `component ${op.component} not found`);
      s.deleteInstances({ component: c.id });
      s.deleteComponent(c.id);
      return { op: { ...op, component: c.id }, id: c.id };
    }
    case "insert_instance": {
      const c = s.component(op.component);
      if (!c) throw new OpError("not_found", `component ${op.component} not found`);
      if (!c.source) throw new OpError("invalid", `component ${c.name} has no source to insert`);
      const f = needFrame(s, op.frame, "html");
      const iid = op.id ?? mint();
      if (s.instance(iid)) throw new OpError("exists", `instance ${iid} already exists`);
      const markup = renderInstance(c, iid, op.props);
      let html: string;
      if (op.before) {
        html = applyEdits(f.source, [{ find: op.before, replace: markup + op.before }]);
      } else {
        const end = f.source.lastIndexOf("</body>");
        html =
          end === -1 ? f.source + markup : f.source.slice(0, end) + markup + f.source.slice(end);
      }
      s.putFrame(setSource(f, html, ctx));
      s.putInstance({ id: iid, component: c.id, frame: f.id, props: op.props, createdAt: ctx.now });
      s.putComponent({ ...c, instances: c.instances + 1 });
      return { op: { ...op, id: iid, component: c.id }, id: iid };
    }

    case "set_tokens": {
      const current = s.tokens();
      const byName = new Map(current.map((t) => [t.name, t]));
      const listed = new Set(op.tokens.map((t) => t.name));
      const drop = new Set(op.remove ?? []);
      if (op.replace) for (const t of current) if (!listed.has(t.name)) drop.add(t.name);
      for (const name of drop) s.deleteToken(name);
      let next = current.filter((t) => !drop.has(t.name)).length;
      for (const t of op.tokens) {
        const old = byName.get(t.name);
        const keep = old && !drop.has(t.name);
        s.putToken({
          name: t.name,
          type: t.type,
          value: t.value,
          themes: t.themes ?? (keep ? old.themes : {}),
          description:
            t.description !== undefined ? (t.description ?? null) : (old?.description ?? null),
          position: keep ? old.position : next++,
        });
      }
      if (op.themes) s.setThemes(op.themes);
      return { op };
    }
    case "set_guideline": {
      if (op.delete) {
        s.deleteGuideline(op.name);
        return { op, id: op.name };
      }
      const old = s.guideline(op.name);
      s.putGuideline({
        name: op.name,
        title: op.title ?? old?.title ?? op.name,
        summary: op.summary !== undefined ? (op.summary ?? null) : (old?.summary ?? null),
        body: op.body !== undefined ? (op.body ?? null) : (old?.body ?? null),
        updatedAt: ctx.now,
      });
      return { op, id: op.name };
    }
    case "save_decision": {
      const did = op.id ?? mint();
      if (op.frame) needFrame(s, op.frame);
      s.putDecision({
        id: did,
        title: op.title,
        body: op.body,
        frame: op.frame ?? null,
        createdAt: ctx.now,
        createdBy: ctx.account,
      });
      return { op: { ...op, id: did }, id: did };
    }
  }
}

/** The whole canvas in memory: what a client keeps to replay broadcast ops (and tests use). */
export class MemoryStore implements Store {
  frames = new Map<string, Frame>();
  pageMap = new Map<string, Page>();
  components = new Map<string, Component>();
  instances = new Map<string, Instance>();
  tokenMap = new Map<string, Token>();
  themeList: string[] = [];
  guidelines = new Map<string, Guideline>();
  decisions = new Map<string, Decision>();

  frame(id: string) {
    return this.frames.get(id) ?? null;
  }
  putFrame(f: Frame) {
    this.frames.set(f.id, f);
  }
  deleteFrame(id: string) {
    this.frames.delete(id);
  }
  maxZ(page: string) {
    let z = -1;
    for (const f of this.frames.values()) if (f.page === page && f.z > z) z = f.z;
    return z;
  }
  frameCount(page: string) {
    let n = 0;
    for (const f of this.frames.values()) if (f.page === page) n++;
    return n;
  }
  pages() {
    return [...this.pageMap.values()].sort((a, b) => a.position - b.position);
  }
  putPage(p: Page) {
    this.pageMap.set(p.id, p);
  }
  deletePage(id: string) {
    this.pageMap.delete(id);
  }
  component(idOrName: string) {
    const c = this.components.get(idOrName);
    if (c) return c;
    for (const c of this.components.values()) if (c.name === idOrName) return c;
    return null;
  }
  putComponent(c: Component) {
    this.components.set(c.id, c);
  }
  deleteComponent(id: string) {
    this.components.delete(id);
  }
  instance(id: string) {
    return this.instances.get(id) ?? null;
  }
  putInstance(i: Instance) {
    this.instances.set(i.id, i);
  }
  deleteInstances(by: { component?: string; frame?: string }) {
    const gone: Instance[] = [];
    for (const [id, i] of this.instances)
      if (i.component === by.component || i.frame === by.frame) {
        this.instances.delete(id);
        gone.push(i);
      }
    return gone;
  }
  tokens() {
    return [...this.tokenMap.values()].sort((a, b) => a.position - b.position);
  }
  putToken(t: Token) {
    this.tokenMap.set(t.name, t);
  }
  deleteToken(name: string) {
    this.tokenMap.delete(name);
  }
  themes() {
    return [...this.themeList];
  }
  setThemes(names: string[]) {
    this.themeList = [...names];
  }
  guideline(name: string) {
    return this.guidelines.get(name) ?? null;
  }
  putGuideline(g: Guideline) {
    this.guidelines.set(g.name, g);
  }
  deleteGuideline(name: string) {
    this.guidelines.delete(name);
  }
  putDecision(d: Decision) {
    this.decisions.set(d.id, d);
  }
}
