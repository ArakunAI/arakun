// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
/**
 * One Durable Object per canvas (`CANVAS.getByName(canvasId)`): the canvas's live state.
 *
 * - Source of truth for the canvas's contents: frames with their HTML or scene source,
 *   pages, components, tokens, guidelines and decisions, in this DO's SQLite.
 * - Edits arrive as operations (ops.ts), over HTTP (submit) or the WebSocket. Each batch is
 *   applied in one transaction, all or nothing, and every op in it gets the next seq.
 * - Every applied batch goes to every connected socket in seq order. Sockets use the
 *   hibernation API: the DO can sleep with clients connected, and what it knows about each
 *   socket (account, cursor) is the socket's attachment.
 * - D1 holds an index of all this (no HTML). Writes mark rows dirty and an alarm copies them
 *   to D1 a moment later (flush.ts), so a burst of edits costs one batch.
 *
 * Only the Worker reaches this DO, after it has checked the caller's session and role
 * (index.ts); the account and role come in as arguments or, for sockets, as headers.
 */
import { DurableObject } from "cloudflare:workers";
import { retryingEnv } from "../../src/d1_retry";
import { guardClass, report } from "../../src/telemetry";
import { type TransferOp, transferOp } from "../../src/transfer";
import type { Bundle, BundleFrame, ImportCounts } from "./bundle";
import { flushToD1 } from "./flush";
import type { History } from "./history";
import { applyOp, checkSize, type Frame, newId } from "./model";
import { type Op, OpError, parseOp } from "./ops";
import {
  type NumberedOp,
  type OpFailure,
  type Peer,
  peerView,
  type SubmitResult,
} from "./protocol";
import { DO_SCHEMA, rowToComponent, rowToFrame, rowToToken, SqlStore } from "./sql-store";

/** Wait this long after an edit before writing the index to D1, so a burst is one batch. */
const FLUSH_DELAY_MS = 1_000;
/** Ops kept for clients that reconnect; one that missed more refetches the canvas. */
const OP_LOG_KEEP = 1_000;

export interface SubmitInput {
  client?: string | null;
  base?: number;
  ops: unknown[];
  account: string;
}

export interface Snapshot {
  id: string;
  seq: number;
  key: string;
  bytes: number;
}

export class CanvasDO extends DurableObject<Env> {
  private store: SqlStore;
  /**
   * Set from a delete's snapshot until the wipe: writes are refused meanwhile, so none lands
   * after the snapshot only to be wiped. In memory, because a delete is one request.
   */
  private deleting = false;
  /** Flushes run one at a time, so an older one never writes D1 after a newer one. */
  private flushing: Promise<unknown> = Promise.resolve();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, retryingEnv(env));
    this.store = new SqlStore(ctx.storage.sql);
    ctx.blockConcurrencyWhile(async () => {
      ctx.storage.sql.exec(DO_SCHEMA);
    });
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  // ── meta ────────────────────────────────────────────────────────────────

  private meta(key: string): string | null {
    const r = this.ctx.storage.sql.exec("SELECT value FROM meta WHERE key = ?", key).toArray()[0];
    return r ? String(r.value) : null;
  }
  private setMeta(key: string, value: string | number) {
    this.ctx.storage.sql.exec(
      "INSERT OR REPLACE INTO meta (key, value) VALUES (?, ?)",
      key,
      String(value),
    );
  }
  private seq(): number {
    return Number(this.meta("seq") ?? 0);
  }
  private canvasId(): string {
    return this.meta("id") ?? this.ctx.id.name ?? "";
  }
  /**
   * Which life of this canvas id the state belongs to. A deleted canvas's snapshots stay in R2
   * and its id can be taken again; a snapshot from another generation is not this canvas's
   * past. A canvas from before generations gets one the first time it is asked.
   */
  private generation(): string {
    let g = this.meta("generation");
    if (!g) {
      g = newId();
      this.setMeta("generation", g);
    }
    return g;
  }

  private async scheduleFlush() {
    if ((await this.ctx.storage.getAlarm()) === null)
      await this.ctx.storage.setAlarm(Date.now() + FLUSH_DELAY_MS);
  }

  /** Creates the canvas's state the first time; later calls only report it. */
  async init(p: { id: string; name: string; owner: string }) {
    if (!this.meta("id")) {
      this.deleting = false;
      this.ctx.storage.transactionSync(() => {
        this.setMeta("id", p.id);
        this.setMeta("name", p.name);
        this.setMeta("owner", p.owner);
        this.setMeta("seq", 0);
        this.setMeta("generation", newId());
        this.store.mark = 0;
        const first = newId();
        this.setMeta("first_page", first);
        this.store.putPage({ id: first, name: "Page 1", position: 0 });
      });
      await this.flush();
    }
    return this.state();
  }

  // ── reads ───────────────────────────────────────────────────────────────

  /** Everything but the sources: what a client loads first, then follows over the socket. */
  async state() {
    const sql = this.ctx.storage.sql;
    return {
      id: this.canvasId(),
      name: this.meta("name") ?? "",
      seq: this.seq(),
      webFonts: JSON.parse(this.meta("web_fonts") ?? "[]") as string[],
      pages: this.store.pages().map(({ id, name }) => ({ id, name })),
      frames: sql
        .exec(
          "SELECT id, page, name, kind, x, y, w, h, z, locked, bytes, rev, updated_at FROM frames ORDER BY page, z",
        )
        .toArray()
        .map((r) => ({
          id: String(r.id),
          page: String(r.page),
          name: String(r.name),
          kind: String(r.kind),
          x: Number(r.x),
          y: Number(r.y),
          w: Number(r.w),
          h: Number(r.h),
          z: Number(r.z),
          locked: Number(r.locked) === 1,
          bytes: Number(r.bytes),
          rev: Number(r.rev),
          updatedAt: Number(r.updated_at),
        })),
      components: sql
        .exec(
          "SELECT id, name, signature, frame, instances, LENGTH(CAST(source AS BLOB)) AS bytes FROM components ORDER BY name",
        )
        .toArray()
        .map((r) => ({
          id: String(r.id),
          name: String(r.name),
          signature: r.signature === null ? null : String(r.signature),
          frame: r.frame === null ? null : String(r.frame),
          instances: Number(r.instances),
          bytes: Number(r.bytes),
        })),
      tokens: this.store.tokens().map(({ position: _, ...t }) => t),
      themes: this.store.themes(),
      guidelines: sql
        .exec(
          "SELECT name, title, summary, LENGTH(CAST(body AS BLOB)) AS bytes FROM guidelines ORDER BY name",
        )
        .toArray()
        .map((r) => ({
          name: String(r.name),
          title: String(r.title),
          summary: r.summary === null ? null : String(r.summary),
          bytes: r.bytes === null ? null : Number(r.bytes),
        })),
      decisions: sql
        .exec("SELECT id, title, frame, created_at FROM decisions ORDER BY created_at")
        .toArray()
        .map((r) => ({
          id: String(r.id),
          title: String(r.title),
          frame: r.frame === null ? null : String(r.frame),
          createdAt: Number(r.created_at),
        })),
    };
  }

  async frame(id: string): Promise<Frame | null> {
    return this.store.frame(id);
  }

  /** Several frames' sources in one call, so a client loading a canvas lazily needs no N+1. */
  async frameSources(ids: string[]) {
    const out: { id: string; kind: string; rev: number; source: string }[] = [];
    for (const id of ids) {
      const f = this.store.frame(id);
      if (f) out.push({ id: f.id, kind: f.kind, rev: f.rev, source: f.source });
    }
    return out;
  }

  async component(idOrName: string) {
    return this.store.component(idOrName);
  }

  /** How many places in this canvas mention `text` (an asset's hash): sources, tokens, fonts. */
  async references(text: string): Promise<number> {
    if (!this.meta("id")) return 0;
    const sql = this.ctx.storage.sql;
    const count = (q: string) => Number(sql.exec(q, text).one().n);
    return (
      count("SELECT COUNT(*) AS n FROM frames WHERE INSTR(source, ?) > 0") +
      count("SELECT COUNT(*) AS n FROM components WHERE INSTR(source, ?) > 0") +
      count("SELECT COUNT(*) AS n FROM tokens WHERE INSTR(value || themes, ?) > 0") +
      count("SELECT COUNT(*) AS n FROM meta WHERE key = 'web_fonts' AND INSTR(value, ?) > 0")
    );
  }

  /**
   * Writes the whole canvas, gzipped, to R2 under versions/. With `freeze`, writes are refused
   * from here until destroy() (or thaw()), so the snapshot a delete keeps is its last state.
   * Null while a delete is under way: its snapshot is the last one.
   */
  async snapshot(opts: { freeze?: boolean } = {}): Promise<Snapshot | null> {
    if (this.deleting) return null;
    if (opts.freeze) this.deleting = true;
    try {
      const state = this.exported();
      const gz = await new Response(
        new Blob([state.json]).stream().pipeThrough(new CompressionStream("gzip")),
      ).arrayBuffer();
      const id = newId();
      const key = `versions/${this.canvasId()}/${state.seq}-${id}.json.gz`;
      await this.env.ASSETS.put(key, gz, {
        httpMetadata: { contentType: "application/json", contentEncoding: "gzip" },
      });
      return { id, seq: state.seq, key, bytes: gz.byteLength };
    } catch (e) {
      if (opts.freeze) this.deleting = false;
      throw e;
    }
  }

  /** Takes writes again after a delete that failed between its snapshot and the wipe. */
  async thaw() {
    this.deleting = false;
  }

  /**
   * Deletes everything this canvas holds: sockets are told and closed, the pending flush is
   * dropped (so nothing writes the index back) and the storage is wiped. The Worker keeps a
   * snapshot first (snapshot({freeze: true})) and removes the D1 rows after. Writes stay
   * refused until the canvas is made again.
   */
  async destroy() {
    this.deleting = true;
    for (const ws of this.ctx.getWebSockets()) {
      try {
        ws.send(JSON.stringify({ t: "deleted" }));
        ws.close(4404, "canvas deleted");
      } catch {
        // Already gone.
      }
    }
    await this.ctx.storage.deleteAlarm();
    await this.ctx.storage.deleteAll();
    // This instance may live on: keep its (now empty) tables, so a read answers nothing
    // instead of failing and a canvas made again under this id starts clean.
    this.ctx.storage.sql.exec(DO_SCHEMA);
  }

  async guideline(name: string) {
    return this.store.guideline(name);
  }

  /** The guidelines and decisions with their text, which the snapshot leaves out. */
  async brief() {
    return { guidelines: this.store.guidelines(), decisions: this.store.decisions() };
  }

  /** The ops after `since`, or `reset` when they are no longer all here. */
  async since(since: number): Promise<{ seq: number; reset: boolean; ops: NumberedOp[] }> {
    const seq = this.seq();
    if (!this.keptSince(since, seq)) return { seq, reset: true, ops: [] };
    return { seq, reset: false, ops: this.opsBetween(since, seq) };
  }

  /**
   * Whether the log still holds every op after `since` up to `until`. An import (reset_seq)
   * empties it, so it cuts only a range that crosses it.
   */
  private keptSince(since: number, until: number): boolean {
    const resetAt = Number(this.meta("reset_seq") ?? 0);
    if (since < resetAt && until >= resetAt) return false;
    const oldest = this.ctx.storage.sql.exec("SELECT MIN(seq) AS s FROM ops").one().s;
    const firstKept = oldest === null ? this.seq() + 1 : Number(oldest);
    return !(since < until && since + 1 < firstKept);
  }

  private opsBetween(since: number, until: number): NumberedOp[] {
    return this.ctx.storage.sql
      .exec(
        "SELECT seq, at, client, account, op FROM ops WHERE seq > ? AND seq <= ? ORDER BY seq",
        since,
        until,
      )
      .toArray()
      .map((r) => ({
        seq: Number(r.seq),
        at: Number(r.at),
        client: r.client === null ? null : String(r.client),
        account: r.account === null ? null : String(r.account),
        op: JSON.parse(String(r.op)) as Op,
      }));
  }

  /**
   * What the Worker needs to rebuild the canvas at seq `at` from a version at seq `from` (0: the
   * empty canvas): the ops in between, whether all of them are still kept, and this canvas's
   * generation. The replay runs in the Worker, so a long one does not hold up this object.
   * At the current seq it answers the frame itself.
   */
  async history(from: number, at: number, frame: string): Promise<History> {
    const seq = this.seq();
    const generation = this.generation();
    if (at >= seq) return { seq, generation, kept: true, ops: [], now: this.store.frame(frame) };
    if (!this.keptSince(from, at)) return { seq, generation, kept: false, ops: [] };
    return {
      seq,
      generation,
      kept: true,
      ops: this.opsBetween(from, at),
      ...(from === 0 ? { firstPage: this.firstPage() } : {}),
    };
  }

  /**
   * The page POST /canvases made without an op. Canvases from before it was kept in meta find
   * it in the log (which reaches seq 1 when this is asked): the one page no create_page made
   * that an op names or the canvas still has.
   */
  private firstPage(): string | null {
    const known = this.meta("first_page");
    if (known) return known;
    const made = new Set<string>();
    const named = new Set(this.store.pages().map((p) => p.id));
    const rows = this.ctx.storage.sql
      .exec(
        `SELECT json_extract(op, '$.op') AS kind, json_extract(op, '$.id') AS id,
          json_extract(op, '$.page') AS page, json_extract(op, '$.order') AS ord FROM ops`,
      )
      .toArray();
    for (const r of rows) {
      if (r.kind === "create_page" && r.id !== null) made.add(String(r.id));
      if (typeof r.page === "string") named.add(r.page);
      if (typeof r.ord === "string") for (const p of JSON.parse(r.ord) as string[]) named.add(p);
    }
    const first = [...named].filter((p) => !made.has(p));
    if (first.length !== 1) return null;
    this.setMeta("first_page", first[0] as string);
    return first[0] as string;
  }

  // ── writes ──────────────────────────────────────────────────────────────

  /** Applies a batch of ops atomically, numbers them and broadcasts them. */
  async submit(input: SubmitInput): Promise<SubmitResult> {
    const result = this.apply(input);
    if (result.ok) await this.scheduleFlush();
    return result;
  }

  private apply(input: SubmitInput): SubmitResult {
    if (this.deleting)
      return { ok: false, error: { code: "gone", message: "the canvas is being deleted" } };
    const client = input.client ?? null;
    let parsed: Op[];
    try {
      parsed = input.ops.map((raw, index) => {
        try {
          return parseOp(raw);
        } catch (e) {
          if (e instanceof OpError) e.data.index = index;
          throw e;
        }
      });
    } catch (e) {
      return { ok: false, error: failure(e) };
    }

    const start = this.seq();
    const now = Date.now();
    const numbered: NumberedOp[] = [];
    const results: { seq: number; id?: string }[] = [];
    try {
      this.ctx.storage.transactionSync(() => {
        parsed.forEach((op, index) => {
          const seq = start + index + 1;
          this.store.mark = seq;
          try {
            const applied = applyOp(this.store, op, {
              seq,
              client,
              account: input.account,
              now,
              batch: start + 1,
              ...(input.base !== undefined ? { base: input.base } : {}),
            });
            numbered.push({ seq, at: now, client, account: input.account, op: applied.op });
            results.push(applied.id ? { seq, id: applied.id } : { seq });
          } catch (e) {
            if (e instanceof OpError) e.data.index = index;
            throw e;
          }
        });
        const sql = this.ctx.storage.sql;
        for (const n of numbered)
          sql.exec(
            "INSERT INTO ops (seq, client, account, at, op) VALUES (?, ?, ?, ?, ?)",
            n.seq,
            client,
            input.account,
            n.at,
            JSON.stringify(n.op),
          );
        const seq = start + numbered.length;
        // Past here the Worker can rebuild a seq only from a version taken after it. Automatic
        // versions, once there is a rule for how often, belong before this trim: a snapshot
        // and its D1 row (index.ts recordVersion) whenever the oldest kept op passes the
        // latest version.
        sql.exec("DELETE FROM ops WHERE seq <= ?", seq - OP_LOG_KEEP);
        this.setMeta("seq", seq);
      });
    } catch (e) {
      return { ok: false, error: failure(e) };
    }

    this.broadcast({ t: "ops", ops: numbered });
    return { ok: true, seq: start + numbered.length, results };
  }

  /**
   * Loads a bundle (bundle.ts). `replace` wipes the canvas first and loads everything in the
   * bundle; `append` adds its frames to what is there. Either way the seq moves on and
   * connected clients are told to refetch.
   */
  async importBundle(
    bundle: Partial<Bundle> & { frames: BundleFrame[] },
    mode: "replace" | "append",
    owner: string,
  ): Promise<ImportCounts | { error: string }> {
    try {
      this.load(bundle, mode, owner);
    } catch (e) {
      if (e instanceof OpError) return { error: e.message };
      throw e;
    }
    await this.flush();
    return this.counts();
  }

  private load(
    bundle: Partial<Bundle> & { frames: BundleFrame[] },
    mode: "replace" | "append",
    owner: string,
  ) {
    const sql = this.ctx.storage.sql;
    // A canvas made again under a deleted one's id takes writes again.
    if (mode === "replace" && !this.meta("id")) this.deleting = false;
    if (this.deleting) throw new OpError("gone", "the canvas is being deleted");
    const now = Date.now();
    const id = this.canvasId();
    const seq = this.seq() + 1;
    this.ctx.storage.transactionSync(() => {
      this.store.mark = seq;
      if (mode === "replace") {
        // Every row there now is marked, so the flush deletes from the D1 index the ones the
        // bundle does not bring back. A bundle that fails rolls this back with the rest, and
        // the index stays as it was.
        for (const [kind, table, key] of [
          ["page", "pages", "id"],
          ["frame", "frames", "id"],
          ["component", "components", "id"],
          ["instance", "instances", "id"],
          ["token", "tokens", "name"],
          ["guideline", "guidelines", "name"],
          ["decision", "decisions", "id"],
        ] as const)
          sql.exec(
            `INSERT INTO dirty (kind, id, mark) SELECT ?, ${key}, ? FROM ${table} WHERE true
             ON CONFLICT (kind, id) DO UPDATE SET mark = excluded.mark`,
            kind,
            seq,
          );
        for (const t of [
          "pages",
          "frames",
          "components",
          "instances",
          "tokens",
          "themes",
          "guidelines",
          "decisions",
          "ops",
        ])
          sql.exec(`DELETE FROM ${t}`);
        this.setMeta("id", id);
        this.setMeta("owner", owner);
        this.setMeta("name", bundle.name ?? id);
        this.setMeta("source", bundle.source ?? "");
        this.setMeta("web_fonts", JSON.stringify(bundle.webFonts ?? []));
        this.setMeta("info", JSON.stringify(bundle.info ?? {}));
        const pages = bundle.pages?.length ? bundle.pages : [{ id: newId(), name: "Page 1" }];
        pages.forEach((p, position) => {
          this.store.putPage({ id: p.id, name: p.name, position });
        });
        for (const c of bundle.components ?? []) {
          checkSize(c.source, `component ${c.name}`);
          this.store.putComponent({
            id: c.id ?? newId(),
            name: c.name,
            source: c.source,
            signature: c.signature ?? null,
            description: c.description ?? null,
            usage: c.usage ?? null,
            code: c.code ?? null,
            frame: c.frame ?? null,
            instances: c.instances,
            updatedAt: now,
          });
        }
        (bundle.tokens ?? []).forEach((t, position) => {
          this.store.putToken({
            name: t.name,
            type: t.type,
            value: t.value,
            themes: t.themes,
            description: t.description ?? null,
            position,
          });
        });
        this.store.setThemes(bundle.themes ?? []);
        for (const g of bundle.guidelines ?? [])
          this.store.putGuideline({
            name: g.name,
            title: g.title || g.name,
            summary: g.summary ?? null,
            body: g.body ?? null,
            updatedAt: now,
          });
        for (const d of bundle.decisions ?? [])
          this.store.putDecision({
            id: d.id ?? newId(),
            title: d.title,
            body: d.body,
            frame: d.frame ?? null,
            createdAt: now,
            createdBy: owner,
          });
      }
      const pageIds = new Set(this.store.pages().map((p) => p.id));
      const nextZ = new Map<string, number>();
      for (const f of bundle.frames) {
        if (!pageIds.has(f.page))
          throw new OpError("invalid", `frame ${f.id}: page ${f.page} not found`);
        checkSize(f.source, `frame ${f.id}`);
        let z = f.z;
        if (z === undefined) {
          z = nextZ.get(f.page) ?? this.store.maxZ(f.page) + 1;
          nextZ.set(f.page, z + 1);
        }
        this.store.putFrame({
          id: f.id,
          page: f.page,
          name: f.name,
          kind: f.kind,
          x: f.x,
          y: f.y,
          w: f.w,
          h: f.h,
          z,
          locked: false,
          source: f.source,
          rev: seq,
          revClient: null,
          updatedAt: f.updatedAt ?? now,
          updatedBy: f.updatedBy ?? null,
        });
      }
      for (const i of bundle.instances ?? []) {
        if (!this.store.component(i.component))
          throw new OpError("invalid", `instance ${i.id}: component ${i.component} not found`);
        if (!this.store.frame(i.frame))
          throw new OpError("invalid", `instance ${i.id}: frame ${i.frame} not found`);
        this.store.putInstance({
          id: i.id,
          component: i.component,
          frame: i.frame,
          props: i.props,
          createdAt: now,
        });
      }
      this.setMeta("seq", seq);
      this.setMeta("reset_seq", seq);
    });
    this.broadcast({ t: "reset", seq });
  }

  counts(): ImportCounts {
    const r = this.ctx.storage.sql
      .exec(
        `SELECT (SELECT COUNT(*) FROM pages) AS pages, (SELECT COUNT(*) FROM frames) AS frames,
          (SELECT COUNT(*) FROM components) AS components, (SELECT COUNT(*) FROM tokens) AS tokens,
          (SELECT COUNT(*) FROM themes) AS themes, (SELECT COUNT(*) FROM guidelines) AS guidelines,
          (SELECT COUNT(*) FROM decisions) AS decisions, (SELECT COUNT(*) FROM instances) AS instances,
          (SELECT COALESCE(SUM(bytes), 0) FROM frames) AS bytes`,
      )
      .one();
    return {
      canvas: this.canvasId(),
      pages: Number(r.pages),
      frames: Number(r.frames),
      components: Number(r.components),
      tokens: Number(r.tokens),
      themes: Number(r.themes),
      guidelines: Number(r.guidelines),
      decisions: Number(r.decisions),
      instances: Number(r.instances),
      bytes: Number(r.bytes),
    };
  }

  /** The whole canvas with sources as JSON, for a snapshot in R2. */
  private exported(): { seq: number; json: string } {
    const sql = this.ctx.storage.sql;
    const all = (t: string) => sql.exec(`SELECT * FROM ${t}`).toArray();
    const state = {
      format: "lienzo-canvas/1",
      id: this.canvasId(),
      name: this.meta("name") ?? "",
      seq: this.seq(),
      generation: this.generation(),
      source: this.meta("source"),
      webFonts: JSON.parse(this.meta("web_fonts") ?? "[]") as string[],
      info: JSON.parse(this.meta("info") ?? "{}") as Record<string, unknown>,
      pages: this.store.pages(),
      frames: all("frames").map(rowToFrame),
      components: all("components").map(rowToComponent),
      instances: all("instances"),
      tokens: all("tokens").map(rowToToken),
      themes: this.store.themes(),
      guidelines: all("guidelines"),
      decisions: all("decisions"),
    };
    return { seq: state.seq, json: JSON.stringify(state) };
  }

  /** Writes what changed to the D1 index now. The alarm calls it; tests and import do too. */
  async flush(): Promise<number> {
    const run = this.flushing.then(() => {
      const id = this.canvasId();
      return id ? flushToD1(this.ctx.storage.sql, this.env.DB, id) : 0;
    });
    this.flushing = run.catch(() => undefined);
    return run;
  }

  override async alarm() {
    await this.flush();
    const left = this.ctx.storage.sql.exec("SELECT COUNT(*) AS n FROM dirty").one().n;
    if (Number(left) > 0) await this.ctx.storage.setAlarm(Date.now() + FLUSH_DELAY_MS);
  }

  /// Copies this object to another Cloudflare account (transfer.ts).
  transfer(op: TransferOp): Promise<unknown> {
    return transferOp(this.ctx.storage, op);
  }

  // ── sockets ─────────────────────────────────────────────────────────────

  override async fetch(request: Request): Promise<Response> {
    if (request.headers.get("Upgrade") !== "websocket")
      return new Response("expected a WebSocket", { status: 426 });
    const url = new URL(request.url);
    const role = request.headers.get("x-canvas-role") as Peer["role"] | null;
    const account = request.headers.get("x-canvas-account");
    if (!role || !account) return new Response("forbidden", { status: 403 });

    const { 0: client, 1: server } = new WebSocketPair();
    const peer: Peer = {
      peer: newId(),
      account,
      role,
      client: url.searchParams.get("client")?.slice(0, 64) || null,
      cursor: null,
      page: null,
      selection: [],
    };
    this.ctx.acceptWebSocket(server);
    server.serializeAttachment(peer);

    const others = this.peers().filter((p) => p.peer !== peer.peer);
    server.send(
      JSON.stringify({ t: "hello", peer: peer.peer, seq: this.seq(), peers: others.map(peerView) }),
    );
    const since = url.searchParams.get("since");
    if (since !== null && /^\d+$/.test(since)) this.sendSince(server, Number(since));
    this.broadcast({ t: "presence", ...peerView(peer) }, server);
    return new Response(null, { status: 101, webSocket: client });
  }

  private peers(): Peer[] {
    return this.ctx.getWebSockets().map((ws) => ws.deserializeAttachment() as Peer);
  }

  private async sendSince(ws: WebSocket, since: number) {
    const s = await this.since(since);
    if (s.reset) ws.send(JSON.stringify({ t: "reset", seq: s.seq }));
    else if (s.ops.length)
      ws.send(JSON.stringify({ t: "ops", client: null, account: null, ops: s.ops }));
  }

  private broadcast(msg: unknown, except?: WebSocket) {
    const data = JSON.stringify(msg);
    for (const ws of this.ctx.getWebSockets()) {
      if (ws === except) continue;
      try {
        ws.send(data);
      } catch {
        // A dead socket; its close event cleans it up.
      }
    }
  }

  override async webSocketMessage(ws: WebSocket, message: string | ArrayBuffer) {
    const peer = ws.deserializeAttachment() as Peer;
    let msg: Record<string, unknown>;
    try {
      const parsed: unknown = JSON.parse(
        typeof message === "string" ? message : new TextDecoder().decode(message),
      );
      if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
        ws.send(JSON.stringify({ t: "error", message: "a message is a JSON object" }));
        return;
      }
      msg = parsed as Record<string, unknown>;
    } catch {
      ws.send(JSON.stringify({ t: "error", message: "not JSON" }));
      return;
    }
    switch (msg.t) {
      case "ops": {
        const req = msg.req ?? null;
        if (peer.role === "viewer") {
          ws.send(
            JSON.stringify({
              t: "reject",
              req,
              error: { code: "forbidden", message: "read-only" },
            }),
          );
          return;
        }
        if (!Array.isArray(msg.ops) || msg.ops.length === 0 || msg.ops.length > 1_000) {
          ws.send(
            JSON.stringify({
              t: "reject",
              req,
              error: { code: "invalid", message: "ops must be a list of 1 to 1000" },
            }),
          );
          return;
        }
        const client = typeof msg.client === "string" ? msg.client.slice(0, 64) : peer.client;
        const base =
          typeof msg.base === "number" && Number.isInteger(msg.base) ? msg.base : undefined;
        // The ack goes out after the broadcast, so the sender sees its ops numbered first.
        const r = await this.submit({
          client,
          ...(base !== undefined ? { base } : {}),
          ops: msg.ops,
          account: peer.account,
        });
        ws.send(
          JSON.stringify(
            r.ok
              ? { t: "ack", req, seq: r.seq, results: r.results }
              : { t: "reject", req, error: r.error },
          ),
        );
        return;
      }
      case "presence": {
        const cursor = msg.cursor as { x?: unknown; y?: unknown } | null | undefined;
        const next: Peer = {
          ...peer,
          cursor:
            cursor && typeof cursor.x === "number" && typeof cursor.y === "number"
              ? { x: cursor.x, y: cursor.y }
              : cursor === null
                ? null
                : peer.cursor,
          page:
            typeof msg.page === "string"
              ? msg.page.slice(0, 64)
              : msg.page === null
                ? null
                : peer.page,
          selection: Array.isArray(msg.selection)
            ? msg.selection
                .filter((s): s is string => typeof s === "string")
                .slice(0, 50)
                .map((s) => s.slice(0, 64))
            : peer.selection,
        };
        ws.serializeAttachment(next);
        this.broadcast({ t: "presence", ...peerView(next) }, ws);
        return;
      }
      case "sync": {
        if (typeof msg.since === "number") await this.sendSince(ws, msg.since);
        return;
      }
      default:
        ws.send(JSON.stringify({ t: "error", message: "unknown message" }));
    }
  }

  override async webSocketClose(ws: WebSocket, code: number) {
    const peer = ws.deserializeAttachment() as Peer | null;
    if (peer) this.broadcast({ t: "leave", peer: peer.peer }, ws);
    // 1005, 1006 and 1015 arrive when a client leaves without a handshake but cannot be sent.
    const sendable = code === 1000 || (code >= 3000 && code <= 4999);
    try {
      ws.close(sendable ? code : 1000, "bye");
    } catch {
      // Already closed.
    }
  }

  override async webSocketError(ws: WebSocket) {
    const peer = ws.deserializeAttachment() as Peer | null;
    if (peer) this.broadcast({ t: "leave", peer: peer.peer }, ws);
  }
}

function failure(e: unknown): OpFailure {
  if (e instanceof OpError) return { code: e.code, message: e.message, ...e.data };
  report("op failed", e);
  return { code: "invalid", message: e instanceof Error ? e.message : String(e) };
}

guardClass(CanvasDO, "canvas");
