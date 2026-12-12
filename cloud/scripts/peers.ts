#!/usr/bin/env node
// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// A fake computer and two fake devices against a running Worker, to see the
// relay work end to end before Arakun itself speaks the protocol.
//
//   node scripts/peers.ts --base <url> --session-pc <token> --session-phone <token>
//   node scripts/peers.ts --base http://127.0.0.1:8787 --local
//
// Both sessions belong to one account: sign in twice (the app's Account
// panel, or POST /auth/github) and pass the two session tokens. `--local`
// skips GitHub for a `cf dev` Worker: it writes a test account and two
// sessions straight into the local D1. The computer's key lives in
// .peers-key.json next to package.json; its label is derived from it.
// Node 24 or newer: the script imports the Worker's own .ts helpers.

import { execFileSync } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { CONTROL, DATA, HELLO, type PcFrame, type PhoneFrame, b64url, concat, parsePcFrame, parsePhoneFrame, pcControl, pcFrame, phoneFrame, sha256, utf8 } from "../src/relay/frames.ts";
import { hex, labelOf } from "../src/relay/label.ts";

const CLOUD_DIR = join(import.meta.dirname, "..");
const KEY_FILE = join(CLOUD_DIR, ".peers-key.json");
const TIMEOUT_MS = 8000;
/// The account `--local` makes; far from any real GitHub ID.
const LOCAL_ACCOUNT = 9_000_000_001;

// ---- the dance -------------------------------------------------------------

async function main() {
  const args = new Map<string, string>();
  for (let i = 2; i < process.argv.length; i++) {
    const name = process.argv[i]!;
    if (name === "--local") args.set(name, "1");
    else args.set(name, process.argv[++i] ?? "");
  }

  const me = await identity();
  console.log(`computer label: ${me.label}`);

  const base = (args.get("--base") ?? "").replace(/\/$/, "");
  const local = args.has("--local");
  const pcArg = args.get("--session-pc");
  const phoneArg = args.get("--session-phone");
  if (!base || (!local && (!pcArg || !phoneArg))) {
    console.log("");
    console.log("Run it with the Worker's URL and two sessions of one account:");
    console.log("  node scripts/peers.ts --base https://<host> --session-pc <token> --session-phone <token>");
    console.log("Or against `npx cf dev`, with sessions made in the local D1:");
    console.log("  node scripts/peers.ts --base http://127.0.0.1:8787 --local");
    return;
  }
  const [pcSession, phoneSession] = local ? await localSessions() : [pcArg ?? "", phoneArg ?? ""];

  const wsBase = base.replace(/^http/, "ws");
  const bearer = (token: string) => ({ headers: { Authorization: `Bearer ${token}` } });
  let steps = 0;
  // An assertion, so a step's checks narrow the values the next steps use.
  const step: (name: string, ok: boolean, detail?: string) => asserts ok = (name, ok, detail = "") => {
    steps++;
    console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? `  (${detail})` : ""}`);
    if (!ok) throw new Error(name);
  };

  try {
    const config = await fetch(`${base}/auth/config`);
    step("the Worker answers /auth/config", config.ok, String(config.status));

    // The computer claims its label with the account's session.
    const pc = await Peer.open(`${wsBase}/machines/${me.label}/pc?name=peers&kind=app`, parsePcFrame, bearer(pcSession));
    const challenge = await pc.control("challenge");
    const nonce = fromB64url(String(challenge.nonce));
    const sig = await sign(me.key, concat(utf8("arakun-relay-claim-v1\0"), nonce, utf8(me.label)));
    pc.send(pcControl({ type: "claim", pub: me.pubB64, sig: b64url(sig) }));
    const claimed = await pc.control();
    step("computer claims", claimed.type === "claimed", JSON.stringify(claimed));

    // The account's list has it, online, with its key.
    const list = await (await fetch(`${base}/machines`, bearer(phoneSession))).json();
    const listed = Array.isArray(list) ? (list as Record<string, unknown>[]).find((m) => m.label === me.label) : undefined;
    step("the account lists the machine online", listed?.online === true && listed.pub === me.pubB64, JSON.stringify(listed ?? list));

    // Two pages of a device come in with the device's session.
    const a = await Peer.open(`${wsBase}/machines/${me.label}/ws?page=${pageId()}`, parsePhoneFrame, bearer(phoneSession));
    const aOpen = await a.control();
    step("device A comes in", aOpen.type === "open" && typeof aOpen.channel === "number" && aOpen.channel > 0, JSON.stringify(aOpen));
    const aSeen = await pc.control();
    step("computer hears device A open, and who it is", aSeen.type === "open" && aSeen.channel === aOpen.channel && typeof aSeen.device === "string" && typeof aSeen.account === "number", JSON.stringify(aSeen));

    const b = await Peer.open(`${wsBase}/machines/${me.label}/ws?page=${pageId()}`, parsePhoneFrame, bearer(phoneSession));
    const bOpen = await b.control();
    step("device B comes in", bOpen.type === "open" && typeof bOpen.channel === "number" && bOpen.channel === aOpen.channel + 1, JSON.stringify(bOpen));
    const bSeen = await pc.control();
    step("computer hears device B open", bSeen.type === "open" && bSeen.channel === bOpen.channel, JSON.stringify(bSeen));

    // Bytes cross both ways, each device getting only its own. Two sockets'
    // frames may reach the computer in either order.
    a.send(phoneFrame(HELLO, utf8("hello from A")));
    b.send(phoneFrame(DATA, new Uint8Array([1, 2, 3])));
    const arrived = [await pc.frame(), await pc.frame()];
    const fromA = arrived.find((f) => f.channel === aOpen.channel);
    const fromB = arrived.find((f) => f.channel === bOpen.channel);
    step("computer gets A's hello on A's channel", fromA?.type === HELLO && text(fromA.payload) === "hello from A", describe(fromA));
    step("computer gets B's data on B's channel", fromB?.type === DATA && [...fromB.payload].join() === "1,2,3", describe(fromB));
    pc.send(pcFrame(DATA, bOpen.channel, new Uint8Array([9, 9])));
    pc.send(pcFrame(HELLO, aOpen.channel, utf8("hello A")));
    const toB = await b.frame();
    const toA = await a.frame();
    step("device B gets its data", toB.type === DATA && [...toB.payload].join() === "9,9", describe(toB));
    step("device A gets its hello", toA.type === HELLO && text(toA.payload) === "hello A", describe(toA));

    // Without a session, nobody comes in.
    const stranger = await Peer.open(`${wsBase}/machines/${me.label}/ws`, parsePhoneFrame);
    const refused = await stranger.control();
    step("a device without a session is told signed_out", refused.type === "bye" && refused.reason === "signed_out", JSON.stringify(refused));

    // Devices leave; the computer hears it.
    a.ws.close(1000, "done");
    const aClosed = await pc.control();
    step("computer hears device A close", aClosed.type === "close" && aClosed.channel === aOpen.channel, JSON.stringify(aClosed));
    pc.send(pcFrame(CONTROL, bOpen.channel, utf8(JSON.stringify({ type: "close", reason: "bye" }))));
    const bGone = await b.control();
    step("the computer closes device B's channel", bGone.type === "bye" && bGone.reason === "bye", JSON.stringify(bGone));

    console.log(`\nall ${steps} steps passed against ${base}`);
    process.exitCode = 0;
  } catch (err) {
    console.error(`\nstopped: ${err instanceof Error ? err.message : String(err)}`);
    process.exitCode = 1;
  }
  // Let every socket finish closing before Node goes: exiting with sockets
  // mid-close trips an assertion in libuv on Windows.
  await Peer.closeAll();
}

// ---- helpers --------------------------------------------------------------

/// Two sessions of a test account, written into `cf dev`'s local D1.
/// Only the hashes go in, as sign-in stores them.
async function localSessions(): Promise<[string, string]> {
  const tokens: [string, string] = [b64url(crypto.getRandomValues(new Uint8Array(32))), b64url(crypto.getRandomValues(new Uint8Array(32)))];
  const hashes = await Promise.all(tokens.map(async (t) => hex(await sha256(utf8(t)))));
  const now = Math.floor(Date.now() / 1000);
  const rows = tokens.map((_t, i) => {
    const hash = hashes[i];
    const id = hex(crypto.getRandomValues(new Uint8Array(16)));
    const [name, kind] = i === 0 ? ["peers computer", "app"] : ["peers device", "phone"];
    return `INSERT INTO sessions (token_hash, id, name, kind, github_id, created_at, expires_at, last_used_at) VALUES ('${hash}', '${id}', '${name}', '${kind}', ${LOCAL_ACCOUNT}, ${now}, ${now + 86_400}, ${now});`;
  });
  const sql = [
    `INSERT INTO users (github_id, login, created_at, last_seen_at) VALUES (${LOCAL_ACCOUNT}, 'peers', ${now}, ${now}) ON CONFLICT DO NOTHING;`,
    ...rows,
  ].join(" ");
  // arakun-cloud-dev, by its ID (cloudflare.config.ts).
  execFileSync("npx", ["cf", "d1", "raw", "92565c5a-7896-4228-8c59-b6e4e402903a", "--local", "--sql", sql], { cwd: CLOUD_DIR, stdio: "ignore" });
  console.log(`two sessions of account ${LOCAL_ACCOUNT} written to the local D1`);
  return tokens;
}

/// A page id, as the page makes one.
function pageId() {
  return hex(crypto.getRandomValues(new Uint8Array(8)));
}

async function identity() {
  let jwk: JsonWebKey;
  try {
    jwk = JSON.parse(await readFile(KEY_FILE, "utf8"));
  } catch {
    // The Workers types give one return type for every algorithm and format.
    const pair = (await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
    jwk = (await crypto.subtle.exportKey("jwk", pair.privateKey)) as JsonWebKey;
    await writeFile(KEY_FILE, JSON.stringify(jwk, null, 2));
    console.log(`new key written to ${KEY_FILE}`);
  }
  const key = await crypto.subtle.importKey("jwk", jwk, { name: "ECDSA", namedCurve: "P-256" }, true, ["sign"]);
  const { d: _d, ...publicJwk } = jwk;
  const publicKey = await crypto.subtle.importKey("jwk", { ...publicJwk, key_ops: ["verify"] }, { name: "ECDSA", namedCurve: "P-256" }, true, ["verify"]);
  const pub = new Uint8Array((await crypto.subtle.exportKey("raw", publicKey)) as ArrayBuffer);
  return { key, pub, pubB64: b64url(pub), label: await labelOf(pub) };
}

async function sign(key: CryptoKey, data: Uint8Array): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, data));
}

function fromB64url(s: string): Uint8Array {
  return Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));
}

function text(bytes: Uint8Array): string {
  return new TextDecoder().decode(bytes);
}

/// A frame in a line: type, channel if any, and its bytes as text or numbers.
function describe(frame: (PhoneFrame & { channel?: number }) | undefined): string {
  if (!frame) return "nothing";
  const where = frame.channel === undefined ? "" : ` ch ${frame.channel}`;
  const body = frame.type === DATA ? [...frame.payload].join() : text(frame.payload);
  return `type ${frame.type}${where}: ${body}`;
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

/// What a socket hands the queue: a frame, or what else happened.
type Arrival<F> = F | { text: string } | { bad: true } | { closed: { code: number; reason: string } };

/// One socket with a queue of what arrived, parsed with the side's frame parser.
class Peer<F extends PhoneFrame> {
  static all: { ws: WebSocket; closed: boolean; untilClosed(): Promise<void> }[] = [];

  readonly ws: WebSocket;
  private queue: Arrival<F>[] = [];
  private waiting: ((v: Arrival<F>) => void)[] = [];
  private onClose: (() => void)[] = [];
  closed = false;

  /// `init` may carry headers: Node's WebSocket sends them with the upgrade.
  static open<F extends PhoneFrame>(url: string, parse: (bytes: Uint8Array) => F | null, init: { headers?: Record<string, string> } = {}): Promise<Peer<F>> {
    return new Promise((resolve, reject) => {
      // Node's WebSocket takes headers; the Workers types know only protocols.
      const ws = new (WebSocket as unknown as new (url: string, init: object) => WebSocket)(url, init);
      ws.binaryType = "arraybuffer";
      const t = setTimeout(() => reject(new Error(`no socket at ${url}`)), TIMEOUT_MS);
      ws.addEventListener("open", () => {
        clearTimeout(t);
        resolve(new Peer(ws, parse));
      });
      ws.addEventListener("error", () => {
        clearTimeout(t);
        reject(new Error(`socket failed: ${url}`));
      });
    });
  }

  /// Closes what is still open and waits for every close event, briefly.
  static async closeAll() {
    const pending = Peer.all.filter((p) => !p.closed);
    for (const p of pending) p.ws.close(1000, "done");
    await Promise.race([Promise.all(pending.map((p) => p.untilClosed())), sleep(2000)]);
  }

  constructor(ws: WebSocket, parse: (bytes: Uint8Array) => F | null) {
    this.ws = ws;
    Peer.all.push(this);
    ws.addEventListener("message", (ev) => {
      const data: unknown = ev.data;
      this.push(typeof data === "string" ? { text: data } : (parse(new Uint8Array(data as ArrayBuffer)) ?? { bad: true }));
    });
    ws.addEventListener("close", (ev) => {
      this.closed = true;
      for (const f of this.onClose) f();
      this.push({ closed: { code: ev.code, reason: ev.reason } });
    });
  }

  untilClosed(): Promise<void> {
    return this.closed ? Promise.resolve() : new Promise<void>((r) => this.onClose.push(r));
  }

  push(v: Arrival<F>): void {
    const w = this.waiting.shift();
    if (w) w(v);
    else this.queue.push(v);
  }

  send(bytes: ArrayBuffer): void {
    this.ws.send(bytes);
  }

  next(): Promise<Arrival<F>> {
    const got = this.queue.shift();
    if (got !== undefined) return Promise.resolve(got);
    return new Promise((resolve, reject) => {
      const waiter = (v: Arrival<F>) => {
        clearTimeout(t);
        resolve(v);
      };
      const t = setTimeout(() => {
        this.waiting = this.waiting.filter((w) => w !== waiter);
        reject(new Error("nothing arrived in time"));
      }, TIMEOUT_MS);
      this.waiting.push(waiter);
    });
  }

  async frame(): Promise<F> {
    const got = await this.next();
    if ("closed" in got) throw new Error(`socket closed: ${JSON.stringify(got.closed)}`);
    if (!("type" in got)) throw new Error(`not a frame: ${JSON.stringify(got)}`);
    return got;
  }

  async control(expected?: string): Promise<Record<string, unknown>> {
    const got = await this.frame();
    if (got.type !== CONTROL) throw new Error(`not a control frame: ${JSON.stringify(got)}`);
    const msg: unknown = JSON.parse(text(got.payload));
    if (typeof msg !== "object" || msg === null) throw new Error(`not a control message: ${text(got.payload)}`);
    if (expected && "type" in msg && msg.type !== expected) throw new Error(`expected ${expected}, got ${JSON.stringify(msg)}`);
    return msg as Record<string, unknown>;
  }
}

await main();
