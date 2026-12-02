#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Moves the hosted Workers (cloud, admin, artifacts, canvas) and their data from
// one Cloudflare account to another. The arakun.dev zone stays where it is: the
// new Workers run on workers.dev, idle, until a person moves the routes over.
// cloud/README.md, "Moving to another Cloudflare account", has the whole order
// and the steps only a person can do.
//
//   node scripts/migrate-account.mjs <command> [--dry-run] [--force] [--only <name>]
//
//   check      what each account has, and what is missing in the new one
//   provision  makes the D1 databases, KV namespace and R2 buckets in the new account
//   config     writes wrangler.migrate.toml for cloud/ and canvas/: the new IDs, no
//              routes, workers.dev on, no cron
//   copy-d1    exports each database from the old account and loads it into the new one
//   deploy     deploys the four Workers to the new account
//   secrets    sets the new Workers' secrets from --values <file.json>
//   open       sets TRANSFER_SECRET on the old and new cloud and canvas Workers
//   copy-kv    copies the CONFIG namespace, with metadata and expirations
//   copy-r2    copies both buckets through the Workers, with their metadata
//   copy-do    copies every Durable Object through the Workers
//   verify     compares row, key and object counts between the accounts
//   close      deletes TRANSFER_SECRET from all four Workers again
//
// --from-cloud-url and --from-canvas-url point at another old Worker than
// app.arakun.dev and canvas.arakun.dev; --to-cloud-url and --to-canvas-url at
// another new one than workers.dev (a `wrangler dev`, to try the script).
//
// Environment: FROM_ACCOUNT_ID and FROM_API_TOKEN for the old account,
// TO_ACCOUNT_ID and TO_API_TOKEN for the new one. Each token needs Workers
// Scripts, D1, Workers KV Storage and Workers R2 Storage edit on its account
// (read is enough for the old one, apart from the Workers secret `open` sets).
// What the commands learn (new IDs, the transfer secret) is kept in
// cloud/.migrate/, which git ignores; keep it until the move is done.
//
// Every command can run again: provision finds what it made, copy-kv and
// copy-r2 make the new side match (deleting what the old one no longer has)
// and copy-r2 skips objects already copied, copy-do refuses to write over an object with data
// unless --force, and copy-d1 only loads into an empty database.

import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const CLOUD = fileURLToPath(new URL("..", import.meta.url));
const STATE_DIR = join(CLOUD, ".migrate");
const STATE_FILE = join(STATE_DIR, "state.json");
const API = "https://api.cloudflare.com/client/v4";
const MIGRATE_CONFIG = "wrangler.migrate.toml";
/// Objects copied at once; each is a few requests in a row.
const PARALLEL = 4;

/// The hosted Workers, in deploy order: the others bind to arakun-cloud.
/// `transfer` is where the Worker serves /_transfer (src/transfer.ts).
const WORKERS = [
  { key: "cloud", dir: ".", name: "arakun-cloud", vite: false, transfer: "https://app.arakun.dev" },
  { key: "canvas", dir: "canvas", name: "arakun-canvas", vite: false, transfer: "https://canvas.arakun.dev" },
  { key: "admin", dir: "admin", name: "arakun-admin", vite: true },
  { key: "artifacts", dir: "artifacts", name: "arakun-artifacts", vite: true },
];

/// The buckets, each copied through the Worker that binds it.
const BUCKETS = [
  { name: "arakun-artifacts", worker: "cloud", binding: "ARTIFACTS" },
  { name: "arakun-canvas-assets", worker: "canvas", binding: "ASSETS" },
];

/// The Durable Object bindings to copy, by Worker.
const OBJECTS = { cloud: ["RELAY", "CHANNEL", "EVENTS", "CLOUD_MACHINE"], canvas: ["CANVAS"] };

// ---- arguments, accounts and state -----------------------------------------

const argv = process.argv.slice(2);
const command = argv[0];
const flag = (name) => argv.includes(name);
const option = (name) => {
  const i = argv.indexOf(name);
  return i >= 0 ? argv[i + 1] : undefined;
};
const dryRun = flag("--dry-run");
const force = flag("--force");
const only = option("--only");

function account(side) {
  const prefix = side === "from" ? "FROM" : "TO";
  const id = process.env[`${prefix}_ACCOUNT_ID`];
  const token = process.env[`${prefix}_API_TOKEN`];
  if (!id || !token) throw new Error(`set ${prefix}_ACCOUNT_ID and ${prefix}_API_TOKEN`);
  return { side, id, token };
}

async function loadState() {
  return existsSync(STATE_FILE) ? JSON.parse(await readFile(STATE_FILE, "utf8")) : {};
}

async function saveState(state) {
  await mkdir(STATE_DIR, { recursive: true });
  await writeFile(STATE_FILE, `${JSON.stringify(state, null, 2)}\n`, { mode: 0o600 });
}

/// Runs a change, or only says what it would be with --dry-run.
async function change(what, fn) {
  if (dryRun) {
    console.log(`  would ${what}`);
    return undefined;
  }
  console.log(`  ${what}`);
  return fn();
}

// ---- wrangler.toml ---------------------------------------------------------

/// The `key = "value"` pairs of every block under `header`, in order. Enough for
/// the IDs and names in our own files; not a TOML parser.
function blocks(text, header) {
  const out = [];
  let current = null;
  for (const line of text.split("\n")) {
    const h = /^\s*\[\[?([^\]]+)\]\]?\s*(#.*)?$/.exec(line);
    if (h) {
      current = h[1].trim() === header ? {} : null;
      if (current) out.push(current);
      continue;
    }
    const kv = current && /^\s*([A-Za-z_]+)\s*=\s*"([^"]*)"/.exec(line);
    if (kv) current[kv[1]] = kv[2];
  }
  return out;
}

async function toml(dir) {
  return readFile(join(CLOUD, dir, "wrangler.toml"), "utf8");
}

/// The production D1 databases and KV namespaces of every Worker, as the files say.
async function resources() {
  const d1 = [];
  const kv = [];
  for (const w of WORKERS) {
    const text = await toml(w.dir);
    for (const b of blocks(text, "env.production.d1_databases")) d1.push({ worker: w.key, dir: w.dir, binding: b.binding, name: b.database_name, id: b.database_id });
    for (const b of blocks(text, "env.production.kv_namespaces")) kv.push({ worker: w.key, binding: b.binding, id: b.id });
  }
  return { d1, kv };
}

// ---- the Cloudflare API ----------------------------------------------------

async function cf(acct, method, path, { body, query, raw } = {}) {
  const url = new URL(`${API}/accounts/${acct.id}${path}`);
  for (const [k, v] of Object.entries(query ?? {})) if (v !== undefined && v !== null) url.searchParams.set(k, String(v));
  const headers = { authorization: `Bearer ${acct.token}` };
  if (body !== undefined && !(body instanceof Uint8Array)) headers["content-type"] = "application/json";
  const res = await fetch(url, { method, headers, body: body === undefined ? undefined : body instanceof Uint8Array ? body : JSON.stringify(body) });
  if (raw) {
    if (!res.ok) throw new Error(`${method} ${path} in the ${acct.side} account: ${res.status} ${await res.text()}`);
    return res;
  }
  const data = await res.json().catch(() => ({ success: false, errors: [{ message: `${res.status}, not JSON` }] }));
  if (!data.success) {
    const err = new Error(`${method} ${path} in the ${acct.side} account: ${(data.errors ?? []).map((e) => `${e.code ?? ""} ${e.message}`).join("; ")}`);
    err.status = res.status;
    throw err;
  }
  return data;
}

async function listD1(acct) {
  const out = [];
  for (let page = 1; ; page++) {
    const r = await cf(acct, "GET", "/d1/database", { query: { page, per_page: 100 } });
    out.push(...r.result);
    if (r.result.length < 100) return out;
  }
}

async function listKv(acct) {
  const out = [];
  for (let page = 1; ; page++) {
    const r = await cf(acct, "GET", "/storage/kv/namespaces", { query: { page, per_page: 100 } });
    out.push(...r.result);
    if (r.result.length < 100) return out;
  }
}

async function listBuckets(acct) {
  const out = [];
  let cursor;
  do {
    const r = await cf(acct, "GET", "/r2/buckets", { query: { per_page: 1000, cursor } });
    out.push(...(r.result.buckets ?? []));
    cursor = r.result_info?.cursor;
  } while (cursor);
  return out;
}

async function scripts(acct) {
  return (await cf(acct, "GET", "/workers/scripts")).result.map((s) => s.id);
}

async function secretNames(acct, script) {
  try {
    return (await cf(acct, "GET", `/workers/scripts/${script}/secrets`)).result.map((s) => s.name);
  } catch (e) {
    if (e.status === 404) return null;
    throw e;
  }
}

async function putSecret(acct, script, name, text) {
  await cf(acct, "PUT", `/workers/scripts/${script}/secrets`, { body: { name, text, type: "secret_text" } });
}

async function d1Query(acct, id, sql) {
  return (await cf(acct, "POST", `/d1/database/${id}/query`, { body: { sql } })).result[0].results;
}

async function workersDev(acct) {
  return (await cf(acct, "GET", "/workers/subdomain")).result.subdomain;
}

// ---- the Workers' /_transfer routes ----------------------------------------

async function transferBase(state, side, worker) {
  const w = WORKERS.find((x) => x.key === worker);
  if (side === "from") return option(`--from-${worker}-url`) ?? w.transfer;
  const url = option(`--to-${worker}-url`);
  if (url) return url;
  state.subdomain ??= await workersDev(account("to"));
  return `https://${w.name}.${state.subdomain}.workers.dev`;
}

async function transfer(state, side, worker, method, path, { json, body, headers } = {}) {
  if (!state.transferSecret) throw new Error("no transfer secret yet: run `open` first");
  const base = await transferBase(state, side, worker);
  for (let attempt = 1; ; attempt++) {
    const res = await fetch(`${base}/_transfer${path}`, {
      method,
      headers: { authorization: `Bearer ${state.transferSecret}`, ...(json === undefined ? {} : { "content-type": "application/json" }), ...headers },
      body: json === undefined ? body : JSON.stringify(json),
    });
    // A Worker restarting under a new deploy or a secret change: try again.
    if ((res.status === 502 || res.status === 503 || res.status === 1101) && attempt < 4 && body === undefined) {
      await new Promise((r) => setTimeout(r, 1000 * attempt));
      continue;
    }
    if (!res.ok) {
      const text = await res.text();
      const hint = res.status === 404 && /not found/.test(text) ? " (is TRANSFER_SECRET set, and does that Worker run code with /_transfer?)" : "";
      throw new Error(`${method} ${base}/_transfer${path}: ${res.status} ${text}${hint}`);
    }
    return res;
  }
}

async function transferJson(state, side, worker, method, path, json) {
  return (await transfer(state, side, worker, method, path, { json })).json();
}

/// Runs fn over items, `PARALLEL` at a time, and collects the failures.
async function each(items, fn) {
  const failed = [];
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(PARALLEL, items.length) }, async () => {
      while (next < items.length) {
        const item = items[next++];
        try {
          await fn(item);
        } catch (e) {
          failed.push({ item, error: e.message });
        }
      }
    }),
  );
  return failed;
}

function report(failed, what) {
  for (const f of failed) console.error(`  failed ${what} ${JSON.stringify(f.item)}: ${f.error}`);
  if (failed.length) process.exitCode = 1;
}

// ---- commands --------------------------------------------------------------

async function check() {
  const from = account("from");
  const to = account("to");
  const { d1, kv } = await resources();
  console.log(`old account ${from.id}, new account ${to.id}`);

  const [fromScripts, toScripts] = await Promise.all([scripts(from), scripts(to)]);
  console.log("\nWorkers and their secrets:");
  for (const w of WORKERS) {
    const [a, b] = await Promise.all([secretNames(from, w.name), secretNames(to, w.name)]);
    const missing = (a ?? []).filter((n) => !(b ?? []).includes(n) && n !== "TRANSFER_SECRET");
    console.log(`  ${w.name}: old ${fromScripts.includes(w.name) ? "yes" : "NO"}, new ${toScripts.includes(w.name) ? "yes" : "no"}; secrets ${(a ?? []).join(", ") || "none"}${missing.length ? `; missing in the new one: ${missing.join(", ")}` : ""}`);
  }

  const [fromDbs, toDbs] = await Promise.all([listD1(from), listD1(to)]);
  console.log("\nD1 databases:");
  for (const db of d1) {
    const old = fromDbs.find((x) => x.uuid === db.id);
    const made = toDbs.find((x) => x.name === db.name);
    console.log(`  ${db.name}: old ${old ? `${old.uuid}, ${old.num_tables ?? "?"} tables, ${old.file_size ?? "?"} bytes` : "NOT FOUND"}; new ${made ? made.uuid : "not made"}`);
  }

  const [fromKv, toKv] = await Promise.all([listKv(from), listKv(to)]);
  console.log("\nKV namespaces:");
  for (const ns of kv) {
    const old = fromKv.find((x) => x.id === ns.id);
    const made = old && toKv.find((x) => x.title === old.title);
    console.log(`  ${ns.binding} (${ns.worker}): old ${old ? `"${old.title}"` : "NOT FOUND"}; new ${made ? made.id : "not made"}`);
  }

  const [fromBuckets, toBuckets] = await Promise.all([listBuckets(from), listBuckets(to)]);
  console.log("\nR2 buckets:");
  for (const b of BUCKETS) {
    const old = fromBuckets.find((x) => x.name === b.name);
    const made = toBuckets.find((x) => x.name === b.name);
    console.log(`  ${b.name}: old ${old ? `yes (${old.location ?? "?"})` : "NOT FOUND"}; new ${made ? "yes" : "not made"}`);
  }

  try {
    console.log(`\nworkers.dev in the new account: ${await workersDev(to)}.workers.dev`);
  } catch {
    console.log("\nThe new account has no workers.dev subdomain yet: open Workers & Pages in its dashboard once to make one.");
  }
}

async function provision() {
  const from = account("from");
  const to = account("to");
  const state = await loadState();
  const { d1, kv } = await resources();
  state.d1 ??= {};
  state.kv ??= {};

  const toDbs = await listD1(to);
  for (const db of d1) {
    const made = toDbs.find((x) => x.name === db.name);
    if (made) state.d1[db.name] = made.uuid;
    else {
      const r = await change(`make D1 database ${db.name}`, () => cf(to, "POST", "/d1/database", { body: { name: db.name } }));
      if (r) state.d1[db.name] = r.result.uuid;
    }
  }

  const [fromKv, toKv] = await Promise.all([listKv(from), listKv(to)]);
  for (const ns of kv) {
    const old = fromKv.find((x) => x.id === ns.id);
    if (!old) throw new Error(`the old account has no KV namespace ${ns.id} (${ns.binding})`);
    const made = toKv.find((x) => x.title === old.title);
    if (made) state.kv[ns.id] = made.id;
    else {
      const r = await change(`make KV namespace "${old.title}"`, () => cf(to, "POST", "/storage/kv/namespaces", { body: { title: old.title } }));
      if (r) state.kv[ns.id] = r.result.id;
    }
  }

  const [fromBuckets, toBuckets] = await Promise.all([listBuckets(from), listBuckets(to)]);
  for (const b of BUCKETS) {
    if (toBuckets.some((x) => x.name === b.name)) continue;
    const old = fromBuckets.find((x) => x.name === b.name);
    const hint = old?.location ? { locationHint: old.location.toLowerCase() } : {};
    await change(`make R2 bucket ${b.name}`, () => cf(to, "POST", "/r2/buckets", { body: { name: b.name, ...hint } }));
  }

  if (!dryRun) await saveState(state);
  console.log("done; run `config` next");
}

/// Removes `key = [ ... ]` from the lines of one table, brackets matched across lines.
function dropArray(lines, start, end, key) {
  for (let i = start; i < end; i++) {
    if (!new RegExp(`^\\s*${key}\\s*=\\s*\\[`).test(lines[i])) continue;
    let depth = 0;
    let j = i;
    for (; j < lines.length; j++) {
      for (const ch of lines[j].replace(/#.*$/, "")) depth += ch === "[" ? 1 : ch === "]" ? -1 : 0;
      if (depth === 0) break;
    }
    lines.splice(i, j - i + 1);
    return j - i + 1;
  }
  return 0;
}

/// wrangler.toml for the new account: its IDs, production without routes or
/// cron (the zone and the cron's work stay with the old Worker until the
/// switch), and workers.dev on so the script reaches it.
export function migrateToml(text, ids) {
  for (const [old, now] of Object.entries(ids)) text = text.replaceAll(old, now);
  const lines = text.split("\n");
  const tableAt = (name) => lines.findIndex((l) => new RegExp(`^\\s*\\[${name.replaceAll(".", "\\.")}\\]\\s*(#.*)?$`).test(l));
  const endOf = (start) => {
    const n = lines.slice(start + 1).findIndex((l) => /^\s*\[/.test(l));
    return n < 0 ? lines.length : start + 1 + n;
  };
  const prod = tableAt("env.production");
  if (prod < 0) throw new Error("no [env.production]");
  dropArray(lines, prod, endOf(prod), "routes");
  const end = endOf(prod);
  const dev = lines.slice(prod, end).findIndex((l) => /^\s*workers_dev\s*=/.test(l));
  if (dev >= 0) lines[prod + dev] = "workers_dev = true";
  else lines.splice(prod + 1, 0, "workers_dev = true");
  const triggers = tableAt("env.production.triggers");
  if (triggers >= 0) {
    dropArray(lines, triggers, endOf(triggers), "crons");
    lines.splice(triggers + 1, 0, "crons = []");
  }
  const header = "# Written by scripts/migrate-account.mjs for the new Cloudflare account; not committed.";
  return `${header}\n${lines.join("\n")}`;
}

async function config() {
  const state = await loadState();
  const { d1, kv } = await resources();
  for (const w of WORKERS.filter((x) => !x.vite)) {
    const ids = {};
    for (const db of d1.filter((x) => x.worker === w.key)) {
      if (!state.d1?.[db.name]) throw new Error(`no new ID for ${db.name}: run \`provision\` first`);
      ids[db.id] = state.d1[db.name];
    }
    for (const ns of kv.filter((x) => x.worker === w.key)) {
      if (!state.kv?.[ns.id]) throw new Error(`no new ID for KV ${ns.binding}: run \`provision\` first`);
      ids[ns.id] = state.kv[ns.id];
    }
    const out = migrateToml(await toml(w.dir), ids);
    for (const old of Object.keys(ids)) if (out.includes(old)) throw new Error(`${w.dir}/${MIGRATE_CONFIG} still has ${old}`);
    const file = join(CLOUD, w.dir, MIGRATE_CONFIG);
    await change(`write ${resolve(file)}`, () => writeFile(file, out));
  }
}

function wrangler(acct, dir, args, opts = {}) {
  const env = { ...process.env, CLOUDFLARE_ACCOUNT_ID: acct.id, CLOUDFLARE_API_TOKEN: acct.token, ...opts.env };
  console.log(`  $ (${dir}) npx wrangler ${args.join(" ")}`);
  if (dryRun) return "";
  return execFileSync("npx", ["wrangler", ...args], { cwd: join(CLOUD, dir), env, stdio: opts.capture ? ["ignore", "pipe", "inherit"] : "inherit", encoding: "utf8" });
}

/// A D1 export creates each table, in name order, right before its rows, and
/// wrangler loads it in batches that each check foreign keys. So a row whose
/// key names a table that comes later fails, with "no such table" or a failed
/// FOREIGN KEY constraint (canvases -> workspaces in arakun-canvas-db).
/// Reorders the export: every table first (SQLite accepts a key to a table
/// that doesn't exist yet), then the rows, a referenced table's before the
/// rows that point at it. The rest (indexes, sqlite_sequence) stays after.
export function loadOrder(sql) {
  // Whole statements: a quoted value may span lines and hold ";" or SQL words.
  const statements = [];
  let current = [];
  let quote = null;
  for (const line of sql.split("\n")) {
    current.push(line);
    let ended = false;
    for (const ch of line) {
      if (quote) {
        if (ch === quote) quote = null;
      } else if (ch === "'" || ch === '"') {
        quote = ch;
        ended = false;
      } else if (ch === ";") {
        ended = true;
      } else if (!/\s/.test(ch)) {
        ended = false;
      }
    }
    if (!quote && ended) {
      statements.push(current.join("\n"));
      current = [];
    }
  }
  if (current.length) statements.push(current.join("\n"));

  const name = (text) => text.replace(/^[`"[]|[`"\]]$/g, "");
  const creates = [];
  const refs = new Map();
  const rows = new Map();
  const rest = [];
  // Where the first table was: the tables and rows go back there, after the
  // opening PRAGMA lines and inside a transaction if the export has one.
  let at = -1;
  for (const st of statements) {
    const create = /^CREATE TABLE (?:IF NOT EXISTS )?([`"[]?[^`"\]\s(]+[`"\]]?)/.exec(st);
    if (create) {
      if (at < 0) at = rest.length;
      const table = name(create[1]);
      creates.push(st);
      refs.set(table, [...st.matchAll(/REFERENCES\s+([`"[]?[^`"\]\s(]+[`"\]]?)/gi)].map((m) => name(m[1])));
      continue;
    }
    const insert = /^INSERT INTO ([`"[]?[^`"\]\s(]+[`"\]]?)/.exec(st);
    const table = insert && name(insert[1]);
    if (table && refs.has(table)) {
      if (!rows.has(table)) rows.set(table, []);
      rows.get(table).push(st);
      continue;
    }
    rest.push(st);
  }
  if (at < 0) return sql;

  // Depth first over the references; a cycle keeps the export's order.
  const order = [];
  const seen = new Set();
  const visit = (table) => {
    if (seen.has(table) || !refs.has(table)) return;
    seen.add(table);
    for (const parent of refs.get(table)) visit(parent);
    order.push(table);
  };
  for (const table of refs.keys()) visit(table);
  const ordered = order.flatMap((t) => rows.get(t) ?? []);
  return [...rest.slice(0, at), ...creates, ...ordered, ...rest.slice(at)].join("\n");
}

async function copyD1() {
  const from = account("from");
  const to = account("to");
  const state = await loadState();
  const { d1 } = await resources();
  await mkdir(STATE_DIR, { recursive: true });
  for (const db of d1.filter((x) => !only || x.name === only)) {
    const target = state.d1?.[db.name];
    if (!target) throw new Error(`no new ID for ${db.name}: run \`provision\` first`);
    const tables = await d1Query(to, target, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'");
    // An export only loads into an empty database: its CREATE TABLEs fail otherwise.
    if (tables.length) throw new Error(`${db.name} in the new account already has ${tables.length} tables. To copy it again, delete it there (wrangler d1 delete ${db.name}, with TO_ account variables) and run provision, config, copy-d1 --only ${db.name} and deploy: the new database has a new ID.`);
    const file = join(STATE_DIR, `${db.name}.sql`);
    console.log(`${db.name}:`);
    wrangler(from, db.dir, ["d1", "export", db.name, "--remote", "--env", "production", "--output", file]);
    // A dry run exports nothing, so there is no file to reorder.
    if (!dryRun) await writeFile(file, loadOrder(await readFile(file, "utf8")));
    // wrangler.migrate.toml has the new database under the same name.
    wrangler(to, db.dir, ["d1", "execute", db.name, "--remote", "--env", "production", "--config", MIGRATE_CONFIG, "--file", file, "--yes"]);
  }
  console.log(`The exports stay in ${STATE_DIR}; they hold user data, so delete them when the move is done.`);
}

/// The admin and artifacts builds write their own wrangler.json; it gets the
/// same changes as migrateToml.
async function patchBuilt(dir) {
  const redirect = JSON.parse(await readFile(join(CLOUD, dir, ".wrangler/deploy/config.json"), "utf8"));
  const file = resolve(join(CLOUD, dir, ".wrangler/deploy"), redirect.configPath);
  const c = JSON.parse(await readFile(file, "utf8"));
  delete c.routes;
  delete c.route;
  c.workers_dev = true;
  await writeFile(file, JSON.stringify(c));
  return c.name;
}

async function deploy() {
  const to = account("to");
  for (const w of WORKERS.filter((x) => !only || x.key === only)) {
    console.log(`${w.name}:`);
    if (!w.vite) {
      if (!existsSync(join(CLOUD, w.dir, MIGRATE_CONFIG))) throw new Error(`no ${w.dir}/${MIGRATE_CONFIG}: run \`config\` first`);
      wrangler(to, w.dir, ["deploy", "--env", "production", "--config", MIGRATE_CONFIG, "--message", "move to this account"]);
      continue;
    }
    if (dryRun) {
      console.log(`  would build ${w.dir} with CLOUDFLARE_ENV=production and deploy it to workers.dev`);
      continue;
    }
    execFileSync("npm", ["run", "build"], { cwd: join(CLOUD, w.dir), env: { ...process.env, CLOUDFLARE_ENV: "production" }, stdio: "inherit" });
    const name = await patchBuilt(w.dir);
    if (name !== w.name) throw new Error(`the ${w.dir} build is for "${name}", not ${w.name}`);
    wrangler(to, w.dir, ["deploy", "--message", "move to this account"]);
  }
}

async function secrets() {
  const from = account("from");
  const to = account("to");
  const file = option("--values");
  const values = file ? JSON.parse(await readFile(file, "utf8")) : {};
  let missing = 0;
  for (const w of WORKERS) {
    const names = (await secretNames(from, w.name)) ?? [];
    const have = (await secretNames(to, w.name)) ?? [];
    for (const name of names.filter((n) => n !== "TRANSFER_SECRET")) {
      const value = values[w.name]?.[name];
      if (have.includes(name) && !(force && value !== undefined)) continue;
      if (value === undefined) {
        console.log(`  ${w.name}: ${name} is not in ${file ?? "--values"}`);
        missing++;
        continue;
      }
      await change(`set ${w.name} ${name}`, () => putSecret(to, w.name, name, value));
    }
  }
  if (missing) {
    console.log(`${missing} secrets still to set. Cloudflare never shows a secret's value: take each from where it was made (cloud/README.md lists them).`);
    process.exitCode = 1;
  }
}

async function open() {
  const from = account("from");
  const to = account("to");
  const state = await loadState();
  state.transferSecret ??= randomBytes(32).toString("base64url");
  if (!dryRun) await saveState(state);
  for (const w of WORKERS.filter((x) => x.transfer)) {
    for (const acct of [from, to]) await change(`set TRANSFER_SECRET on ${w.name} in the ${acct.side} account`, () => putSecret(acct, w.name, "TRANSFER_SECRET", state.transferSecret));
  }
  if (dryRun) return;
  for (const w of WORKERS.filter((x) => x.transfer)) {
    for (const side of ["from", "to"]) {
      const binding = OBJECTS[w.key][0];
      await transfer(state, side, w.key, "GET", `/do/${binding}`);
      console.log(`  ${w.name} answers /_transfer in the ${side === "from" ? "old" : "new"} account`);
    }
  }
}

async function close() {
  const from = account("from");
  const to = account("to");
  for (const w of WORKERS.filter((x) => x.transfer)) {
    for (const acct of [from, to]) {
      await change(`delete TRANSFER_SECRET from ${w.name} in the ${acct.side} account`, async () => {
        try {
          await cf(acct, "DELETE", `/workers/scripts/${w.name}/secrets/TRANSFER_SECRET`);
        } catch (e) {
          if (e.status !== 404) throw e;
        }
      });
    }
  }
}

async function kvKeys(acct, ns) {
  const out = [];
  let cursor;
  do {
    const r = await cf(acct, "GET", `/storage/kv/namespaces/${ns}/keys`, { query: { limit: 1000, cursor } });
    out.push(...r.result);
    cursor = r.result_info?.cursor || undefined;
  } while (cursor);
  return out;
}

async function copyKv() {
  const from = account("from");
  const to = account("to");
  const state = await loadState();
  const { kv } = await resources();
  for (const ns of kv) {
    const target = state.kv?.[ns.id];
    if (!target) throw new Error(`no new ID for KV ${ns.binding}: run \`provision\` first`);
    const keys = await kvKeys(from, ns.id);
    console.log(`${ns.binding}: ${keys.length} keys`);
    for (let i = 0; i < keys.length; i += 100) {
      const batch = [];
      for (const k of keys.slice(i, i + 100)) {
        const res = await cf(from, "GET", `/storage/kv/namespaces/${ns.id}/values/${encodeURIComponent(k.name)}`, { raw: true });
        const value = Buffer.from(await res.arrayBuffer()).toString("base64");
        batch.push({ key: k.name, value, base64: true, ...(k.metadata !== undefined ? { metadata: k.metadata } : {}), ...(k.expiration ? { expiration: k.expiration } : {}) });
      }
      await change(`write keys ${i + 1} to ${i + batch.length}`, () => cf(to, "PUT", `/storage/kv/namespaces/${target}/bulk`, { body: batch }));
    }
    // Keys deleted from the old namespace since an earlier run, such as a
    // lifted `disabled` switch, go from the new one too.
    const names = new Set(keys.map((k) => k.name));
    const gone = (await kvKeys(to, target)).map((k) => k.name).filter((n) => !names.has(n));
    for (let i = 0; i < gone.length; i += 1000) {
      const batch = gone.slice(i, i + 1000);
      await change(`delete ${batch.length} keys gone from the old namespace`, () => cf(to, "POST", `/storage/kv/namespaces/${target}/bulk/delete`, { body: batch }));
    }
  }
}

async function listObjects(state, side, b) {
  const out = [];
  let cursor = null;
  do {
    const r = await transferJson(state, side, b.worker, "GET", `/r2/${b.binding}${cursor ? `?cursor=${encodeURIComponent(cursor)}` : ""}`);
    out.push(...r.objects);
    cursor = r.cursor;
  } while (cursor);
  return out;
}

async function copyR2() {
  const state = await loadState();
  for (const b of BUCKETS.filter((x) => !only || x.name === only)) {
    const [old, now] = await Promise.all([listObjects(state, "from", b), listObjects(state, "to", b)]);
    const have = new Map(now.map((o) => [o.key, o]));
    // Same key, size and etag (the MD5 of a whole upload): already copied.
    const todo = old.filter((o) => {
      const h = have.get(o.key);
      return force || !h || h.size !== o.size || h.etag !== o.etag;
    });
    // Gone from the old bucket since an earlier run, such as a share an
    // operator removed: the new bucket must not keep serving it.
    const keys = new Set(old.map((o) => o.key));
    const gone = now.filter((o) => !keys.has(o.key));
    const bytes = todo.reduce((n, o) => n + o.size, 0);
    console.log(`${b.name}: ${old.length} objects, ${todo.length} to copy (${bytes} bytes), ${gone.length} to delete`);
    if (dryRun) continue;
    report(await each(gone, (o) => transfer(state, "to", b.worker, "DELETE", `/r2/${b.binding}/object?key=${encodeURIComponent(o.key)}`)), `delete in ${b.name}`);
    let done = 0;
    const failed = await each(todo, async (o) => {
      const got = await transfer(state, "from", b.worker, "GET", `/r2/${b.binding}/object?key=${encodeURIComponent(o.key)}`);
      const meta = got.headers.get("x-transfer-meta");
      const body = new Uint8Array(await got.arrayBuffer());
      await transfer(state, "to", b.worker, "PUT", `/r2/${b.binding}/object?key=${encodeURIComponent(o.key)}`, { body, headers: { "x-transfer-meta": meta, "content-length": String(body.byteLength) } });
      if (++done % 100 === 0) console.log(`  ${done} of ${todo.length}`);
    });
    report(failed, `object in ${b.name}`);
  }
}

function sameCounts(a, b) {
  return JSON.stringify([a.tables, a.sequence, a.kv, a.alarm]) === JSON.stringify([b.tables, b.sequence, b.kv, b.alarm]);
}

/// Copies one object: its tables page by page, its keys, then its counters
/// and alarm. Answers what the new object holds, to compare with the old.
async function copyObject(state, worker, binding, name) {
  const path = `/do/${binding}/${encodeURIComponent(name)}`;
  const from = (op) => transferJson(state, "from", worker, "POST", path, op);
  const to = (op) => transferJson(state, "to", worker, "POST", path, op);
  const m = await from({ op: "manifest" });
  if (m.kv === 0 && m.alarm === null && m.tables.every((t) => t.rows === 0)) return "empty";
  // Copied by an earlier run, and nothing changed since: the counts match.
  if (!force && sameCounts(m, await to({ op: "manifest" }))) return "same";
  if (dryRun) return "copy";
  await to({ op: "begin", manifest: m, force });
  for (const t of m.tables) {
    for (let offset = 0; offset !== null; ) {
      const page = await from({ op: "rows", table: t.name, offset });
      if (page.rows.length) await to({ op: "put_rows", table: t.name, columns: page.columns, rows: page.rows });
      offset = page.next;
    }
  }
  for (let after; after !== null; ) {
    const page = await from({ op: "kv", after });
    if (page.entries.length) await to({ op: "put_kv", entries: page.entries });
    after = page.next;
  }
  const got = await to({ op: "finish", manifest: m });
  if (!sameCounts(m, got)) throw new Error(`the copy differs: old ${JSON.stringify(m.tables)} kv ${m.kv}, new ${JSON.stringify(got.tables)} kv ${got.kv}`);
  return "copied";
}

async function copyDo() {
  const state = await loadState();
  for (const [worker, bindings] of Object.entries(OBJECTS)) {
    for (const binding of bindings.filter((b) => !only || b === only)) {
      const { names } = await transferJson(state, "from", worker, "GET", `/do/${binding}`);
      const counts = { empty: 0, copied: 0, copy: 0, same: 0 };
      console.log(`${binding}: ${names.length} objects`);
      const failed = await each(names, async (name) => {
        counts[await copyObject(state, worker, binding, name)]++;
        const n = counts.empty + counts.copied + counts.copy + counts.same;
        if (n % 100 === 0) console.log(`  ${n} of ${names.length}`);
      });
      console.log(`  ${dryRun ? `${counts.copy} to copy` : `${counts.copied} copied`}, ${counts.same} copied before, ${counts.empty} empty`);
      report(failed, `${binding} object`);
    }
  }
}

async function verify() {
  const from = account("from");
  const to = account("to");
  const state = await loadState();
  const { d1, kv } = await resources();
  const line = (what, a, b) => {
    console.log(`  ${a === b ? "same" : "DIFFERENT"}  ${what}: old ${a}, new ${b}`);
    if (a !== b) process.exitCode = 1;
  };
  for (const db of d1) {
    console.log(`${db.name}:`);
    const tables = (await d1Query(from, db.id, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name")).map((r) => r.name);
    // One row, a column per table: D1 refuses a UNION ALL of more than a few
    // SELECTs ("too many terms in compound SELECT").
    const quote = (t) => `"${t.replaceAll('"', '""')}"`;
    const sql = `SELECT ${tables.map((t) => `(SELECT COUNT(*) FROM ${quote(t)}) AS ${quote(t)}`).join(", ")}`;
    const [[a], b] = await Promise.all([d1Query(from, db.id, sql), d1Query(to, state.d1[db.name], sql).catch((e) => e)]);
    if (b instanceof Error) {
      console.log(`  DIFFERENT  ${b.message}`);
      process.exitCode = 1;
      continue;
    }
    for (const t of tables) line(t, a[t], b[0][t]);
  }
  for (const ns of kv) {
    console.log(`KV ${ns.binding}:`);
    line("keys", (await kvKeys(from, ns.id)).length, (await kvKeys(to, state.kv[ns.id])).length);
  }
  for (const b of BUCKETS) {
    console.log(`${b.name}:`);
    const [old, now] = await Promise.all([listObjects(state, "from", b), listObjects(state, "to", b)]);
    line("objects", old.length, now.length);
    line("bytes", old.reduce((n, o) => n + o.size, 0), now.reduce((n, o) => n + o.size, 0));
  }
  console.log("Durable Objects: copy-do compared every object as it copied it.");
}

const COMMANDS = { check, provision, config, "copy-d1": copyD1, deploy, secrets, open, "copy-kv": copyKv, "copy-r2": copyR2, "copy-do": copyDo, verify, close };

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const run = COMMANDS[command];
  if (!run) {
    console.error(`usage: node scripts/migrate-account.mjs <${Object.keys(COMMANDS).join("|")}> [--dry-run] [--force] [--only <name>]`);
    process.exit(2);
  }
  run().catch((e) => {
    console.error(e.message);
    process.exit(1);
  });
}
