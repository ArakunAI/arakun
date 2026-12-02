// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Copies a Worker's Durable Objects and R2 buckets to the same Worker in
// another Cloudflare account. Neither can be read across accounts, so each
// Worker serves its own data under /_transfer, and scripts/migrate-account.mjs
// reads it from the old Worker and writes it into the new one.
//
// The routes exist only while the TRANSFER_SECRET secret is set, and answer 404
// otherwise; the script sets it on both Workers for the move and deletes it
// after. Every route takes `Authorization: Bearer <TRANSFER_SECRET>`.
//
//   GET  /_transfer/do/<binding>                → { names } of every object to copy
//   POST /_transfer/do/<binding>/<name>         → one step on one object, { op, ... } (TransferOp)
//   GET  /_transfer/r2/<binding>?cursor=        → { objects, cursor } with their metadata
//   GET  /_transfer/r2/<binding>/object?key=    → the body; X-Transfer-Meta holds the metadata
//   PUT  /_transfer/r2/<binding>/object?key=    → writes it, with X-Transfer-Meta
//   DELETE /_transfer/r2/<binding>/object?key=  → removes it: gone from the old bucket since the last copy
//
// This file imports nothing, so cloud/canvas uses it too.

/// What a Worker lets the routes reach: its Durable Object namespaces with a
/// way to name every object, and its buckets.
export interface TransferConfig {
  secret: string | undefined;
  objects: Record<string, { ns: DurableObjectNamespace; names: () => Promise<string[]> }>;
  buckets: Record<string, R2Bucket>;
}

/// A Durable Object class that can be copied: its `transfer` method calls
/// transferOp with its storage.
export interface Transferable {
  transfer(op: TransferOp): Promise<unknown>;
}

export type TransferOp =
  | { op: "manifest" }
  | { op: "rows"; table: string; offset: number; limit?: number }
  | { op: "kv"; after?: string; limit?: number }
  | { op: "begin"; manifest: Manifest; force?: boolean }
  | { op: "put_rows"; table: string; columns: string[]; rows: Cell[][] }
  | { op: "put_kv"; entries: [string, Tagged][] }
  | { op: "finish"; manifest: Manifest };

/// A SQL value as JSON: a blob is `{ b64 }`.
export type Cell = null | number | string | { b64: string };
/// A structured-clone value as JSON: every object is a `{ $: kind, v }` tag.
export type Tagged = null | boolean | number | string | Tagged[] | { $: string; v?: unknown; t?: string };

export interface Manifest {
  /// sqlite_master in creation order: tables, indexes, triggers and views.
  schema: { type: string; name: string; sql: string }[];
  tables: { name: string; rows: number }[];
  /// AUTOINCREMENT counters, which can be past the largest key still stored.
  sequence: { name: string; seq: number }[];
  kv: number;
  alarm: number | null;
}

/// One page of rows or keys is about this many bytes of JSON at most, well
/// under the 32 MiB an RPC result and a Worker's memory allow.
const PAGE_BYTES = 4 * 1024 * 1024;
const MAX_ROWS = 1000;
const KV_PAGE = 128;
/// Tables the runtime, SQLite or a local `wrangler dev` keeps; they are not
/// ours to copy.
const INTERNAL = /^(_cf_|sqlite_|__miniflare_)/i;

function quote(name: string): string {
  return `"${name.replaceAll('"', '""')}"`;
}

// ---- inside the Durable Object ---------------------------------------------

export async function transferOp(storage: DurableObjectStorage, op: TransferOp): Promise<unknown> {
  switch (op.op) {
    case "manifest":
      return manifest(storage);
    case "rows":
      return rows(storage.sql, op.table, op.offset, op.limit ?? MAX_ROWS);
    case "kv":
      return kvPage(storage, op.after, op.limit ?? KV_PAGE);
    case "begin":
      return begin(storage, op.manifest, op.force ?? false);
    case "put_rows":
      return putRows(storage, op.table, op.columns, op.rows);
    case "put_kv":
      await storage.put(Object.fromEntries(op.entries.map(([k, v]) => [k, untag(v)])));
      return { written: op.entries.length };
    case "finish":
      return finish(storage, op.manifest);
  }
}

async function manifest(storage: DurableObjectStorage): Promise<Manifest> {
  const sql = storage.sql;
  const schema = sql
    .exec<{ type: string; name: string; sql: string | null }>("SELECT type, name, sql FROM sqlite_master ORDER BY rowid")
    .toArray()
    .filter((r): r is { type: string; name: string; sql: string } => r.sql !== null && !INTERNAL.test(r.name));
  const tables = schema
    .filter((r) => r.type === "table")
    .map((r) => ({ name: r.name, rows: Number(sql.exec<{ n: number }>(`SELECT COUNT(*) AS n FROM ${quote(r.name)}`).one().n) }));
  const hasSequence = sql.exec("SELECT 1 FROM sqlite_master WHERE name = 'sqlite_sequence'").toArray().length > 0;
  const sequence = hasSequence ? sql.exec<{ name: string; seq: number }>("SELECT name, seq FROM sqlite_sequence").toArray() : [];
  let kv = 0;
  let after: string | undefined;
  for (;;) {
    const page = await storage.list({ startAfter: after, limit: 1000 });
    kv += page.size;
    if (page.size < 1000) break;
    after = [...page.keys()].at(-1);
  }
  return { schema, tables, sequence: sequence.map((s) => ({ name: s.name, seq: Number(s.seq) })), kv, alarm: await storage.getAlarm() };
}

/// Whether there is nothing to copy: no row, no key and no alarm.
export function isEmpty(m: Manifest): boolean {
  return m.kv === 0 && m.alarm === null && m.tables.every((t) => t.rows === 0);
}

function rows(sql: SqlStorage, table: string, offset: number, limit: number): { columns: string[]; rows: Cell[][]; next: number | null } {
  const def = sql.exec<{ sql: string }>("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?", table).toArray()[0];
  if (!def || INTERNAL.test(table)) throw new Error(`no table ${table}`);
  // Pages stay in one order between calls: rowid, or the key of a table without one.
  const order = /WITHOUT\s+ROWID/i.test(def.sql) ? "" : " ORDER BY rowid";
  const cursor = sql.exec(`SELECT * FROM ${quote(table)}${order} LIMIT ? OFFSET ?`, Math.min(limit, MAX_ROWS) + 1, offset);
  const columns = cursor.columnNames;
  const out: Cell[][] = [];
  let bytes = 0;
  let more = false;
  for (const raw of cursor.raw()) {
    if (out.length >= Math.min(limit, MAX_ROWS) || (out.length > 0 && bytes >= PAGE_BYTES)) {
      more = true;
      break;
    }
    const row = raw.map(cell);
    bytes += JSON.stringify(row).length;
    out.push(row);
  }
  return { columns, rows: out, next: more ? offset + out.length : null };
}

function cell(v: SqlStorageValue): Cell {
  if (v instanceof ArrayBuffer) return { b64: toB64(new Uint8Array(v)) };
  return v;
}

function uncell(v: Cell): SqlStorageValue {
  if (v !== null && typeof v === "object") return fromB64(v.b64).buffer as ArrayBuffer;
  return v;
}

async function kvPage(storage: DurableObjectStorage, after: string | undefined, limit: number): Promise<{ entries: [string, Tagged][]; next: string | null }> {
  const page = await storage.list({ startAfter: after, limit: limit + 1 });
  const entries: [string, Tagged][] = [];
  let bytes = 0;
  for (const [k, v] of page) {
    if (entries.length >= limit || (entries.length > 0 && bytes >= PAGE_BYTES)) break;
    const t = tag(v);
    bytes += k.length + JSON.stringify(t).length;
    entries.push([k, t]);
  }
  const more = entries.length < page.size;
  return { entries, next: more ? entries.at(-1)![0] : null };
}

/// Empties this object and makes the old one's tables. An object that already
/// holds data is refused unless `force`: a second run must not mix two copies.
async function begin(storage: DurableObjectStorage, m: Manifest, force: boolean): Promise<{ replaced: boolean }> {
  const here = await manifest(storage);
  const replaced = !isEmpty(here);
  if (replaced && !force) throw new Error("this object already holds data; copy again with force to replace it");
  // The constructor made its tables already; the old object's schema replaces
  // them, so a table it altered comes over as it is there.
  await storage.deleteAlarm();
  await storage.deleteAll();
  for (const s of storage.sql.exec<{ type: string; name: string }>("SELECT type, name FROM sqlite_master ORDER BY rowid DESC").toArray()) {
    if (INTERNAL.test(s.name) || (s.type !== "table" && s.type !== "view")) continue;
    storage.sql.exec(`DROP ${s.type === "view" ? "VIEW" : "TABLE"} IF EXISTS ${quote(s.name)}`);
  }
  for (const s of m.schema) storage.sql.exec(s.sql);
  return { replaced };
}

function putRows(storage: DurableObjectStorage, table: string, columns: string[], data: Cell[][]): { written: number } {
  if (INTERNAL.test(table)) throw new Error(`no table ${table}`);
  const cols = columns.map(quote).join(", ");
  const marks = columns.map(() => "?").join(", ");
  const statement = `INSERT INTO ${quote(table)} (${cols}) VALUES (${marks})`;
  storage.transactionSync(() => {
    for (const row of data) storage.sql.exec(statement, ...row.map(uncell));
  });
  return { written: data.length };
}

/// The counters and the alarm, last, then a count of what arrived, which the
/// script compares with the old object's.
async function finish(storage: DurableObjectStorage, m: Manifest): Promise<Manifest> {
  for (const s of m.sequence) {
    storage.sql.exec("DELETE FROM sqlite_sequence WHERE name = ?", s.name);
    storage.sql.exec("INSERT INTO sqlite_sequence (name, seq) VALUES (?, ?)", s.name, s.seq);
  }
  if (m.alarm !== null) await storage.setAlarm(m.alarm);
  return manifest(storage);
}

// ---- structured-clone values as JSON ----------------------------------------

/// Every object becomes a tag, so a stored object with a `$` key comes back as it was.
export function tag(v: unknown): Tagged {
  if (v === null || typeof v === "boolean" || typeof v === "string") return v;
  if (typeof v === "number") return Number.isFinite(v) && !Object.is(v, -0) ? v : { $: "num", v: Object.is(v, -0) ? "-0" : String(v) };
  if (v === undefined) return { $: "undef" };
  if (typeof v === "bigint") return { $: "big", v: v.toString() };
  if (Array.isArray(v)) return v.map(tag);
  if (v instanceof Date) return { $: "date", v: v.getTime() };
  if (v instanceof ArrayBuffer) return { $: "ab", v: toB64(new Uint8Array(v)) };
  if (ArrayBuffer.isView(v)) return { $: "view", t: v.constructor.name, v: toB64(new Uint8Array(v.buffer, v.byteOffset, v.byteLength)) };
  if (v instanceof Map) return { $: "map", v: [...v].map(([k, x]) => [tag(k), tag(x)]) };
  if (v instanceof Set) return { $: "set", v: [...v].map(tag) };
  if (typeof v === "object" && Object.getPrototypeOf(v) === Object.prototype) {
    return { $: "obj", v: Object.fromEntries(Object.entries(v).map(([k, x]) => [k, tag(x)])) };
  }
  throw new Error(`cannot copy a stored ${Object.prototype.toString.call(v)}`);
}

const VIEWS: Record<string, new (b: ArrayBuffer) => ArrayBufferView> = {
  Uint8Array,
  Int8Array,
  Uint8ClampedArray,
  Uint16Array,
  Int16Array,
  Uint32Array,
  Int32Array,
  Float32Array,
  Float64Array,
  BigInt64Array,
  BigUint64Array,
  DataView,
};

export function untag(t: Tagged): unknown {
  if (t === null || typeof t !== "object") return t;
  if (Array.isArray(t)) return t.map(untag);
  switch (t.$) {
    case "num":
      return Number(t.v);
    case "undef":
      return undefined;
    case "big":
      return BigInt(t.v as string);
    case "date":
      return new Date(t.v as number);
    case "ab":
      return fromB64(t.v as string).buffer;
    case "view": {
      const View = VIEWS[t.t ?? ""];
      if (!View) throw new Error(`unknown view ${t.t}`);
      return new View(fromB64(t.v as string).buffer as ArrayBuffer);
    }
    case "map":
      return new Map((t.v as [Tagged, Tagged][]).map(([k, x]) => [untag(k), untag(x)]));
    case "set":
      return new Set((t.v as Tagged[]).map(untag));
    case "obj":
      return Object.fromEntries(Object.entries(t.v as Record<string, Tagged>).map(([k, x]) => [k, untag(x)]));
    default:
      throw new Error(`unknown tag ${t.$}`);
  }
}

function toB64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

function fromB64(text: string): Uint8Array {
  const s = atob(text);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

// ---- the Worker's routes ----------------------------------------------------

/// The answer to a /_transfer request, or null for any other path.
export async function transferFetch(request: Request, url: URL, config: TransferConfig): Promise<Response | null> {
  if (url.pathname !== "/_transfer" && !url.pathname.startsWith("/_transfer/")) return null;
  if (!config.secret) return jsonError(404, "not found");
  if (!(await authorized(request, config.secret))) return jsonError(401, "unauthorized");
  const parts = url.pathname.split("/").slice(2).map(decodeURIComponent);
  try {
    if (parts[0] === "do" && parts.length === 2 && request.method === "GET") {
      const o = config.objects[parts[1]!];
      if (!o) return jsonError(404, "no such binding");
      return Response.json({ names: await o.names() });
    }
    if (parts[0] === "do" && parts.length === 3 && request.method === "POST") {
      const o = config.objects[parts[1]!];
      if (!o) return jsonError(404, "no such binding");
      const stub = o.ns.get(o.ns.idFromName(parts[2]!)) as unknown as Transferable;
      return Response.json(await stub.transfer((await request.json()) as TransferOp));
    }
    if (parts[0] === "r2" && parts[1]) {
      const bucket = config.buckets[parts[1]];
      if (!bucket) return jsonError(404, "no such bucket");
      if (parts.length === 2 && request.method === "GET") return listObjects(bucket, url);
      if (parts.length === 3 && parts[2] === "object") return object(request, bucket, url);
    }
    return jsonError(404, "not found");
  } catch (e) {
    return jsonError(500, e instanceof Error ? e.message : String(e));
  }
}

interface ObjectMeta {
  key: string;
  size: number;
  etag: string;
  httpMetadata: R2HTTPMetadata;
  customMetadata: Record<string, string>;
}

function metaOf(o: R2Object): ObjectMeta {
  const http = { ...o.httpMetadata };
  // A Date does not survive JSON; it goes as text and comes back below.
  const expiry = http.cacheExpiry ? { cacheExpiry: http.cacheExpiry.toISOString() } : {};
  return { key: o.key, size: o.size, etag: o.etag, httpMetadata: { ...http, ...expiry } as R2HTTPMetadata, customMetadata: o.customMetadata ?? {} };
}

async function listObjects(bucket: R2Bucket, url: URL): Promise<Response> {
  const page = await bucket.list({ cursor: url.searchParams.get("cursor") ?? undefined, limit: 500, include: ["httpMetadata", "customMetadata"] });
  return Response.json({ objects: page.objects.map(metaOf), cursor: page.truncated ? page.cursor : null });
}

async function object(request: Request, bucket: R2Bucket, url: URL): Promise<Response> {
  const key = url.searchParams.get("key");
  if (!key) return jsonError(400, "key is missing");
  if (request.method === "GET") {
    const o = await bucket.get(key);
    if (!o) return jsonError(404, "no such object");
    return new Response(o.body, { headers: { "content-type": "application/octet-stream", "x-transfer-meta": JSON.stringify(metaOf(o)) } });
  }
  if (request.method === "DELETE") {
    await bucket.delete(key);
    return new Response(null, { status: 204 });
  }
  if (request.method === "PUT") {
    const meta = JSON.parse(request.headers.get("x-transfer-meta") ?? "{}") as Partial<ObjectMeta>;
    const http = { ...meta.httpMetadata } as R2HTTPMetadata & { cacheExpiry?: Date | string };
    if (typeof http.cacheExpiry === "string") http.cacheExpiry = new Date(http.cacheExpiry);
    const length = Number(request.headers.get("content-length"));
    // R2 wants to know a stream's length; a body without one is read whole.
    const body = request.body && Number.isFinite(length) && length > 0 ? request.body.pipeThrough(new FixedLengthStream(length)) : await request.arrayBuffer();
    const put = await bucket.put(key, body, { httpMetadata: http, customMetadata: meta.customMetadata ?? {} });
    return Response.json(metaOf(put!));
  }
  return jsonError(405, "method not allowed");
}

/// Both sides are hashed first, so the compare is over equal lengths.
async function authorized(request: Request, secret: string): Promise<boolean> {
  const m = /^Bearer\s+(\S+)$/i.exec(request.headers.get("authorization") ?? "");
  if (!m) return false;
  const enc = new TextEncoder();
  const [a, b] = await Promise.all([crypto.subtle.digest("SHA-256", enc.encode(secret)), crypto.subtle.digest("SHA-256", enc.encode(m[1]!))]);
  return crypto.subtle.timingSafeEqual(a, b);
}

function jsonError(status: number, message: string): Response {
  return Response.json({ error: message }, { status });
}
