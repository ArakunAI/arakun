// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Cloud machines: who may have one, the key and session a container starts
// with, and the lifecycle (start, sleep with a snapshot, wake from it) driven
// with a stand-in for `ctx.container`. The tests run without containers.
import { env, runInDurableObject } from "cloudflare:test";
import { describe, expect, it, vi } from "vitest";
import { CLOUD_FLAG } from "../src/access_requests";
import {
  BACKSTOP_MS,
  RESTORE_TRIES,
  CHECK_MS,
  FIRST_START_CHECK_MS,
  GRACE_MS,
  IDLE_CPU_SECONDS,
  IDLE_MS,
  IMAGE,
  MODEL_ENV,
  MachineLife,
  SIGNIN_VAR,
  SERVER_DIR,
  STUCK_MS,
  UPDATE_SECONDS,
  UPDATE_STATUS,
  asleepText,
  judge,
  newMachineKey,
  nextStep,
  parseActivity,
  parseStatus,
  startEnv,
  type Activity,
  type Box,
  type TurnActivity,
  type GitHandler,
  type LastStart,
  type MachineRecord,
} from "../src/cloud_machine";
import { listOf } from "../src/cloud_hosts";
import { inward, OPEN_MS, PREVIEW_COOKIE, previewFetch, previewOf, TICKET_MS } from "../src/cloud_preview";
import { hostsFor, MODEL_VAR, OUTSIDE, VERTEX_FILE, VERTEX_VAR, open, parseModel, seal, wantsKey } from "../src/cloud_model";
import { fill, headersToFill, keep, parseGiven, READ_KEY, REMOVE_KEY, WRITE_KEY, type Given } from "../src/cloud_keychain";
import { STOP_ALL_KEY } from "../src/cloud_meter";
import { SIZES } from "../src/cloud_size";
import { rateLimited, workRefusal } from "../src/cloud_machines";
import { labelOf } from "../src/relay/label";
import { fromB64url } from "../src/util";
import type { CheckpointState } from "../src/cloud_checkpoints";
import { R2Copies, sweepCopies, type Copies, type Copy } from "../src/cloud_copy";
import { asMachine, CloudEgress, hostsOf, MIN_SERVER, noteHost, startCommand, sweepHosts, trustsStore } from "../src/cloud_egress";
import { SandboxBackupError } from "@cloudflare/sandbox";
import { ADMIN, as, call, signIn, type SignedIn } from "./helpers";
import * as phonePush from "../src/phone_push";
import { claim, openPc, openPhone, type Computer } from "./relay/helpers";

let nextId = 70_000;

/// A signed-in account, with the `cloud` flag unless told otherwise.
async function owner(flag = true): Promise<SignedIn> {
  const id = nextId++;
  const me = await signIn(id, `cloud${id}`);
  if (flag) expect((await call("PUT", `/admin/users/${me.account_id}/flags/${CLOUD_FLAG}`, ADMIN)).status).toBe(200);
  return me;
}

function post(path: string, session: string, body?: unknown): Promise<Response> {
  return call("POST", path, { ...as(session), "Content-Type": "application/json" }, body === undefined ? undefined : JSON.stringify(body));
}

/// A machine record for `who`, with a fresh key.
async function machineOf(who: SignedIn, name = "Cloud"): Promise<MachineRecord> {
  const key = await newMachineKey();
  return { ...key, githubId: who.account_id, name, base: "https://app.arakun.dev" };
}

/// The machine's key as the relay tests' computer, to claim with.
async function computerOf(m: MachineRecord): Promise<Computer> {
  const privateKey = await crypto.subtle.importKey("pkcs8", fromB64url(m.identity)!, { name: "ECDSA", namedCurve: "P-256" }, true, ["sign"]);
  const pub = fromB64url(m.identityPublic)!;
  const publicKey = await crypto.subtle.importKey("raw", pub, { name: "ECDSA", namedCurve: "P-256" }, true, ["verify"]);
  return { key: { privateKey, publicKey }, pub, pubB64: m.identityPublic, label: m.label };
}

/// What the stand-in container was asked, and what it answers.
class FakeBox implements Box {
  running = false;
  images: Record<string, string> = { [IMAGE]: "registry.test/server@sha256:one" };
  starts: ContainerStartupOptions[] = [];
  execs: { cmd: string[]; options?: ContainerExecOptions }[] = [];
  snapshots = 0;
  destroyed: unknown[] = [];
  timeouts: number[] = [];
  /// What `arakun-server status` prints; null makes it fail.
  status: string | null = statusText(0, 0, 0);
  /// What `arakun-server status --json` prints; null fails it, as an image
  /// from before it does.
  statusJson: string | null = null;
  /// The next exec of `true` throws, as when a snapshot does not restore.
  failNextStart = false;
  /// Runs, once, while the start's first command waits.
  onFirstCommand: (() => Promise<void>) | null = null;
  /// What removing the model credentials exits with.
  modelRemoval = 0;
  /// What machine/update left in its status file; null when there is none.
  update: string | null = null;
  /// The keychain's key on its disk, and on the disk of each snapshot.
  key = "";
  keys: Record<string, string> = {};
  /// The hosts handed to a handler, with how many starts came before each.
  intercepts: { host: string; binding: Fetcher; startsBefore: number }[] = [];

  /// What the web server on a port answers; null when nothing listens.
  web: ((request: Request) => Response) | null = null;
  getTcpPort(): Fetcher {
    return {
      fetch: async (request: Request) => {
        if (!this.web) throw new Error("the container is not listening");
        return this.web(request);
      },
    } as unknown as Fetcher;
  }
  async interceptOutboundHttp(): Promise<void> {}
  async interceptAllOutboundHttp(binding: Fetcher): Promise<void> {
    this.intercepts.push({ host: "http", binding, startsBefore: this.starts.length });
  }
  async interceptOutboundHttps(addr: string, binding: Fetcher): Promise<void> {
    this.intercepts.push({ host: addr, binding, startsBefore: this.starts.length });
  }

  start(options?: ContainerStartupOptions): void {
    if (this.running) throw new Error("already running");
    this.starts.push(options!);
    const from = options as { containerSnapshot?: { id: string } } | undefined;
    this.key = this.keys[from?.containerSnapshot?.id ?? ""] ?? "";
    this.running = true;
  }
  monitor(): Promise<void> {
    return new Promise(() => {});
  }
  async destroy(error?: unknown): Promise<void> {
    this.destroyed.push(error);
    this.running = false;
  }
  async snapshotContainer(options?: ContainerSnapshotOptions): Promise<ContainerSnapshot> {
    this.snapshots++;
    this.keys[`snap-${this.snapshots}`] = this.key;
    return { id: `snap-${this.snapshots}`, size: 1000, name: options?.name };
  }
  async setInactivityTimeout(durationMs: number | bigint): Promise<void> {
    this.timeouts.push(Number(durationMs));
  }
  async exec(cmd: string[], options?: ContainerExecOptions): Promise<ExecProcess> {
    this.execs.push({ cmd, options });
    if (cmd[0] === "true" && this.onFirstCommand) {
      const run = this.onFirstCommand;
      this.onFirstCommand = null;
      await run();
    }
    if (cmd[0] === "true" && this.failNextStart) {
      this.failNextStart = false;
      throw new Error("snapshot not found");
    }
    if (!this.running) throw new Error("The container has not been started");
    const line = cmd.join(" ");
    if (cmd === WRITE_KEY) this.key = options!.env!["ARAKUN_KEYCHAIN_KEY"]!;
    if (cmd === REMOVE_KEY) this.key = "";
    const isStatus = line === "/usr/local/bin/arakun-server status";
    const isJson = line === "/usr/local/bin/arakun-server status --json";
    const isUpdate = line === `cat ${UPDATE_STATUS}`;
    const text = isStatus ? (this.status ?? "") : isJson ? (this.statusJson ?? "") : isUpdate ? (this.update ?? "") : cmd === READ_KEY ? this.key : "";
    const exitCode =
      (isStatus && this.status === null) || (isJson && this.statusJson === null) || (isUpdate && this.update === null)
        ? 1
        : line === `${MODEL_ENV} forget`
          ? this.modelRemoval
          : 0;
    return {
      stdin: null,
      stdout: null,
      stderr: null,
      pid: 1,
      isPty: false,
      exitCode: Promise.resolve(exitCode),
      output: async () => ({ stdout: new TextEncoder().encode(text).buffer as ArrayBuffer, stderr: new ArrayBuffer(0), exitCode }),
      kill() {},
      resize() {},
    };
  }
}

function statusText(working: number, busy: number, connected: number): string {
  return [
    "arakun server 0.24.0 on Cloud",
    "reach     relay",
    "account   octocat",
    `devices   2 paired, ${connected} connected`,
    "folders   1",
    `sessions  3 (${working} working, 0 waiting on you, ${busy} agents busy)`,
  ].join("\n");
}

/// An open turn, quiet unless told otherwise.
function turn(fields: Partial<TurnActivity> = {}): TurnActivity {
  return { session: "s1", started: null, last_event: null, waiting_on_you: false, tool: null, cpu_seconds: null, ...fields };
}

function activity(turns: TurnActivity[], connected = 0): Activity {
  return { connected, turns };
}

/// Runs `body` with the lifecycle of a fresh machine object, over its real
/// storage and a stand-in container.
async function withLife<T>(
  m: MachineRecord,
  box: FakeBox,
  body: (life: MachineLife, storage: DurableObjectStorage) => Promise<T>,
  git?: GitHandler,
  copies?: Copies,
  web?: (m: MachineRecord) => Fetcher,
): Promise<T> {
  const ns = env.CLOUD_MACHINE!;
  const stub = ns.get(ns.idFromName(m.label));
  return runInDurableObject(stub, async (_instance, state) => {
    const life = new MachineLife(state.storage, box, env, git, copies, web);
    if (!(await life.record())) await life.create(m);
    return body(life, state.storage);
  });
}

async function cloudSessions(label: string): Promise<number> {
  return (await env.DB.prepare("SELECT COUNT(*) AS n FROM sessions WHERE kind = 'cloud' AND machine_label = ?").bind(label).first<number>("n"))!;
}

describe("the cloud machine routes", () => {
  it("need a session", async () => {
    expect((await call("GET", "/cloud/machines")).status).toBe(401);
    expect((await call("POST", "/cloud/machines")).status).toBe(401);
  });

  it("need the cloud flag", async () => {
    const me = await owner(false);
    expect((await call("GET", "/cloud/machines", as(me.session))).status).toBe(403);
    expect((await post("/cloud/machines", me.session)).status).toBe(403);
    const n = await env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_machines").first<number>("n");
    expect(n).toBe(0);
  });

  it("refuse to make or wake one without a linked GitHub account", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    await env.DB.prepare("DELETE FROM identities WHERE account_id = ? AND provider = 'github'").bind(me.account_id).run();
    const wake = await post(`/cloud/machines/${made.label}/wake`, me.session);
    expect(wake.status).toBe(403);
    expect(await wake.json()).toEqual({ error: "github required" });
    await call("DELETE", `/cloud/machines/${made.label}`, as(me.session));
    const again = await post("/cloud/machines", me.session);
    expect(again.status).toBe(403);
    expect(await again.json()).toEqual({ error: "github required" });
  });

  it("refuse a blocked account, flag or not", async () => {
    const me = await owner();
    expect((await call("PUT", `/admin/users/${me.account_id}/block`, ADMIN)).status).toBe(204);
    expect((await post("/cloud/machines", me.session)).status).toBe(403);
  });

  it("refuse a cloud session, even its own machine's", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const vars = await startEnv(env, { ...(await machineOf(me)), label: made.label }, false);
    for (const [method, path] of [
      ["GET", "/cloud/machines"],
      ["POST", "/cloud/machines"],
      ["POST", `/cloud/machines/${made.label}/wake`],
      ["DELETE", `/cloud/machines/${made.label}`],
    ] as const) {
      expect((await call(method, path, as(vars!["ARAKUN_CLOUD_SESSION"]!))).status, `${method} ${path}`).toBe(401);
    }
  });

  it("make a named machine and list it", async () => {
    const me = await owner();
    const res = await post("/cloud/machines", me.session, { name: "  Builder  " });
    expect(res.status).toBe(201);
    const made = await res.json<{ label: string; name: string; running: boolean; snapshot: boolean }>();
    expect(made).toMatchObject({ name: "Builder", running: false, snapshot: false });
    expect(made.label).toMatch(/^[a-z2-7]{16}$/);
    const row = await env.DB.prepare("SELECT account_id, name FROM cloud_machines WHERE label = ?").bind(made.label).first();
    expect(row).toEqual({ account_id: me.account_id, name: "Builder" });

    const list = await (await call("GET", "/cloud/machines", as(me.session))).json<{ label: string }[]>();
    expect(list.map((m) => m.label)).toEqual([made.label]);
  });

  it("make as many machines as the plan gives, each with a name of its own, and refuse one more", async () => {
    const me = await owner();
    const names: string[] = [];
    for (let i = 0; i < 3; i++) {
      const res = await post("/cloud/machines", me.session);
      expect(res.status).toBe(201);
      names.push((await res.json<{ name: string }>()).name);
    }
    expect(names).toEqual(["Cloud", "Cloud 2", "Cloud 3"]);
    const over = await post("/cloud/machines", me.session);
    expect(over.status).toBe(403);
    expect(await over.json()).toEqual({
      error: "This account has 3 cloud environments, the most it may have. Remove one to make another.",
      max_machines: 3,
    });
    const list = await (await call("GET", "/cloud/machines", as(me.session))).json<{ name: string; label: string }[]>();
    expect(list.map((m) => m.name)).toEqual(["Cloud", "Cloud 2", "Cloud 3"]);
    // Refused makes take nothing from the rate limit.
    for (let i = 0; i < 12; i++) expect((await post("/cloud/machines", me.session)).status).toBe(403);
    expect((await post(`/cloud/machines/${list[0]!.label}/wake`, me.session)).status).not.toBe(429);

    // The count is a number on the plan, so KV moves it.
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudMachines: 4 } }));
    expect((await post("/cloud/machines", me.session)).status).toBe(201);
  });

  it("give a new machine the first default name no other machine of the account has", async () => {
    const me = await owner();
    const first = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    await post("/cloud/machines", me.session, { name: "Cloud 3" });
    expect((await (await post("/cloud/machines", me.session)).json<{ name: string }>()).name).toBe("Cloud 2");
    await call("DELETE", `/cloud/machines/${first.label}`, as(me.session));
    expect((await (await post("/cloud/machines", me.session)).json<{ name: string }>()).name).toBe("Cloud");
  });

  it("limit how often an account makes and wakes machines, and never refuse a stop", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    // The limiter counts in windows of a minute: a window that ends between
    // two requests starts the count again, so try again in the next one.
    let make = 0;
    for (let tries = 0; tries < 3 && make !== 429; tries++) {
      let last = 0;
      for (let i = 0; i < 40 && last !== 429; i++) last = (await post(`/cloud/machines/${made.label}/wake`, me.session)).status;
      expect(last).toBe(429);
      const res = await post("/cloud/machines", me.session);
      make = res.status;
      if (make === 429) expect(await res.json()).toEqual({ error: "Too many starts of cloud environments this minute. Try again in a minute." });
    }
    // Making counts on the same limit; a stop is never refused by it.
    expect(make).toBe(429);
    expect((await post(`/cloud/machines/${made.label}/sleep`, me.session)).status).toBe(204);
    // Another account has its own.
    const other = await owner();
    expect((await post("/cloud/machines", other.session)).status).toBe(201);
  });

  it("answer 503 when the limit cannot be checked", async () => {
    const broken = { ...env, CLOUD_MACHINE_LIMIT: { limit: async () => Promise.reject(new Error("down")) } } as unknown as typeof env;
    const res = await rateLimited(broken, 1);
    expect(res?.status).toBe(503);
    expect(await res?.json()).toEqual({ error: "Could not check how often this account starts cloud environments. Try again." });
  });

  it("give two machines made at once names of their own", async () => {
    const me = await owner();
    const made = await Promise.all([post("/cloud/machines", me.session), post("/cloud/machines", me.session), post("/cloud/machines", me.session)]);
    const names = await Promise.all(made.map(async (r) => (await r.json<{ name: string }>()).name));
    expect(names.sort()).toEqual(["Cloud", "Cloud 2", "Cloud 3"]);
  });

  it("refuse one more cloud machine with its count before the plan's machines", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { machines: 1, cloudMachines: 1 } }));
    expect((await post("/cloud/machines", me.session)).status).toBe(201);
    await env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES ('deskdeskdeskdesk', ?, 'p', 'Desk', 'app', 1, 1)")
      .bind(me.account_id)
      .run();
    const res = await post("/cloud/machines", me.session);
    expect(res.status).toBe(403);
    expect(await res.json()).toMatchObject({ max_machines: 1 });
  });

  it("keep a cloud machine from being forgotten as a plain machine, which would leave its container", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    await env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES (?, ?, 'p', 'Cloud', 'server', 1, 1)")
      .bind(made.label, me.account_id)
      .run();
    const res = await call("DELETE", `/machines/${made.label}`, as(me.session));
    expect(res.status).toBe(409);
    expect(await res.json()).toEqual({ error: "This is a cloud environment. Remove it under Cloud, on your phone or in Arakun, so its files go too." });
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM machines WHERE label = ?").bind(made.label).first<number>("n")).toBe(1);
  });

  it("refuse a bad name", async () => {
    const me = await owner();
    expect((await post("/cloud/machines", me.session, { name: "" })).status).toBe(400);
    expect((await post("/cloud/machines", me.session, { name: "x".repeat(101) })).status).toBe(400);
    expect((await post("/cloud/machines", me.session, { name: 7 })).status).toBe(400);
  });

  it("answer 503 for a wake where there is no container, as in the tests", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    expect((await post(`/cloud/machines/${made.label}/wake`, me.session)).status).toBe(503);
  });

  it("hide another account's machine", async () => {
    const me = await owner();
    const other = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    expect((await post(`/cloud/machines/${made.label}/wake`, other.session)).status).toBe(404);
    expect((await post(`/cloud/machines/${made.label}/sleep`, other.session)).status).toBe(404);
    expect((await call("DELETE", `/cloud/machines/${made.label}`, as(other.session))).status).toBe(404);
    expect(await (await call("GET", "/cloud/machines", as(other.session))).json()).toEqual([]);
  });

  it("remove a machine with its key, its registration and its session", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    await env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES (?, ?, 'p', 'Cloud', 'server', 1, 1)")
      .bind(made.label, me.account_id)
      .run();
    expect((await call("DELETE", `/cloud/machines/${made.label}`, as(me.session))).status).toBe(204);
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_machines").first<number>("n")).toBe(0);
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM machines WHERE label = ?").bind(made.label).first<number>("n")).toBe(0);
    expect(await env.CLOUD_MACHINE!.get(env.CLOUD_MACHINE!.idFromName(made.label)).state()).toBeNull();
    // Room for a new one.
    expect((await post("/cloud/machines", me.session)).status).toBe(201);
  });

  it("count a cloud machine that has not registered yet against the plan's machines", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { machines: 2 } }));
    await env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES ('deskdeskdeskdesk', ?, 'p', 'Desk', 'app', 1, 1)")
      .bind(me.account_id)
      .run();
    // Two at once: one place is left, so one gets it.
    const made = await Promise.all([post("/cloud/machines", me.session), post("/cloud/machines", me.session)]);
    expect(made.map((r) => r.status).sort()).toEqual([201, 409]);
    expect((await post("/cloud/machines", me.session)).status).toBe(409);
  });

  it("count against the plan's machines", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { machines: 1 } }));
    await env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES ('deskdeskdeskdesk', ?, 'p', 'Desk', 'app', 1, 1)")
      .bind(me.account_id)
      .run();
    expect((await post("/cloud/machines", me.session)).status).toBe(409);
  });
});

describe("the operator's cloud machine routes", () => {
  it("need the admin secret", async () => {
    expect((await call("GET", "/admin/cloud/machines")).status).toBe(401);
  });

  it("list every machine and put one to sleep, with a log entry", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const list = await (await call("GET", "/admin/cloud/machines", ADMIN)).json<Record<string, unknown>[]>();
    expect(list).toEqual([expect.objectContaining({ label: made.label, account_id: me.account_id, login: me.login, running: false, snapshot: false })]);
    expect((await call("POST", `/admin/cloud/machines/${made.label}/sleep`, ADMIN)).status).toBe(204);
    const log = await env.DB.prepare("SELECT action, account_id, detail FROM admin_log WHERE action = 'cloud.machine.sleep'").first();
    expect(log).toEqual({ action: "cloud.machine.sleep", account_id: me.account_id, detail: JSON.stringify({ label: made.label }) });
    expect((await call("POST", "/admin/cloud/machines/aaaaaaaaaaaaaaaa/sleep", ADMIN)).status).toBe(404);
  });

  it("show how long each machine's last start took", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const start: LastStart = { at: 5, restored: true, up_ms: 1200, dialed_ms: 3400 };
    const ns = env.CLOUD_MACHINE!;
    await runInDurableObject(ns.get(ns.idFromName(made.label)), (_i, state) => state.storage.put("last_start", start));
    const list = await (await call("GET", "/admin/cloud/machines", ADMIN)).json<Record<string, unknown>[]>();
    expect(list.find((r) => r["label"] === made.label)).toMatchObject({ last_start: start });
  });

  it("show the server each machine runs, once it has said", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const list = await (await call("GET", "/admin/cloud/machines", ADMIN)).json<Record<string, unknown>[]>();
    expect(list.find((r) => r["label"] === made.label)).toMatchObject({ server_version: null, update_error: null });
    const ns = env.CLOUD_MACHINE!;
    await runInDurableObject(ns.get(ns.idFromName(made.label)), async (_i, state) => {
      await state.storage.put("server", { version: "v0.41.2", error: "could not download v0.41.3", at: 1 });
    });
    const after = await (await call("GET", "/admin/cloud/machines", ADMIN)).json<Record<string, unknown>[]>();
    expect(after.find((r) => r["label"] === made.label)).toMatchObject({ server_version: "v0.41.2", update_error: "could not download v0.41.3" });
  });
});

describe("a machine's key", () => {
  it("is ring's PKCS#8, and gives the label of its public half", async () => {
    const key = await newMachineKey();
    const der = fromB64url(key.identity)!;
    const pub = fromB64url(key.identityPublic)!;
    expect(der.length).toBe(138);
    expect(pub.length).toBe(65);
    expect(Array.from(der.subarray(der.length - 65))).toEqual(Array.from(pub));
    expect(key.label).toBe(await labelOf(pub));
    // A standard PKCS#8 too: WebCrypto reads it and signs what the public half verifies.
    const m = { ...key, githubId: 1, name: "x", base: "https://x" };
    const me = await computerOf(m);
    const data = new TextEncoder().encode("hello");
    const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, me.key.privateKey, data);
    expect(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, me.key.publicKey, sig, data)).toBe(true);
  });
});

describe("the environment a machine starts with", () => {
  it("signs the server in at its own door, where the key claims the label", async () => {
    const me = await owner();
    const m = await machineOf(me, "Builder");
    const vars = (await startEnv(env, m, true))!;
    expect(vars).toMatchObject({
      ARAKUN_CLOUD_NAME: "Builder",
      ARAKUN_CLOUD_BASE: "https://app.arakun.dev",
      ARAKUN_CLOUD_GITHUB_ID: String(me.account_id),
      ARAKUN_CLOUD_LOGIN: me.login,
      ARAKUN_CLOUD_IDENTITY: m.identity,
      ARAKUN_CLOUD_IDENTITY_PUBLIC: m.identityPublic,
    });
    const pc = await openPc(m.label, vars["ARAKUN_CLOUD_SESSION"]!, "name=Builder&kind=server");
    expect(await claim(pc, await computerOf(m))).toEqual({ type: "claimed" });
    const row = await env.DB.prepare("SELECT account_id, kind, name FROM machines WHERE label = ?").bind(m.label).first();
    expect(row).toEqual({ account_id: me.account_id, kind: "server", name: "Builder" });
  });

  it("tells the machine's object when its server dials the relay", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const vars = (await startEnv(env, m, true))!;
    const at = Date.now() - 4000;
    const started: LastStart = { at, restored: true, up_ms: 1500, dialed_ms: null };
    await withLife(m, new FakeBox(), (_life, storage) => storage.put("last_start", started));
    await openPc(m.label, vars["ARAKUN_CLOUD_SESSION"]!, "name=Cloud&kind=server");
    let last = started;
    for (let i = 0; i < 50 && last.dialed_ms === null; i++) {
      await new Promise((r) => setTimeout(r, 20));
      last = (await withLife(m, new FakeBox(), (_life, storage) => storage.get<LastStart>("last_start")))!;
    }
    expect(last.dialed_ms).toBeGreaterThanOrEqual(4000);

  });

  it("opens the door to a device that asks for a wake itself without waking the machine", async () => {
    const me = await owner();
    const m = await machineOf(me);
    await env.DB.batch([
      env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at) VALUES (?, ?, 'Cloud', 1)").bind(m.label, me.account_id),
      env.DB.prepare("INSERT INTO machines (label, account_id, pub, name, kind, created_at, last_seen_at) VALUES (?, ?, 'p', 'Cloud', 'server', 1, 1)").bind(
        m.label,
        me.account_id,
      ),
    ]);
    const lastActive = () => withLife(m, new FakeBox(), (_life, storage) => storage.get<number>("last_active"));
    const asks = await openPhone(m.label, me.session, "wake=0");
    expect(await asks.inbox.control()).toEqual({ type: "open", channel: 1 });
    await new Promise((r) => setTimeout(r, 100));
    expect(await lastActive()).toBeUndefined();

    // `wake=1`, and a device from before, wake it by coming to the door.
    for (const query of ["wake=1", ""]) {
      await withLife(m, new FakeBox(), (_life, storage) => storage.delete("last_active"));
      await openPhone(m.label, me.session, query);
      let woke: number | undefined;
      for (let i = 0; i < 50 && woke === undefined; i++) {
        await new Promise((r) => setTimeout(r, 20));
        woke = await lastActive();
      }
      expect(woke).toBeGreaterThan(0);
    }
  });

  it("leaves the key out when the disk has it", async () => {
    const me = await owner();
    const vars = (await startEnv(env, await machineOf(me), false))!;
    expect(vars["ARAKUN_CLOUD_IDENTITY"]).toBeUndefined();
    expect(vars["ARAKUN_CLOUD_IDENTITY_PUBLIC"]).toBeUndefined();
  });

  it("ends the session of the start before", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const first = (await startEnv(env, m, true))!;
    const second = (await startEnv(env, m, false))!;
    expect(second["ARAKUN_CLOUD_SESSION"]).not.toBe(first["ARAKUN_CLOUD_SESSION"]);
    expect(await cloudSessions(m.label)).toBe(1);
    const pc = await openPc(m.label, first["ARAKUN_CLOUD_SESSION"]!, "name=Cloud&kind=server");
    expect(await pc.inbox.control()).toEqual({ type: "bye", reason: "signed_out" });
  });

  it("names the server and the agents' adapters the machine updates its disk to", async () => {
    const me = await owner();
    const named = {
      ...env,
      CLOUD_SERVER_VERSION: "v0.41.2",
      CLOUD_CLAUDE_ACP: "@agentclientprotocol/claude-agent-acp@0.102.0",
      CLOUD_CODEX_ACP: "@agentclientprotocol/codex-acp@2.6.0",
    };
    const vars = (await startEnv(named, await machineOf(me), false))!;
    expect(vars).toMatchObject({
      ARAKUN_CLOUD_SERVER_VERSION: "v0.41.2",
      ARAKUN_CLOUD_CLAUDE_ACP: "@agentclientprotocol/claude-agent-acp@0.102.0",
      ARAKUN_CLOUD_CODEX_ACP: "@agentclientprotocol/codex-acp@2.6.0",
      ARAKUN_CLOUD_UPDATE_SECONDS: String(UPDATE_SECONDS),
    });
  });

  it("names no version it does not have, or one that is not a version", async () => {
    const me = await owner();
    const odd = { ...env, CLOUD_SERVER_VERSION: "v1.2.3; rm -rf /", CLOUD_CLAUDE_ACP: "claude-agent-acp@latest", CLOUD_CODEX_ACP: "@x/y@1.2" };
    const vars = (await startEnv(odd, await machineOf(me), false))!;
    expect(vars["ARAKUN_CLOUD_SERVER_VERSION"]).toBeUndefined();
    expect(vars["ARAKUN_CLOUD_CLAUDE_ACP"]).toBeUndefined();
    expect(vars["ARAKUN_CLOUD_CODEX_ACP"]).toBeUndefined();
  });

  it("is refused without the flag, or for a blocked account", async () => {
    const plain = await owner(false);
    expect(await startEnv(env, await machineOf(plain), true)).toBeNull();
    const blocked = await owner();
    await call("PUT", `/admin/users/${blocked.account_id}/block`, ADMIN);
    expect(await startEnv(env, await machineOf(blocked), true)).toBeNull();
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM sessions WHERE kind = 'cloud'").first<number>("n")).toBe(0);
  });
});

describe("the server's status", () => {
  it("reads the counts", () => {
    expect(parseStatus(statusText(1, 2, 3))).toEqual({ working: 1, agentsBusy: 2, connected: 3 });
    expect(parseStatus("arakun server is not running")).toBeNull();
  });

  it("keeps a machine up while a turn runs or a device is connected, and lets it sleep after the idle time", () => {
    const t = 10_000_000;
    const idle = parseStatus(statusText(0, 0, 0));
    expect(nextStep(t, t - IDLE_MS + 1, idle)).toEqual({ sleep: false, lastActive: t - IDLE_MS + 1 });
    expect(nextStep(t, t - IDLE_MS, idle)).toEqual({ sleep: true, lastActive: t - IDLE_MS });
    for (const busy of [statusText(1, 0, 0), statusText(0, 1, 0), statusText(0, 0, 1)]) {
      expect(nextStep(t, 0, parseStatus(busy))).toEqual({ sleep: false, lastActive: t });
    }
    // A server that does not answer is idle.
    expect(nextStep(t, 0, null).sleep).toBe(true);
  });
});

describe("the server's turns", () => {
  const t = 100_000_000;
  const secs = (ms: number) => Math.floor(ms / 1000);

  it("reads `status --json` and turns down anything else", () => {
    const one = turn({ last_event: 99_000, tool: { kind: "execute", since: 98_000 }, cpu_seconds: 12.5 });
    expect(parseActivity(JSON.stringify({ devices_connected: 1, turns: [one] }))).toEqual({ connected: 1, turns: [one] });
    expect(parseActivity(JSON.stringify({ devices_connected: 0, turns: [] }))).toEqual({ connected: 0, turns: [] });
    for (const bad of [
      "arakun server 0.35.0 on Cloud",
      "null",
      JSON.stringify({ turns: [] }),
      JSON.stringify({ devices_connected: 0, turns: [{ ...one, session: 7 }] }),
      JSON.stringify({ devices_connected: 0, turns: [{ ...one, tool: { kind: "execute" } }] }),
      JSON.stringify({ devices_connected: 0, turns: [{ ...one, last_event: "soon" }] }),
    ]) {
      expect(parseActivity(bad), bad).toBeNull();
    }
  });

  it("keeps a turn working while its agent sends events", () => {
    const before = { s1: { cpu: null, workedAt: t - STUCK_MS - 1 } };
    const step = judge(t, t - IDLE_MS, activity([turn({ last_event: secs(t - 60_000) })]), before);
    expect(step).toEqual({ sleep: null, lastActive: t, turns: { s1: { cpu: null, workedAt: secs(t - 60_000) * 1000 } } });
  });

  it("keeps a quiet turn working while a tool uses CPU, and not without a tool", () => {
    const before = { s1: { cpu: 100, workedAt: t - STUCK_MS } };
    const build = turn({ tool: { kind: "execute", since: secs(t - STUCK_MS) }, cpu_seconds: 100 + IDLE_CPU_SECONDS });
    expect(judge(t, 0, activity([build]), before).sleep).toBeNull();
    // A process that ended takes its CPU with it: still work.
    expect(judge(t, 0, activity([{ ...build, cpu_seconds: 40 }]), before).sleep).toBeNull();
    // The tool idles.
    expect(judge(t, 0, activity([{ ...build, cpu_seconds: 101 }]), before).sleep).toBe("stuck");
    // CPU with no tool running is not the turn's work.
    expect(judge(t, 0, activity([turn({ cpu_seconds: 500 })]), before).sleep).toBe("stuck");
  });

  it("lets a turn seen for the first time work, then finds it stuck after STUCK_MS", () => {
    const quiet = turn({ last_event: secs(t - 2 * STUCK_MS), cpu_seconds: 3 });
    const first = judge(t, 0, activity([quiet]), {});
    expect(first).toMatchObject({ sleep: null, turns: { s1: { cpu: 3, workedAt: t } } });
    expect(judge(t + STUCK_MS - 1, t, activity([quiet]), first.turns).sleep).toBeNull();
    expect(judge(t + STUCK_MS, t, activity([quiet]), first.turns).sleep).toBe("stuck");
  });

  it("lets a turn waiting on you sleep the machine after the idle time", () => {
    const asking = activity([turn({ waiting_on_you: true })]);
    const before = { s1: { cpu: null, workedAt: t - 2 * STUCK_MS } };
    expect(judge(t, t - IDLE_MS + 1, asking, before)).toMatchObject({ sleep: null, lastActive: t - IDLE_MS + 1 });
    expect(judge(t, t - IDLE_MS, asking, before)).toMatchObject({ sleep: "waiting", turns: { s1: { workedAt: t } } });
    // With nothing open it is the usual idle.
    expect(judge(t, t - IDLE_MS, activity([]), {}).sleep).toBe("idle");
  });

  describe("with what the relay says of use", () => {
    const quiet = { used_at: null, holding: 0 };

    it("sleeps GRACE_MS after the last frame or wake, not IDLE_MS", () => {
      expect(judge(t, t - GRACE_MS + 1, activity([]), {}, quiet).sleep).toBeNull();
      expect(judge(t, t - GRACE_MS, activity([]), {}, quiet)).toMatchObject({ sleep: "idle", lastActive: t - GRACE_MS });
      // A frame after the last wake counts from the frame.
      expect(judge(t, 0, activity([]), {}, { used_at: t - 1000, holding: 0 })).toMatchObject({ sleep: null, lastActive: t - 1000 });
      expect(judge(t, 0, activity([]), {}, { used_at: t - GRACE_MS, holding: 0 }).sleep).toBe("idle");
    });

    it("stays up while a device from before is connected, and not for one that asks for its own wake", () => {
      expect(judge(t, 0, activity([]), {}, { used_at: null, holding: 1 })).toMatchObject({ sleep: null, lastActive: t });
      // The server counts every connected device; the relay knows which hold it.
      expect(judge(t, 0, activity([], 2), {}, quiet).sleep).toBe("idle");
    });

    it("keeps a turn working, and gives one waiting on you IDLE_MS", () => {
      expect(judge(t, 0, activity([turn({ last_event: secs(t - 60_000) })]), {}, quiet)).toMatchObject({ sleep: null, lastActive: t });
      const asking = activity([turn({ waiting_on_you: true })]);
      expect(judge(t, t - IDLE_MS + 1, asking, {}, quiet).sleep).toBeNull();
      expect(judge(t, t - IDLE_MS, asking, {}, quiet).sleep).toBe("waiting");
    });

    it("still sleeps a stuck turn at once", () => {
      const before = { s1: { cpu: null, workedAt: t - STUCK_MS } };
      expect(judge(t, t, activity([turn()]), before, { used_at: t, holding: 0 }).sleep).toBe("stuck");
    });
  });

  it("stays up for a stuck turn while a device is connected, or another turn works", () => {
    const before = { s1: { cpu: null, workedAt: t - STUCK_MS }, s2: { cpu: null, workedAt: t } };
    expect(judge(t, 0, activity([turn()], 1), before).sleep).toBeNull();
    expect(judge(t, 0, activity([turn(), turn({ session: "s2", last_event: secs(t) })]), before).sleep).toBeNull();
    expect(judge(t, 0, activity([turn(), turn({ session: "s2", waiting_on_you: true })]), before).sleep).toBe("stuck");
  });
});

describe("a machine's lifecycle", () => {
  it("starts from the image with the key, then sleeps with a snapshot and no session", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      expect(await life.wake()).toBe("running");
      expect(box.starts).toHaveLength(1);
      const start = box.starts[0]!;
      expect(start.image).toBe(box.images[IMAGE]);
      expect(start.instance).toEqual(SIZES.standard.instance);
      expect(start.enableInternet).toBe(true);
      expect(start.env?.["ARAKUN_CLOUD_IDENTITY"]).toBe(m.identity);
      expect(box.timeouts).toEqual([BACKSTOP_MS]);
      // The first start is checked on soon, then at the usual check once
      // the server answers.
      expect(await storage.getAlarm()).toBeLessThanOrEqual(Date.now() + FIRST_START_CHECK_MS);
      await life.check();
      expect(await storage.getAlarm()).toBeGreaterThan(Date.now() + CHECK_MS - 5_000);
      expect(await cloudSessions(m.label)).toBe(1);

      // Waking a running machine starts nothing.
      expect(await life.wake()).toBe("running");
      expect(box.starts).toHaveLength(1);

      await life.sleep("idle");
      expect(box.running).toBe(false);
      expect(box.snapshots).toBe(1);
      // The sign-in goes before the snapshot.
      const rm = box.execs.findIndex((e) => e.cmd[0] === "rm");
      expect(box.execs[rm]!.cmd).toEqual(["rm", "-f", `${SERVER_DIR}/account.json`]);
      expect(await cloudSessions(m.label)).toBe(0);
      expect(await storage.getAlarm()).toBeNull();
      expect(await life.state()).toMatchObject({ running: false, snapshot: true });
    });
  });

  it("times each start: from the image or a snapshot, until the container is up and the server dials", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      expect((await life.state())!.last_start).toBeNull();
      await life.wake();
      const first = (await life.state())!.last_start!;
      expect(first).toMatchObject({ restored: false, dialed_ms: null });
      expect(first.up_ms).toBeGreaterThanOrEqual(0);
      expect(first.at).toBeLessThanOrEqual(Date.now());

      await life.dialed();
      const dialed = (await life.state())!.last_start!;
      expect(dialed.dialed_ms).toBeGreaterThanOrEqual(dialed.up_ms!);
      // The server dials again after every lost connection: the first counts.
      await new Promise((r) => setTimeout(r, 5));
      await life.dialed();
      expect((await life.state())!.last_start).toEqual(dialed);

      await life.sleep("idle");
      expect((await life.state())!.last_start).toEqual(dialed);
      await life.wake();
      expect((await life.state())!.last_start).toMatchObject({ restored: true, dialed_ms: null });
    });
  });

  it("keeps the server's dial when it comes before the container answered", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      await life.sleep("idle");
      // The server dials while the start still waits on its first command.
      box.onFirstCommand = () => life.dialed();
      await life.wake();
      const start = (await life.state())!.last_start!;
      expect(start.restored).toBe(true);
      expect(start.dialed_ms).not.toBeNull();
      expect(start.up_ms).not.toBeNull();
    });
  });

  it("starts again from the snapshot when a wake comes during a sleep", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    let release!: () => void;
    const held = new Promise<void>((r) => (release = r));
    const snapshot = box.snapshotContainer.bind(box);
    box.snapshotContainer = async (options) => {
      await held;
      return snapshot(options);
    };
    await withLife(m, box, async (life) => {
      await life.wake();
      const first = life.sleep("idle");
      const second = life.sleep("owner stop");
      const woke = life.wake();
      await new Promise((r) => setTimeout(r, 10));
      release();
      await Promise.all([first, second]);
      expect(await woke).toBe("running");
      expect(box.snapshots).toBe(1);
      expect(box.starts).toHaveLength(2);
      expect(box.starts[1]!.containerSnapshot).toEqual({ id: "snap-1" });
      expect(box.starts.map((s) => s.entrypoint)).toEqual([startCommand(false, false), startCommand(false, false)]);
      expect(startCommand(false, false).at(-1)).toMatch(/git-fetch-with-cli = true.*; exec \/opt\/arakun\/bin\/entrypoint\.sh$/s);
      expect(box.running).toBe(true);
    });
  });

  it("wakes from its snapshot, without the key", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      await life.sleep("idle");
      expect(await life.wake()).toBe("running");
      const start = box.starts[1]!;
      expect(start.containerSnapshot).toEqual({ id: "snap-1" });
      expect(start.image).toBeUndefined();
      expect(start.env?.["ARAKUN_CLOUD_IDENTITY"]).toBeUndefined();
      expect(start.env?.["ARAKUN_CLOUD_SESSION"]).toMatch(/^[A-Za-z0-9_-]{43}$/);
    });
  });

  it("starts from the image when the snapshot does not restore, or is of another image", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      await life.sleep("idle");
      box.failNextStart = true;
      expect(await life.wake()).toBe("running");
      expect(box.starts[1]!.containerSnapshot).toEqual({ id: "snap-1" });
      expect(box.starts[2]!.image).toBe(box.images[IMAGE]);
      expect(box.starts[2]!.env?.["ARAKUN_CLOUD_IDENTITY"]).toBe(m.identity);

      await life.sleep("idle");
      box.images = { [IMAGE]: "registry.test/server@sha256:two" };
      await life.wake();
      expect(box.starts[3]!.image).toBe("registry.test/server@sha256:two");
    });
  });

  it("hands github.com to the GitHub handler before every start, a failed restore's too", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    const labels: string[] = [];
    const git: GitHandler = (label) => {
      labels.push(label);
      return { label } as unknown as Fetcher;
    };
    await withLife(
      m,
      box,
      async (life) => {
        await life.wake();
        await life.sleep("idle");
        box.failNextStart = true;
        await life.wake();
      },
      git,
    );
    // The first start, the restore that failed, and the start from the image after it.
    expect(box.intercepts.map((i) => [i.host, i.startsBefore])).toEqual([
      ["github.com", 0],
      ["api.github.com", 0],
      ["github.com", 1],
      ["api.github.com", 1],
      ["github.com", 2],
      ["api.github.com", 2],
    ]);
    expect(labels).toEqual([m.label, m.label, m.label]);
  });

  it("leaves github.com alone without a handler", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, (life) => life.wake());
    expect(box.starts).toHaveLength(1);
    expect(box.intercepts).toEqual([]);
  });

  it("starts once for wakes that come together", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      expect(await Promise.all([life.wake(), life.wake(), life.wake()])).toEqual(["running", "running", "running"]);
      expect(box.starts).toHaveLength(1);
    });
  });

  it("does not start for an account that lost the flag", async () => {
    const me = await owner();
    const box = new FakeBox();
    await call("DELETE", `/admin/users/${me.account_id}/flags/${CLOUD_FLAG}`, ADMIN);
    await withLife(await machineOf(me), box, async (life) => {
      expect(await life.wake()).toBe("not_allowed");
      expect(box.starts).toHaveLength(0);
    });
  });

  it("renews the timeout while a turn runs, and sleeps once idle", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      // Idle for longer than IDLE_MS, but an agent is busy.
      await storage.put("last_active", Date.now() - IDLE_MS - 1000);
      box.status = statusText(0, 1, 0);
      await life.check();
      expect(box.running).toBe(true);
      expect(box.timeouts).toEqual([BACKSTOP_MS, BACKSTOP_MS]);
      expect(await storage.get<number>("last_active")).toBeGreaterThan(Date.now() - 5_000);
      const status = box.execs.find((e) => e.cmd[1] === "status")!;
      expect(status.options).toMatchObject({ user: "arakun", env: { ARAKUN_SERVER_DIR: SERVER_DIR } });

      // The turn ended long ago, and nobody is connected.
      await storage.put("last_active", Date.now() - IDLE_MS - 1000);
      box.status = statusText(0, 0, 0);
      await life.check();
      expect(box.running).toBe(false);
      expect(box.snapshots).toBe(1);
    });
  });

  it("sleeps GRACE_MS after the relay last passed a frame, not while a frame just passed", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    const relay = env.RELAY.get(env.RELAY.idFromName(m.label));
    const passed = (ago: number) =>
      runInDurableObject(relay, async (instance, state) => {
        await state.storage.put("used_at", Date.now() - ago);
        // As an object that left memory: it reads storage again.
        (instance as unknown as { used: unknown }).used = null;
      });
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      box.statusJson = JSON.stringify({ devices_connected: 3, turns: [] });
      await storage.put("last_active", Date.now() - IDLE_MS);
    });
    await passed(GRACE_MS - 30_000);
    await withLife(m, box, async (life, storage) => {
      await life.check();
      expect(box.running).toBe(true);
      expect(await storage.get<number>("last_active")).toBeGreaterThan(Date.now() - GRACE_MS);
      // The alarm comes every minute now.
      expect(await storage.getAlarm()).toBeLessThanOrEqual(Date.now() + CHECK_MS);
      await storage.put("last_active", Date.now() - GRACE_MS);
    });
    await passed(GRACE_MS);
    await withLife(m, box, async (life) => {
      await life.check();
      expect(box.running).toBe(false);
      expect(box.destroyed).toEqual(["idle"]);
    });
  });

  it("sleeps a machine whose turn looks stuck, and tells the owner", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      box.statusJson = JSON.stringify({ devices_connected: 0, turns: [turn({ cpu_seconds: 5 })] });
      await life.check();
      expect(box.running).toBe(true);
      expect(await storage.get("turns")).toMatchObject({ s1: { cpu: 5 } });
      // The text is not asked for once the JSON answers.
      expect(box.execs.filter((e) => e.cmd.join(" ") === "/usr/local/bin/arakun-server status")).toHaveLength(0);

      await storage.put("turns", { s1: { cpu: 5, workedAt: Date.now() - STUCK_MS } });
      await life.check();
      expect(box.running).toBe(false);
      expect(box.snapshots).toBe(1);
      expect(box.destroyed).toEqual(["stuck"]);
      expect(await storage.get("turns")).toBeUndefined();
      expect(await noticesOf(me.account_id)).toEqual([asleepText("stuck", true, "Cloud")]);
    });
  });

  it("sleeps a machine that waited on you for the idle time, and tells the owner", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      box.statusJson = JSON.stringify({ devices_connected: 0, turns: [turn({ waiting_on_you: true })] });
      // The old count calls a turn that asks busy; the JSON does not.
      box.status = statusText(0, 1, 0);
      await storage.put("last_active", Date.now() - IDLE_MS);
      await life.check();
      expect(box.running).toBe(false);
      expect(await noticesOf(me.account_id)).toEqual([asleepText("waiting", true, "Cloud")]);
    });
  });

  it("does not say the files are saved when the snapshot failed", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      box.modelRemoval = 1;
      box.statusJson = JSON.stringify({ devices_connected: 0, turns: [turn({ cpu_seconds: 5 })] });
      await storage.put("turns", { s1: { cpu: 5, workedAt: Date.now() - STUCK_MS } });
      await life.check();
      expect(box.running).toBe(false);
      expect(box.snapshots).toBe(0);
      expect(await noticesOf(me.account_id)).toEqual([asleepText("stuck", false, "Cloud")]);
      expect(asleepText("stuck", false, "Cloud")).not.toContain("are saved");
      expect(asleepText("waiting", true, "Cloud 2")).toMatch(/^Cloud 2 went to sleep after a session waited/);
    });
  });

  it("keeps the turns' clocks through a failed status read", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      const turns = { s1: { cpu: 5, workedAt: Date.now() - STUCK_MS / 2 } };
      await storage.put("turns", turns);
      box.status = null;
      await life.check();
      expect(box.running).toBe(true);
      expect(await storage.get("turns")).toEqual(turns);
    });
  });

  it("stays up through a quiet check before the idle time", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.status = null;
      await life.check();
      expect(box.running).toBe(true);
    });
  });

  it("sleeps at the next check once the account is blocked", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      box.status = statusText(1, 1, 1);
      await storage.put("turns", { s1: { cpu: 5, workedAt: Date.now() } });
      await call("PUT", `/admin/users/${me.account_id}/block`, ADMIN);
      await life.check();
      expect(box.running).toBe(false);
      // Every way to sleep forgets the turns, so a wake starts their clocks anew.
      expect(await storage.get("turns")).toBeUndefined();
    });
  });

  it("ends the session of a container that stopped by itself", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      box.running = false;
      await life.check();
      expect(await cloudSessions(m.label)).toBe(0);
    });
  });

  it("stops a container that never came up, and ends its session", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    box.failNextStart = true;
    await withLife(m, box, async (life) => {
      await expect(life.wake()).rejects.toThrow("snapshot not found");
      expect(box.running).toBe(false);
      expect(await cloudSessions(m.label)).toBe(0);
      expect(await life.wake()).toBe("running");
    });
  });

  it("says a start failed when the container never came up, and the next start forgets it", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    box.failNextStart = true;
    await withLife(m, box, async (life) => {
      await expect(life.wake("owner")).rejects.toThrow("snapshot not found");
      expect((await life.state())!.start_failed).toMatchObject({ step: "start", reason: "not_up" });
      expect(await life.wake("owner")).toBe("running");
      expect((await life.state())!.start_failed).toBeNull();
    });
  });

  it("says a start the owner asked for was refused", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    box.images = {};
    await withLife(m, box, async (life) => {
      expect(await life.wake("owner")).toBe("no_container");
      expect((await life.state())!.start_failed).toMatchObject({ step: "start", reason: "no_container" });
    });
  });

  it("checks soon after a first start, and says the start failed when the container stopped in the install", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    // No server yet: the install runs before it.
    box.status = null;
    await withLife(m, box, async (life, storage) => {
      expect(await life.wake("owner")).toBe("running");
      expect(await storage.getAlarm()).toBeLessThanOrEqual(Date.now() + FIRST_START_CHECK_MS);
      await life.check();
      expect(await storage.getAlarm()).toBeLessThanOrEqual(Date.now() + FIRST_START_CHECK_MS);
      expect((await life.state())!.start_failed).toBeNull();
      box.running = false;
      await life.check();
      expect((await life.state())!.start_failed).toMatchObject({ step: "install", reason: "exited" });
    });
  });

  it("reads the install's result once the server answers after a first start, not the update's interim status", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    box.status = null;
    await withLife(m, box, async (life, storage) => {
      await life.wake("owner");
      // Until its result is read, the app keeps the install step open.
      expect((await life.state())!.installing).toBe(true);
      // What machine/update writes while it still runs.
      box.update = JSON.stringify({ server: null, error: "the update did not finish in time" });
      await life.check();
      expect((await life.state())!.update_error).toBeNull();
      box.status = statusText(0, 0, 0);
      box.update = JSON.stringify({ server: "v0.41.2", error: "could not install @agentclientprotocol/codex-acp@2.6.0; started what the disk has" });
      await life.check();
      expect((await life.state())!.update_error).toBe("could not install @agentclientprotocol/codex-acp@2.6.0; started what the disk has");
      // The install is over: back to the usual checks.
      expect(await storage.getAlarm()).toBeGreaterThan(Date.now() + CHECK_MS - 5_000);
      expect((await life.state())!.installing).toBe(false);
    });
  });

  it("forgets the update status of a disk it starts over from the image", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake("owner");
      box.update = JSON.stringify({ server: "v0.41.2", error: "could not install it" });
      await life.check();
      box.running = false;
      await life.check();
      box.update = null;
      await life.wake("owner");
      expect(await life.state()).toMatchObject({ update_error: null, server_version: null, start_failed: null });
    });
  });

  it("says no start failed on a machine that started", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      await life.check();
      expect(await life.state()).toMatchObject({ start_failed: null, installing: false });
    });
  });

  it("is not installing while asleep, or after a wake from its snapshot", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      await life.sleep("idle");
      expect((await life.state())!.installing).toBe(false);
      await life.wake();
      expect((await life.state())!.installing).toBe(false);
    });
  });

  it("forgets everything when removed", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.remove();
      expect(box.running).toBe(false);
      expect(box.destroyed).toEqual(["removed"]);
      expect(await life.record()).toBeNull();
      expect(await storage.getAlarm()).toBeNull();
      expect(await cloudSessions(m.label)).toBe(0);
    });
  });

  for (const snapshot of [false, true]) {
    const from = snapshot ? "its snapshot" : "the image";

    it(`ends a start from ${from} when removed while the container comes up`, async () => {
      const me = await owner();
      const m = await machineOf(me);
      const box = new FakeBox();
      await withLife(m, box, async (life, storage) => {
        if (snapshot) {
          await life.wake();
          await life.sleep("idle");
        }
        const before = box.starts.length;
        let removed: Promise<void> | undefined;
        box.onFirstCommand = async () => {
          removed = life.remove();
          await vi.waitFor(() => expect(box.running).toBe(false));
        };
        expect(await life.wake("owner")).toBe("no_machine");
        await removed;
        expect(box.starts.length).toBe(before + 1);
        expect(box.running).toBe(false);
        expect((await storage.list()).size).toBe(0);
        expect(await storage.getAlarm()).toBeNull();
        expect(await cloudSessions(m.label)).toBe(0);
      });
    });

    it(`starts no container from ${from} when removed just before`, async () => {
      const me = await owner();
      const m = await machineOf(me);
      const box = new FakeBox();
      await withLife(m, box, async (life, storage) => {
        if (snapshot) {
          await life.wake();
          await life.sleep("idle");
        }
        const before = box.starts.length;
        const images = box.images;
        let removed: Promise<void> | undefined;
        // The start reads the images once its checks are over.
        Object.defineProperty(box, "images", {
          get: () => {
            removed ??= life.remove();
            return images;
          },
        });
        expect(await life.wake("owner")).toBe("no_machine");
        await removed;
        expect(box.starts.length).toBe(before);
        expect(box.running).toBe(false);
        expect((await storage.list()).size).toBe(0);
        expect(await storage.getAlarm()).toBeNull();
        expect(await cloudSessions(m.label)).toBe(0);
      });
    });
  }
});

/// The machine's row in D1, which the daily disk check reads.
async function rowOf(m: MachineRecord): Promise<{ disk_at: number | null; disk_notice: number; disk_synced: number }> {
  const row = await env.DB.prepare("SELECT disk_at, disk_notice, disk_synced FROM cloud_machines WHERE label = ?")
    .bind(m.label)
    .first<{ disk_at: number | null; disk_notice: number; disk_synced: number }>();
  return row!;
}

async function register(m: MachineRecord): Promise<void> {
  await env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at) VALUES (?, ?, ?, ?)")
    .bind(m.label, m.githubId, m.name, Math.floor(Date.now() / 1000))
    .run();
}

const DAY_MS = 86_400_000;

describe("a machine's disk", () => {
  it("is timed from before the snapshot, and the row has the time", async () => {
    const me = await owner();
    const m = await machineOf(me);
    await register(m);
    await env.DB.prepare("UPDATE cloud_machines SET disk_notice = 1 WHERE label = ?").bind(m.label).run();
    const box = new FakeBox();
    let asked = 0;
    const snapshot = box.snapshotContainer.bind(box);
    box.snapshotContainer = async (options) => {
      asked = Date.now();
      return snapshot(options);
    };
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("idle");
      const snap = (await storage.get<{ at: number }>("snap"))!;
      expect(snap.at).toBeLessThanOrEqual(asked);
      expect(await life.diskAt()).toBe(snap.at);
      // A new snapshot starts the notices over.
      expect(await rowOf(m)).toEqual({ disk_at: Math.floor(snap.at / 1000), disk_notice: 0, disk_synced: 1 });
    });
  });

  it("starts its 30 days again at a wake, from before the restore", async () => {
    const me = await owner();
    const m = await machineOf(me);
    await register(m);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("idle");
      const old = Date.now() - 20 * DAY_MS;
      await storage.put("snap", { ...(await storage.get<object>("snap")), at: old });
      let started = 0;
      const start = box.start.bind(box);
      box.start = (options) => {
        started = Date.now();
        start(options);
      };
      const before = Date.now();
      expect(await life.wake()).toBe("running");
      const at = (await storage.get<{ at: number }>("snap"))!.at;
      expect(at).toBeGreaterThanOrEqual(before);
      expect(at).toBeLessThanOrEqual(started);
      expect((await rowOf(m)).disk_at).toBe(Math.floor(at / 1000));
    });
  });

  it("is not offered after its 30 days, and the next start is clean", async () => {
    const me = await owner();
    const m = await machineOf(me);
    await register(m);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("idle");
      // An hour inside the 30 days counts as gone, for a clock behind Cloudflare's.
      await storage.put("snap", { ...(await storage.get<object>("snap")), at: Date.now() - 30 * DAY_MS + 3_600_000 + 1000 });
      expect(await life.state()).toMatchObject({ running: false, snapshot: true, disk_gone: false });
      await storage.put("snap", { ...(await storage.get<object>("snap")), at: Date.now() - 30 * DAY_MS + 3_600_000 });
      expect(await life.state()).toMatchObject({ running: false, snapshot: false, disk_gone: true });
      expect(await life.wake()).toBe("running");
      expect(box.starts).toHaveLength(2);
      expect(box.starts[1]!.containerSnapshot).toBeUndefined();
      expect(box.starts[1]!.env?.["ARAKUN_CLOUD_IDENTITY"]).toBe(m.identity);
      expect(await storage.get("snap")).toBeUndefined();
      expect(await rowOf(m)).toMatchObject({ disk_at: null });
      await life.sleep("idle");
      expect(await life.state()).toMatchObject({ snapshot: true, disk_gone: false });
    });
  });

  it("is forgotten only once it is gone, and says so until the next start", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      expect(await life.forgetDisk()).toBeNull();
      expect(await life.state()).toMatchObject({ snapshot: false, disk_gone: false });
      await life.wake();
      await life.sleep("idle");
      const kept = (await storage.get<{ at: number }>("snap"))!.at;
      expect(await life.forgetDisk()).toBe(kept);
      await storage.put("snap", { ...(await storage.get<object>("snap")), at: Date.now() - 31 * DAY_MS });
      expect(await life.forgetDisk()).toBeNull();
      expect(await storage.get("snap")).toBeUndefined();
      expect(await life.diskAt()).toBeNull();
      expect(await life.state()).toMatchObject({ running: false, snapshot: false, disk_gone: true });
      expect(await life.wake()).toBe("running");
      expect(box.starts[1]!.image).toBe(box.images[IMAGE]);
      expect(await life.state()).toMatchObject({ running: true, disk_gone: false });
      await life.sleep("idle");
      expect(await life.state()).toMatchObject({ snapshot: true, disk_gone: false });
    });
  });

  it("leaves the row without a snapshot when one does not restore", async () => {
    const me = await owner();
    const m = await machineOf(me);
    await register(m);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      await life.sleep("idle");
      expect((await rowOf(m)).disk_at).not.toBeNull();
      box.failNextStart = true;
      expect(await life.wake()).toBe("running");
      expect(await rowOf(m)).toMatchObject({ disk_at: null, disk_synced: 1 });
    });
  });
});

/// The account's awake milliseconds in the month of now.
async function usedMs(accountId: number): Promise<number> {
  const month = new Date().toISOString().slice(0, 7);
  return (await env.DB.prepare("SELECT awake_ms FROM cloud_usage WHERE account_id = ? AND month = ?").bind(accountId, month).first<number>("awake_ms")) ?? 0;
}

async function noticesOf(accountId: number): Promise<string[]> {
  const rows = await env.DB.prepare("SELECT text FROM notices WHERE account_id = ?").bind(accountId).all<{ text: string }>();
  return rows.results.map((r) => r.text);
}

describe("the server a machine runs", () => {
  const updated = (fields: Record<string, unknown>) =>
    JSON.stringify({ server: "v0.41.2", claude_acp: "@agentclientprotocol/claude-agent-acp@0.102.0", codex_acp: "@agentclientprotocol/codex-acp@2.6.0", error: null, ...fields });

  it("is unknown until the machine says", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      expect(await life.state()).toMatchObject({ server_version: null, update_error: null });
    });
  });

  it("is what the update at start left, read before the snapshot and kept while it sleeps", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.update = updated({});
      await life.sleep("idle");
      expect(await life.state()).toMatchObject({ running: false, server_version: "v0.41.2", update_error: null });
      // Read as root, from the file the update writes.
      expect(box.execs.find((e) => e.cmd[0] === "cat")!.options?.user).toBeUndefined();
    });
  });

  it("is the version in use, not the one staged for the next start", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.update = updated({ next: { server: "v0.42.0", claude_acp: null, codex_acp: "@agentclientprotocol/codex-acp@2.7.0" } });
      await life.check();
      expect(await life.state()).toMatchObject({ server_version: "v0.41.2", update_error: null });
    });
  });

  it("says why the update failed, at the next check", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.update = updated({ server: "v0.41.1", error: "could not download arakun-server v0.41.2; started v0.41.1" });
      await life.check();
      expect(await life.state()).toMatchObject({ running: true, server_version: "v0.41.1", update_error: "could not download arakun-server v0.41.2; started v0.41.1" });
    });
  });

  it("keeps what it knew when the file is missing or does not read as one", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.update = updated({});
      await life.check();
      for (const bad of [null, "not json", updated({ server: "v1.2.3\nsomething" }), updated({ error: 7 })]) {
        box.update = bad;
        await life.check();
        expect(await life.state(), String(bad)).toMatchObject({ server_version: "v0.41.2", update_error: null });
      }
    });
  });

  it("cuts a long error and keeps only what can be printed", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.update = updated({ error: "bad\u001b[31m " + "x".repeat(1000) });
      await life.check();
      const error = (await life.state())!.update_error!;
      expect(error.startsWith("bad[31m x")).toBe(true);
      expect(error.length).toBe(300);
    });
  });
});

describe("a machine's clock", () => {
  it("runs while it is awake, into the month and the task, and stops after the snapshot", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      expect(await storage.get<number>("metered_at")).toBeGreaterThan(Date.now() - 5_000);
      // As though it started a minute ago.
      await storage.put("metered_at", Date.now() - 60_000);
      box.status = statusText(1, 1, 0);
      await life.check();
      expect(await usedMs(me.account_id)).toBeGreaterThanOrEqual(60_000);
      expect(await storage.get<number>("task_ms")).toBeGreaterThanOrEqual(60_000);

      await storage.put("metered_at", Date.now() - 30_000);
      await life.sleep("idle");
      expect(await usedMs(me.account_id)).toBeGreaterThanOrEqual(90_000);
      expect(await usedMs(me.account_id)).toBeLessThan(100_000);
      expect(await storage.get("metered_at")).toBeUndefined();
      expect(await life.state()).toMatchObject({ running: false, stopped: null });
      expect((await life.state())!.task_ms).toBeGreaterThanOrEqual(90_000);

      // Asleep, nothing is counted.
      const before = await usedMs(me.account_id);
      await life.check();
      expect(await usedMs(me.account_id)).toBe(before);
    });
  });

  it("counts a container that stopped by itself only to its last check", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      await storage.put("metered_at", Date.now() - 60_000);
      box.running = false;
      await life.check();
      expect(await usedMs(me.account_id)).toBe(0);
      expect(await storage.get("metered_at")).toBeUndefined();
    });
  });

  it("sets the alarm for a limit that comes before the next check", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudTaskMinutes: 1 } }));
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      expect(await storage.getAlarm()).toBeLessThanOrEqual(Date.now() + 60_000);
    });
  });

  it("stops at the task cap, says why, and wakes again only for its owner", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudTaskMinutes: 1 } }));
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      await storage.put("metered_at", Date.now() - 61_000);
      // Busy, and a phone follows along: the cap stops it all the same.
      box.status = statusText(1, 1, 1);
      await life.check();
      expect(box.running).toBe(false);
      expect(box.snapshots).toBe(1);
      expect(box.destroyed).toEqual(["task_cap"]);
      expect(await life.state()).toMatchObject({ running: false, stopped: "task_cap" });
      expect(await noticesOf(me.account_id)).toEqual(["Cloud stopped after 1 minute, the most one task may run. Wake it to go on."]);

      // The phone knocks again: no new task.
      expect(await life.wake()).toBe("task_cap");
      expect(box.starts).toHaveLength(1);
      // The owner asks: a new task, its clock at zero.
      expect(await life.wake("owner")).toBe("running");
      expect(box.starts).toHaveLength(2);
      expect(await storage.get<number>("task_ms")).toBe(0);
      expect(await life.state()).toMatchObject({ running: true, stopped: null });
    });
  });

  it("stops at the end of the allowance and stays down for the month", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudMinutes: 1 } }));
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      await storage.put("metered_at", Date.now() - 61_000);
      box.status = statusText(1, 1, 1);
      await life.check();
      expect(box.running).toBe(false);
      expect(await life.state()).toMatchObject({ stopped: "allowance_used" });
      expect((await noticesOf(me.account_id))[0]).toMatch(/^This account used its 1 minute of cloud time for this month\. Cloud environments can run again on \d{4}-\d\d-01\.$/);
      expect(await life.wake("owner")).toBe("allowance_used");
      expect(await life.wake()).toBe("allowance_used");
      expect(box.starts).toHaveLength(1);

      // More hours on the plan, and it runs again.
      await env.CONFIG.put("plans", JSON.stringify({ free: { cloudMinutes: 60 } }));
      expect(await life.wake()).toBe("running");
    });
  });

  it("tells the owner once when the allowance stops several machines", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudMinutes: 1 } }));
    // Both awake at once, then both meet the end of the month's minute.
    const machines = [
      { m: await machineOf(me, "Cloud"), box: new FakeBox() },
      { m: await machineOf(me, "Cloud 2"), box: new FakeBox() },
    ];
    for (const { m, box } of machines) await withLife(m, box, async (life) => expect(await life.wake()).toBe("running"));
    for (const { m, box } of machines) {
      await withLife(m, box, async (life, storage) => {
        await storage.put("metered_at", Date.now() - 61_000);
        box.status = statusText(1, 1, 1);
        await life.check();
        expect(box.running).toBe(false);
      });
    }
    const notices = await noticesOf(me.account_id);
    expect(notices).toHaveLength(1);
    expect(notices[0]).toMatch(/^This account used its 1 minute of cloud time/);
  });

  it("names the machine in a stop at its task cap", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudTaskMinutes: 1 } }));
    const box = new FakeBox();
    await withLife(await machineOf(me, "Cloud 3"), box, async (life, storage) => {
      await life.wake();
      await storage.put("metered_at", Date.now() - 61_000);
      box.status = statusText(1, 1, 1);
      await life.check();
      expect(await noticesOf(me.account_id)).toEqual(["Cloud 3 stopped after 1 minute, the most one task may run. Wake it to go on."]);
      expect(await life.limitText("task_cap")).toMatch(/^Cloud 3 stopped/);
    });
  });

  it("counts a device's starts on the account's rate limit, but not a knock on a running machine", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      expect(await life.wake()).toBe("running");
      // A running machine starts nothing, so knocks are free.
      for (let i = 0; i < 20; i++) expect(await life.wake()).toBe("running");
      // Stopped and knocked again and again: each is a start.
      let last: string = "running";
      for (let i = 0; i < 40 && last === "running"; i++) {
        box.running = false;
        last = await life.wake();
      }
      expect(last).toBe("too_often");
      // Linear's delegator hears what to do in Linear.
      expect(workRefusal("too_often")).toMatch(/^The cloud environment was started too often this minute.*Delegate the issue again in a minute\.$/);
      expect(workRefusal("allowance_used")).toBeNull();
      // The owner's wake is counted at its route, not here.
      expect(await life.wake("owner")).toBe("running");
    });
  });

  it("stops at the next check when the operator stops everyone, without a notice", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life) => {
      await life.wake();
      box.status = statusText(1, 1, 1);
      await env.CONFIG.put(STOP_ALL_KEY, "true");
      await life.check();
      expect(box.running).toBe(false);
      expect(box.destroyed).toEqual(["stopped_all"]);
      expect(await noticesOf(me.account_id)).toEqual([]);
      expect(await life.wake("owner")).toBe("stopped_all");
      await env.CONFIG.delete(STOP_ALL_KEY);
      expect(await life.state()).toMatchObject({ stopped: null });
      expect(await life.wake()).toBe("running");
    });
  });
});

describe("the cloud usage route", () => {
  it("answers this month's time and limits", async () => {
    const me = await owner();
    await env.DB.prepare("INSERT INTO cloud_usage (account_id, month, awake_ms) VALUES (?, ?, ?)")
      .bind(me.account_id, new Date().toISOString().slice(0, 7), 3_600_000)
      .run();
    const res = await call("GET", "/cloud/usage", as(me.session));
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({
      month: new Date().toISOString().slice(0, 7),
      used_ms: 3_600_000,
      allowance_ms: 20 * 3_600_000,
      left_ms: 19 * 3_600_000,
      task_cap_ms: 2 * 3_600_000,
      max_machines: 3,
      stopped: null,
      message: null,
    });
  });

  it("needs the cloud flag", async () => {
    const me = await owner(false);
    expect((await call("GET", "/cloud/usage", as(me.session))).status).toBe(403);
  });
});

describe("the operator's switches", () => {
  it("stop one account's cloud machines, say why on a wake, and lift", async () => {
    const me = await owner();
    const made = (await (await post("/cloud/machines", me.session)).json()) as { label: string };
    const hold = await call("PUT", `/admin/users/${me.account_id}/cloud/stop`, { ...ADMIN, "Content-Type": "application/json" }, JSON.stringify({ reason: "abuse report 12" }));
    expect(hold.status).toBe(200);
    expect(await hold.json()).toEqual({ machines: 1 });

    const woke = await post(`/cloud/machines/${made.label}/wake`, me.session);
    expect(woke.status).toBe(403);
    expect(await woke.json()).toEqual({ error: "The operator stopped this account's cloud environments: abuse report 12", limit: "held" });
    expect(await (await call("GET", "/cloud/usage", as(me.session))).json()).toMatchObject({ stopped: "held" });
    expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ stopped: "held" }]);

    const held = (await (await call("GET", `/admin/users/${me.account_id}`, ADMIN)).json()) as { cloud_hold: { reason: string | null; held_at: number } | null };
    expect(held.cloud_hold).toMatchObject({ reason: "abuse report 12" });
    expect(held.cloud_hold!.held_at).toBeGreaterThan(0);

    expect((await call("DELETE", `/admin/users/${me.account_id}/cloud/stop`, ADMIN)).status).toBe(204);
    expect((await call("DELETE", `/admin/users/${me.account_id}/cloud/stop`, ADMIN)).status).toBe(404);
    expect(await (await call("GET", `/admin/users/${me.account_id}`, ADMIN)).json()).toMatchObject({ cloud_hold: null });
    // No container in the tests: past the hold, the wake gets as far as that.
    expect((await post(`/cloud/machines/${made.label}/wake`, me.session)).status).toBe(503);
    const log = await env.DB.prepare("SELECT action FROM admin_log WHERE account_id = ? ORDER BY id").bind(me.account_id).all<{ action: string }>();
    expect(log.results.map((r) => r.action)).toEqual(expect.arrayContaining(["cloud.hold", "cloud.release"]));
  });

  it("stop every cloud machine at once, and lift", async () => {
    const a = await owner();
    const b = await owner();
    const made = (await (await post("/cloud/machines", a.session)).json()) as { label: string };
    await post("/cloud/machines", b.session);
    const stop = await call("PUT", "/admin/cloud/stop", { ...ADMIN, "Content-Type": "application/json" }, JSON.stringify({ reason: "a provider outage" }));
    expect(stop.status).toBe(200);
    expect(await stop.json()).toEqual({ machines: 2 });
    expect(await env.CONFIG.get(STOP_ALL_KEY)).toBe("a provider outage");
    expect(await (await call("GET", "/admin/cloud/stop", ADMIN)).json()).toEqual({ stopped: true, reason: "a provider outage" });

    const woke = await post(`/cloud/machines/${made.label}/wake`, a.session);
    expect(woke.status).toBe(403);
    expect(await woke.json()).toEqual({ error: "Cloud environments are stopped for now: a provider outage", limit: "stopped_all" });
    expect(await (await call("GET", "/admin/cloud/machines", ADMIN)).json()).toMatchObject([{ stopped: "stopped_all" }, { stopped: "stopped_all" }]);

    expect((await call("DELETE", "/admin/cloud/stop", ADMIN)).status).toBe(204);
    expect(await env.CONFIG.get(STOP_ALL_KEY)).toBeNull();
    expect(await (await call("GET", "/admin/cloud/stop", ADMIN)).json()).toEqual({ stopped: false, reason: null });
    const log = await env.DB.prepare("SELECT action FROM admin_log WHERE action LIKE 'cloud.%' ORDER BY id").all<{ action: string }>();
    expect(log.results.map((r) => r.action)).toEqual(["cloud.stop_all", "cloud.resume_all"]);
    // Stopped with no reason: still stopped, and no reason to show.
    await call("PUT", "/admin/cloud/stop", ADMIN);
    expect(await (await call("GET", "/admin/cloud/stop", ADMIN)).json()).toEqual({ stopped: true, reason: null });
    await call("DELETE", "/admin/cloud/stop", ADMIN);
  });

  it("need the admin secret, and an account that exists", async () => {
    expect((await call("PUT", "/admin/cloud/stop")).status).toBe(401);
    expect((await call("GET", "/admin/cloud/stop")).status).toBe(401);
    expect((await call("PUT", "/admin/users/999999/cloud/stop", ADMIN)).status).toBe(404);
    expect((await call("PUT", "/admin/users/abc/cloud/stop", ADMIN)).status).toBe(400);
  });
});

function put(path: string, session: string, body: unknown): Promise<Response> {
  return call("PUT", path, { ...as(session), "Content-Type": "application/json" }, JSON.stringify(body));
}

const KEY = "sk-ant-api03-not-a-real-key";

describe("the model credentials in a request", () => {
  it("become the variables each provider's agent reads", () => {
    expect(parseModel("anthropic", { api_key: KEY })).toEqual({ env: { ANTHROPIC_API_KEY: KEY } });
    expect(parseModel("openai", { api_key: "sk-proj-12345678" })).toEqual({ env: { OPENAI_API_KEY: "sk-proj-12345678" } });
    expect(parseModel("bedrock", { region: "us-east-1", api_key: "bedrock-key-1" })).toEqual({
      env: { CLAUDE_CODE_USE_BEDROCK: "1", AWS_REGION: "us-east-1", AWS_BEARER_TOKEN_BEDROCK: "bedrock-key-1" },
    });
    expect(parseModel("bedrock", { region: "eu-west-1", access_key_id: "AKIAEXAMPLE0", secret_access_key: "secret/Key+1", session_token: "token123" })).toEqual({
      env: {
        CLAUDE_CODE_USE_BEDROCK: "1",
        AWS_REGION: "eu-west-1",
        AWS_ACCESS_KEY_ID: "AKIAEXAMPLE0",
        AWS_SECRET_ACCESS_KEY: "secret/Key+1",
        AWS_SESSION_TOKEN: "token123",
      },
    });
  });

  it("put a Google credentials file on one line, next to where it will be", () => {
    const file = '{\n  "type": "service_account",\n  "private_key": "-----BEGIN\\nEND-----\\n"\n}';
    const model = parseModel("vertex", { region: "us-east5", project_id: "my-project", credentials: file });
    expect(model).toEqual({
      env: { CLAUDE_CODE_USE_VERTEX: "1", CLOUD_ML_REGION: "us-east5", ANTHROPIC_VERTEX_PROJECT_ID: "my-project", GOOGLE_APPLICATION_CREDENTIALS: VERTEX_FILE },
      file: '{"type":"service_account","private_key":"-----BEGIN\\nEND-----\\n"}',
    });
    // The object form reads the same.
    expect(parseModel("vertex", { region: "us-east5", project_id: "my-project", credentials: JSON.parse(file) })).toEqual(model);
  });

  it("are refused when a value could not be one line of the variables file", () => {
    for (const bad of [undefined, 7, "", "short", "has space in it", "line\nANTHROPIC_BASE_URL=https://evil.example", "x".repeat(4097)]) {
      expect(typeof parseModel("anthropic", { api_key: bad })).toBe("string");
    }
    expect(typeof parseModel("anthropic", null)).toBe("string");
    expect(typeof parseModel("bedrock", { region: "us-east-1" })).toBe("string");
    expect(typeof parseModel("bedrock", { region: "US EAST", api_key: "bedrock-key-1" })).toBe("string");
    expect(typeof parseModel("bedrock", { region: "us-east-1", api_key: "bedrock-key-1", access_key_id: "AKIAEXAMPLE0" })).toBe("string");
    expect(typeof parseModel("vertex", { region: "us-east5", project_id: "my-project", credentials: "not json" })).toBe("string");
    expect(typeof parseModel("vertex", { region: "us-east5", project_id: "my-project", credentials: [] })).toBe("string");
    expect(typeof parseModel("vertex", { region: "us-east5", project_id: "My Project", credentials: { type: "service_account" } })).toBe("string");
  });

  it("open only for the machine and provider they were sealed for", async () => {
    const sealed = await seal(env, "a".repeat(16), "anthropic", { env: { ANTHROPIC_API_KEY: KEY } });
    expect(sealed).not.toContain(KEY);
    expect(await open(env, "a".repeat(16), "anthropic", sealed)).toEqual({ env: { ANTHROPIC_API_KEY: KEY } });
    expect(await open(env, "b".repeat(16), "anthropic", sealed)).toBeNull();
    expect(await open(env, "a".repeat(16), "openai", sealed)).toBeNull();
    expect(await open({ ...env, CLOUD_MODEL_KEY: "C".repeat(42) + "A" }, "a".repeat(16), "anthropic", sealed)).toBeNull();
    expect(await open(env, "a".repeat(16), "anthropic", sealed.slice(0, -2) + "AA")).toBeNull();
  });
});

describe("the model credential routes", () => {
  it("keep a key and say only which provider has one", async () => {
    const me = await owner();
    const made = (await (await post("/cloud/machines", me.session)).json()) as { label: string };
    const base = `/cloud/machines/${made.label}/model`;
    expect(await (await call("GET", base, as(me.session))).json()).toEqual([]);

    const set = await put(`${base}/anthropic`, me.session, { api_key: KEY });
    expect(set.status).toBe(200);
    const text = await set.text();
    expect(text).not.toContain(KEY);
    expect(JSON.parse(text)).toMatchObject({ model: [{ provider: "anthropic" }], applied: true });
    const listed = await (await call("GET", base, as(me.session))).text();
    expect(listed).not.toContain(KEY);
    expect(JSON.parse(listed)).toMatchObject([{ provider: "anthropic" }]);

    // Another way to run Claude Code takes the place of the first; OpenAI's key stands next to it.
    expect((await put(`${base}/openai`, me.session, { api_key: "sk-proj-12345678" })).status).toBe(200);
    const bedrock = (await (await put(`${base}/bedrock`, me.session, { region: "us-east-1", api_key: "bedrock-key-1" })).json()) as { model: { provider: string }[] };
    expect(bedrock.model.map((m) => m.provider)).toEqual(["bedrock", "openai"]);

    const cleared = (await (await call("DELETE", `${base}/bedrock`, as(me.session))).json()) as { model: { provider: string }[] };
    expect(cleared.model.map((m) => m.provider)).toEqual(["openai"]);
  });

  it("refuse a bad key, an unknown provider and another account", async () => {
    const me = await owner();
    const made = (await (await post("/cloud/machines", me.session)).json()) as { label: string };
    const base = `/cloud/machines/${made.label}/model`;
    expect((await put(`${base}/anthropic`, me.session, { api_key: "has space" })).status).toBe(400);
    expect((await put(`${base}/anthropic`, me.session, [])).status).toBe(400);
    expect((await put(`${base}/mistral`, me.session, { api_key: KEY })).status).toBe(404);
    expect((await put(base, me.session, { api_key: KEY })).status).toBe(404);
    expect((await call("GET", `/cloud/machines/${made.label}/wake/anthropic`, as(me.session))).status).toBe(404);
    const other = await owner();
    expect((await put(`${base}/anthropic`, other.session, { api_key: KEY })).status).toBe(404);
    expect((await call("GET", base, as(other.session))).status).toBe(404);
    expect((await call("GET", base)).status).toBe(401);
    expect(await (await call("GET", base, as(me.session))).json()).toEqual([]);
  });
});

describe("a machine's model credentials", () => {
  it("are stored sealed and go in with every start", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      expect(await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } })).toMatchObject({ applied: true });
      expect(JSON.stringify(await storage.get("model"))).not.toContain(KEY);
      // Nothing runs yet, so nothing was written into a container.
      expect(box.execs).toHaveLength(0);

      await life.wake();
      expect(box.starts[0]!.env?.[MODEL_VAR]).toBe(`ANTHROPIC_API_KEY=${KEY}`);
      expect(box.starts[0]!.env?.[VERTEX_VAR]).toBeUndefined();
      await life.sleep("idle");
      await life.wake();
      expect(box.starts[1]!.containerSnapshot).toBeDefined();
      expect(box.starts[1]!.env?.[MODEL_VAR]).toBe(`ANTHROPIC_API_KEY=${KEY}`);
    });
  });

  it("reach a running machine when they change, and leave it when removed", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      expect(box.starts[0]!.env?.[MODEL_VAR]).toBeUndefined();
      const file = '{"type":"service_account"}';
      const vertex = parseModel("vertex", { region: "global", project_id: "my-project", credentials: file });
      if (typeof vertex === "string") throw new Error(vertex);
      expect(await life.setModel("vertex", vertex)).toMatchObject({ applied: true });
      const wrote = box.execs.at(-1)!;
      expect(wrote.cmd).toEqual([MODEL_ENV]);
      expect(wrote.options?.user).toBeUndefined();
      expect(wrote.options?.env?.[MODEL_VAR]).toContain(`GOOGLE_APPLICATION_CREDENTIALS=${VERTEX_FILE}`);
      expect(wrote.options?.env?.[VERTEX_VAR]).toBe(file);

      expect(await life.clearModel("vertex")).toEqual({ model: [], applied: true });
      const cleared = box.execs.at(-1)!;
      expect(cleared.cmd).toEqual([MODEL_ENV]);
      // With neither variable, model-env removes both files.
      expect(cleared.options?.env).toEqual({});
    });
  });

  it("are removed before the snapshot", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    const order: string[] = [];
    const snapshot = box.snapshotContainer.bind(box);
    box.snapshotContainer = async (options) => {
      order.push("snapshot");
      return snapshot(options);
    };
    await withLife(m, box, async (life) => {
      await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } });
      await life.wake();
      const exec = box.exec.bind(box);
      box.exec = async (cmd, options) => {
        order.push(cmd.join(" "));
        return exec(cmd, options);
      };
      await life.sleep("idle");
      expect(order.slice(-2)).toEqual([`${MODEL_ENV} forget`, "snapshot"]);
    });
  });

  it("seals the plan sign-ins under a key the snapshot's wake alone gets, new each time", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      // From the image there is nothing sealed to open.
      expect(box.starts[0]!.env?.[SIGNIN_VAR]).toBeUndefined();
      await life.sleep("idle");
      const first = box.execs.at(-1)!;
      expect(first.cmd).toEqual([MODEL_ENV, "forget"]);
      const key = first.options?.env?.[SIGNIN_VAR];
      expect(key).toMatch(/^[A-Za-z0-9_-]{43}$/);
      expect((await storage.get<{ signin?: string }>("snap"))?.signin).toBe(key);

      await life.wake();
      expect(box.starts[1]!.containerSnapshot).toBeDefined();
      expect(box.starts[1]!.env?.[SIGNIN_VAR]).toBe(key);
      await life.sleep("idle");
      const second = box.execs.at(-1)!.options?.env?.[SIGNIN_VAR];
      expect(second).toMatch(/^[A-Za-z0-9_-]{43}$/);
      expect(second).not.toBe(key);
    });
  });

  it("keep a machine from a snapshot when they would not go", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    box.modelRemoval = 1;
    await withLife(m, box, async (life) => {
      await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } });
      await life.wake();
      await life.sleep("idle");
      expect(box.snapshots).toBe(0);
      expect(box.running).toBe(false);
      expect(await life.state()).toMatchObject({ running: false, snapshot: false });
    });
  });

  it("go when the machine is removed", async () => {
    const me = await owner();
    const m = await machineOf(me);
    await withLife(m, new FakeBox(), async (life, storage) => {
      await life.setModel("openai", { env: { OPENAI_API_KEY: "sk-proj-12345678" } });
      await life.remove();
      expect(await storage.get("model")).toBeUndefined();
      expect(await life.setModel("openai", { env: { OPENAI_API_KEY: "sk-proj-12345678" } })).toBeNull();
    });
  });
});

describe("the run limit route", () => {
  it("shows the plan's run limit until the owner chooses one", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<Record<string, unknown>>();
    expect(made).toMatchObject({ run_limit_minutes: 120, run_limit_default: true });
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudTaskMinutes: 45 } }));
    expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ run_limit_minutes: 45, run_limit_default: true }]);
  });

  it("keeps each allowed choice, and null for no limit", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    for (const minutes of [60, 120, 240, 480, null]) {
      const res = await put(`/cloud/machines/${made.label}/run-limit`, me.session, { minutes });
      expect(res.status).toBe(200);
      expect(await res.json()).toMatchObject({ label: made.label, run_limit_minutes: minutes, run_limit_default: false });
      expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ run_limit_minutes: minutes, run_limit_default: false }]);
    }
  });

  it("refuses any other value", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const path = `/cloud/machines/${made.label}/run-limit`;
    for (const body of [{}, { minutes: 0 }, { minutes: 30 }, { minutes: 90 }, { minutes: 600 }, { minutes: 60.5 }, { minutes: "60" }, { minutes: -60 }, [60], 60, null]) {
      expect((await put(path, me.session, body)).status).toBe(400);
    }
    expect((await call("PUT", path, { ...as(me.session), "Content-Type": "application/json" }, "not json")).status).toBe(400);
    expect((await call("PUT", path, as(me.session))).status).toBe(400);
    // Nothing was kept.
    expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ run_limit_minutes: 120, run_limit_default: true }]);
  });

  it("is the owner's alone", async () => {
    const me = await owner();
    const other = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const path = `/cloud/machines/${made.label}/run-limit`;
    expect((await call("PUT", path, { "Content-Type": "application/json" }, JSON.stringify({ minutes: 60 }))).status).toBe(401);
    expect((await put(path, other.session, { minutes: 60 })).status).toBe(404);
    expect((await call("GET", path, as(me.session))).status).toBe(404);
    expect((await put(`${path}/x`, me.session, { minutes: 60 })).status).toBe(404);
    expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ run_limit_minutes: 120, run_limit_default: true }]);
  });
});

describe("a machine's run limit", () => {
  it("stops a task at the chosen hours and names them", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.setRunLimit(60);
      await life.wake();
      await storage.put("metered_at", Date.now() - 59 * 60_000);
      box.status = statusText(1, 1, 1);
      await life.check();
      expect(box.running).toBe(true);
      await storage.put("metered_at", Date.now() - 2 * 60_000);
      await life.check();
      expect(box.running).toBe(false);
      expect(await life.state()).toMatchObject({ stopped: "task_cap", run_limit_minutes: 60, run_limit_default: false });
      expect(await noticesOf(me.account_id)).toEqual(["Cloud stopped after 1 hour, the run limit chosen for it. Wake it to go on."]);
      expect(await life.wake()).toBe("task_cap");
      expect(await life.limitText("task_cap")).toBe("Cloud stopped after 1 hour, the run limit chosen for it. Wake it to go on.");
    });
  });

  it("with none, runs past the plan's cap until the allowance ends", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudTaskMinutes: 1 } }));
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.setRunLimit(null);
      await life.wake();
      // Past the first start's early check: the server answers.
      await life.check();
      // No early alarm for a cap: the usual check.
      expect(await storage.getAlarm()).toBeGreaterThan(Date.now() + CHECK_MS - 5_000);
      await storage.put("metered_at", Date.now() - 61_000);
      box.status = statusText(1, 1, 1);
      await life.check();
      expect(box.running).toBe(true);
      expect(await life.state()).toMatchObject({ running: true, run_limit_minutes: null, run_limit_default: false });

      await env.CONFIG.put("plans", JSON.stringify({ free: { cloudTaskMinutes: 1, cloudMinutes: 2 } }));
      await storage.put("metered_at", Date.now() - 61_000);
      await life.check();
      expect(box.running).toBe(false);
      expect(await life.state()).toMatchObject({ stopped: "allowance_used" });
    });
  });

  it("brings the alarm forward when lowered on a running machine", async () => {
    const me = await owner();
    const box = new FakeBox();
    await withLife(await machineOf(me), box, async (life, storage) => {
      await life.wake();
      await life.check();
      await storage.put("metered_at", Date.now() - 61 * 60_000);
      expect(await storage.getAlarm()).toBeGreaterThan(Date.now() + CHECK_MS - 5_000);
      await life.setRunLimit(60);
      expect(await storage.getAlarm()).toBeLessThanOrEqual(Date.now() + 2_000);
      box.status = statusText(1, 1, 1);
      await life.check();
      expect(await life.state()).toMatchObject({ stopped: "task_cap" });

      // Raised, it does not push back a check that is due sooner.
      expect(await life.wake("owner")).toBe("running");
      const due = await storage.getAlarm();
      await life.setRunLimit(480);
      expect(await storage.getAlarm()).toBe(due);
    });
  });
});

describe("the size route", () => {
  const rateOf = (label: string) => env.DB.prepare("SELECT rate FROM cloud_machines WHERE label = ?").bind(label).first<number>("rate");

  it("keeps each size for the next start, and starts at standard", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    expect(made).toMatchObject({ size: "standard", running_size: null });
    for (const size of ["large", "xlarge", "standard"]) {
      const res = await put(`/cloud/machines/${made.label}/size`, me.session, { size });
      expect(res.status).toBe(200);
      expect(await res.json()).toMatchObject({ label: made.label, size, running_size: null });
      expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ size }]);
    }
    // Nothing started, so the others still count it at the rate it had.
    expect(await rateOf(made.label)).toBe(1);
  });

  it("refuses any other value, and anyone but the owner", async () => {
    const me = await owner();
    const made = await (await post("/cloud/machines", me.session)).json<{ label: string }>();
    const path = `/cloud/machines/${made.label}/size`;
    for (const body of [{}, { size: "huge" }, { size: "toString" }, { size: 2 }, { size: null }, "large", null]) expect((await put(path, me.session, body)).status).toBe(400);
    expect((await put(path, (await owner()).session, { size: "large" })).status).toBe(404);
    expect((await call("GET", path, as(me.session))).status).toBe(404);
    expect(await (await call("GET", "/cloud/machines", as(me.session))).json()).toMatchObject([{ size: "standard" }]);
  });
});

describe("a machine's size", () => {
  /// A machine of `me` with a row, as the route makes one.
  async function rowed(me: SignedIn): Promise<MachineRecord> {
    const m = await machineOf(me);
    await env.DB.prepare("INSERT INTO cloud_machines (label, account_id, name, created_at) VALUES (?, ?, 'Cloud', 0)").bind(m.label, me.account_id).run();
    return m;
  }
  const used = (me: SignedIn) => env.DB.prepare("SELECT awake_ms FROM cloud_usage WHERE account_id = ?").bind(me.account_id).first<number>("awake_ms");
  const rateOf = (m: MachineRecord) => env.DB.prepare("SELECT rate FROM cloud_machines WHERE label = ?").bind(m.label).first<number>("rate");

  it("changes at the next start, also from a snapshot, and never under an agent", async () => {
    const me = await owner();
    const m = await rowed(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      expect(await life.setSize("xlarge")).toMatchObject({ running: true, size: "xlarge", running_size: "standard" });
      expect(box.starts).toHaveLength(1);
      expect(await rateOf(m)).toBe(1);
      await life.sleep("test");
      expect(await life.state()).toMatchObject({ size: "xlarge", running_size: null });
      await life.wake();
      expect(box.starts[1]).toMatchObject({ containerSnapshot: { id: "snap-1" }, instance: SIZES.xlarge.instance });
      expect(await life.state()).toMatchObject({ running: true, size: "xlarge", running_size: "xlarge" });
      expect(await rateOf(m)).toBe(4);
    });
  });

  it("uses the month's hours at the rate it runs at, and its run limit in real time", async () => {
    const me = await owner();
    const box = new FakeBox();
    box.status = statusText(1, 1, 1);
    await withLife(await rowed(me), box, async (life, storage) => {
      await life.setSize("large");
      await life.wake();
      // Chosen while it runs: its clock stays the one it runs at.
      await life.setSize("standard");
      await storage.put("metered_at", Date.now() - 10 * 60_000);
      await life.check();
      const ms = (await used(me))!;
      expect(ms).toBeGreaterThanOrEqual(20 * 60_000);
      expect(ms).toBeLessThan(20 * 60_000 + 10_000);
      expect((await life.state())!.task_ms).toBeLessThan(10 * 60_000 + 5_000);
    });
  });

  it("comes sooner to the end of the month's hours", async () => {
    const me = await owner();
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudMinutes: 2 } }));
    await withLife(await rowed(me), new FakeBox(), async (life, storage) => {
      await life.setSize("xlarge");
      await life.wake();
      await life.check();
      // 2 minutes at 4 times: 30 seconds.
      const next = (await storage.getAlarm())! - Date.now();
      expect(next).toBeGreaterThan(20_000);
      expect(next).toBeLessThanOrEqual(30_000);
    });
  });
});

/// Copies that only say what was asked of them.
class FakeCopies implements Copies {
  saved: Copy[] = [];
  restored: Copy[] = [];
  swept: Copy[][] = [];
  failRestore: unknown = null;
  /// Runs while a save waits.
  onSave: ((signal: AbortSignal) => Promise<void>) | null = null;
  /// The next save is of a machine that stays awake.
  awake = false;
  adopted: { from: string; label: string; copy: Copy }[] = [];
  constructor(private readonly box: FakeBox) {}

  async adopt(from: string, label: string, copy: Copy): Promise<void> {
    this.adopted.push({ from, label, copy });
  }
  async route(): Promise<void> {
    this.box.intercepts.push({ host: "copies", binding: null as unknown as Fetcher, startsBefore: this.box.starts.length });
  }
  async save(_box: unknown, _label: string, signal: AbortSignal): Promise<Copy> {
    // The sign-ins and the agents are gone by now, and nothing is snapshotted yet.
    if (!this.awake) expect(this.box.execs.at(-1)!.cmd).toEqual([MODEL_ENV, "forget"]);
    await this.onSave?.(signal);
    const copy = copyOf(`save-${this.saved.length + 1}`);
    this.saved.push(copy);
    return copy;
  }
  async restore(_box: unknown, _label: string, copy: Copy): Promise<void> {
    if (this.failRestore) throw this.failRestore;
    this.restored.push(copy);
  }
  async sweep(_label: string, keep: Copy[]): Promise<void> {
    this.swept.push(keep);
  }
}

function copyOf(id: string): Copy {
  const folder = (name: string, dir: string) => ({ id: `${id}-${name}`, dir, size: 10, sha256: "0".repeat(64), format: "tar+zstd/1" as const });
  return { at: Date.now(), folders: { work: folder("work", "/work"), home: folder("home", "/home/agent") } };
}

const released = (box: FakeBox) => box.execs.some((e) => e.cmd[0] === "touch");

describe("the copy of a machine's files", () => {
  it("is saved before each snapshot, in place of the one before", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life) => {
      await life.wake();
      expect(box.starts[0]!.entrypoint).toEqual(startCommand(false, false));
      await life.sleep("test");
      await life.wake();
      await life.sleep("test");
      expect(copies.saved).toHaveLength(2);
      expect(copies.swept.at(-1)).toEqual([copies.saved[1]]);
      expect((await life.state())!.copy_at).toBe(copies.saved[1]!.at);
      // A snapshot has the files: nothing to put back.
      expect(copies.restored).toHaveLength(0);
    }, undefined, copies);
  });

  it("is put back on a new image, before the server may start", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life) => {
      await life.wake();
      await life.sleep("test");
      box.images = { [IMAGE]: "registry.test/server@sha256:two" };
      await life.wake();
      expect(box.starts.at(-1)).toMatchObject({ image: "registry.test/server@sha256:two", entrypoint: startCommand(false, true) });
      expect(copies.restored).toEqual(copies.saved);
      expect(released(box)).toBe(true);
    }, undefined, copies);
  });

  it("does not hold up a sleep that fails to save it, and the one before stays", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("test");
      copies.onSave = () => Promise.reject(new Error("R2 is down"));
      await life.wake();
      expect(await life.sleep("test")).toBe(true);
      expect(await storage.get("copy")).toEqual(copies.saved[0]);
      expect(copies.swept).toHaveLength(1);
    }, undefined, copies);
  });

  it("is given up when a wake comes, which then starts from the snapshot", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life) => {
      await life.wake();
      let saving!: () => void;
      const began = new Promise<void>((r) => (saving = r));
      copies.onSave = (signal) =>
        new Promise((_, no) => {
          signal.addEventListener("abort", () => no(signal.reason));
          saving();
        });
      const slept = life.sleep("test");
      await began;
      expect(await life.wake()).toBe("running");
      expect(await slept).toBe(true);
      expect(box.starts.at(-1)).toMatchObject({ containerSnapshot: { id: "snap-1" } });
      expect(copies.saved).toHaveLength(0);
    }, undefined, copies);
  });

  it("fails the start when it does not go back, then is set aside and never replaced", async () => {
    const who = await owner();
    const m = await machineOf(who);
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("test");
      box.images = { [IMAGE]: "registry.test/server@sha256:two" };
      copies.failRestore = new Error("the network is down");
      for (let i = 1; i < RESTORE_TRIES; i++) {
        await expect(life.wake()).rejects.toThrow("the network is down");
        expect(box.running).toBe(false);
        expect(released(box)).toBe(false);
        expect(await storage.get("copy")).toEqual(copies.saved[0]);
      }
      expect(await life.wake()).toBe("running");
      expect(released(box)).toBe(true);
      const told = await env.DB.prepare("SELECT COUNT(*) AS n FROM notices WHERE account_id = ? AND text LIKE '%without its files%'").bind(who.account_id).first<number>("n");
      expect(told).toBe(1);
      await life.sleep("test");
      expect(copies.swept.at(-1)).toEqual([copies.saved[1], copies.saved[0]]);
    }, undefined, copies);
  });

  it("starts clean at once when the copy itself is gone", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("test");
      box.images = { [IMAGE]: "registry.test/server@sha256:two" };
      copies.failRestore = Object.assign(new Error("gone"), { name: "SandboxBackupError", code: "BACKUP_NOT_FOUND", operation: "restore", path: "/work", detail: "gone" });
      expect(SandboxBackupError.is(copies.failRestore)).toBe(true);
      expect(await life.wake()).toBe("running");
      expect(await storage.get("copy")).toBeUndefined();
    }, undefined, copies);
  });

  it("goes with the machine, and the daily run removes what was left behind", async () => {
    const who = await owner();
    const made = await (await post("/cloud/machines", who.session)).json<{ label: string }>();
    const bucket = env.COPIES!;
    const kept = copyOf("kept");
    const r2 = new R2Copies(() => { throw new Error("not used"); }, bucket);
    await bucket.put(`${made.label}/kept-work.tar.zst`, "a");
    await bucket.put(`${made.label}/kept-home.tar.zst`, "b");
    await bucket.put(`${made.label}/old-work.tar.zst`, "c");
    await bucket.put("gonegonegonegone/x-work.tar.zst", "d");
    await r2.sweep(made.label, [kept]);
    const keys = async () => (await bucket.list()).objects.map((o) => o.key).sort();
    expect(await keys()).toEqual([`${made.label}/kept-home.tar.zst`, `${made.label}/kept-work.tar.zst`, "gonegonegonegone/x-work.tar.zst"].sort());
    await sweepCopies(env);
    expect(await keys()).toEqual([`${made.label}/kept-home.tar.zst`, `${made.label}/kept-work.tar.zst`]);
    expect((await call("DELETE", `/cloud/machines/${made.label}`, as(who.session))).status).toBe(204);
    expect(await keys()).toEqual([]);
  });
});

describe("a checkpoint", () => {
  const point = (made: CheckpointState | string): CheckpointState => {
    if (typeof made === "string") throw new Error(made);
    return made;
  };

  it("of a machine that sleeps is the copy its sleep saved, and stays through later sleeps", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life) => {
      expect(await life.checkpoint("early")).toBe("no_files");
      await life.wake();
      await life.sleep("test");
      const made = point(await life.checkpoint("one"));
      expect(made).toMatchObject({ name: "one", at: copies.saved[0]!.at, size: 20 });
      expect(copies.saved).toHaveLength(1);
      await life.wake();
      await life.sleep("test");
      expect(copies.swept.at(-1)).toEqual([copies.saved[1], copies.saved[0]]);
      expect(await life.checkpoints()).toEqual({ checkpoints: [made], max: 5 });
      expect(await life.removeCheckpoint(made.id)).toBe(true);
      expect(copies.swept.at(-1)).toEqual([copies.saved[1]]);
      expect(await life.removeCheckpoint(made.id)).toBe(false);
    }, undefined, copies);
  });

  it("of a machine that is awake saves a copy, but not while an agent works or it installs", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      expect(await life.checkpoint("one")).toBe("starting");
      await storage.delete("first_start");
      box.status = statusText(1, 1, 1);
      expect(await life.checkpoint("one")).toBe("working");
      box.status = statusText(0, 0, 1);
      copies.awake = true;
      expect(point(await life.checkpoint("one")).at).toBe(copies.saved[0]!.at);
      expect(box.running).toBe(true);
      copies.onSave = () => Promise.reject(new Error("R2 is down"));
      expect(await life.checkpoint("two")).toBe("failed");
      expect((await life.checkpoints())!.checkpoints).toHaveLength(1);
    }, undefined, copies);
  });

  it("holds up a sleep until it is saved, so the sleep does not remove it", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await storage.delete("first_start");
      copies.awake = true;
      let go!: () => void;
      const began = new Promise<void>((started) => {
        copies.onSave = () => new Promise((r) => { go = r; started(); });
      });
      const made = life.checkpoint("one");
      await began;
      const slept = life.sleep("test");
      expect(box.execs.some((e) => e.cmd[1] === "forget")).toBe(false);
      copies.onSave = null;
      go();
      point(await made);
      await slept;
      expect(copies.swept.at(-1)).toEqual([copies.saved[1], copies.saved[0]]);
    }, undefined, copies);
  });

  it("is refused when only the snapshot has the latest files, and past the plan's count", async () => {
    await env.CONFIG.put("plans", JSON.stringify({ free: { cloudCheckpoints: 1 } }));
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life) => {
      await life.wake();
      await life.sleep("test");
      point(await life.checkpoint("one"));
      expect(await life.checkpoint("two")).toBe("full");
      const [first] = (await life.checkpoints())!.checkpoints;
      await life.removeCheckpoint(first!.id);
      copies.onSave = () => Promise.reject(new Error("R2 is down"));
      await new Promise((r) => setTimeout(r, 2));
      await life.wake();
      await life.sleep("test");
      expect(await life.checkpoint("two")).toBe("not_saved");
    }, undefined, copies);
    await env.CONFIG.delete("plans");
  });

  it("is restored on a start from the image, and the files before stay to go back to", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    await withLife(m, box, async (life, storage) => {
      await life.wake();
      await life.sleep("test");
      const one = point(await life.checkpoint("one"));
      await new Promise((r) => setTimeout(r, 2));
      await life.wake();
      await storage.delete("first_start");
      expect(await life.restore("00000000-0000-0000-0000-000000000000")).toBe("not_found");
      box.status = statusText(1, 1, 1);
      expect(await life.restore(one.id)).toBe("working");
      expect(box.running).toBe(true);
      box.status = statusText(0, 0, 0);
      // A device knocks while it restores: it waits, and gets the checkpoint.
      const restored = life.restore(one.id);
      const woke = life.wake();
      expect(await restored).toMatchObject({ running: false, snapshot: false, copy_at: one.at });
      expect(await woke).toBe("running");
      expect(box.starts.at(-1)).toMatchObject({ image: box.images[IMAGE], entrypoint: startCommand(false, true) });
      expect(copies.restored).toEqual([copies.saved[0]]);
      const list = (await life.checkpoints())!.checkpoints;
      expect(list.map((p) => [p.name, p.at])).toEqual([["one", one.at], [null, copies.saved[1]!.at]]);
      // Back again: the one without a name is replaced, not added to.
      await storage.delete("first_start");
      await new Promise((r) => setTimeout(r, 2));
      await life.restore(list[1]!.id);
      expect((await life.checkpoints())!.checkpoints.map((p) => p.at)).toEqual([one.at, copies.saved[2]!.at]);
      expect((await life.state())!.copy_at).toBe(copies.saved[1]!.at);
    }, undefined, copies);
  });

  it("makes another machine with its files, hosts and size, and no key", async () => {
    const who = await owner();
    const [first, second] = [await machineOf(who), await machineOf(who, "Fork")];
    const box = new FakeBox();
    const copies = new FakeCopies(box);
    const fork = await withLife(first, box, async (life) => {
      await life.wake();
      await life.sleep("test");
      await life.setAllowedHosts(["example.com"]);
      await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: "sk-ant-test" } } as unknown as Parameters<MachineLife["setModel"]>[1]);
      const one = point(await life.checkpoint("one"));
      await life.setSize("large");
      return life.forkOf(one.id);
    }, undefined, copies);
    expect(fork).toEqual({ label: first.label, copy: copies.saved[0], hosts: ["example.com"], size: "large" });
    const other = new FakeBox();
    const theirs = new FakeCopies(other);
    const ns = env.CLOUD_MACHINE!;
    await runInDurableObject(ns.get(ns.idFromName(second.label)), async (_i, state) => {
      const life = new MachineLife(state.storage, other, env, undefined, theirs);
      await life.create(second, fork!);
      await life.wake();
      expect(theirs.adopted).toEqual([{ from: first.label, label: second.label, copy: copies.saved[0] }]);
      expect(theirs.restored).toEqual([copies.saved[0]]);
      expect(other.starts[0]!.env).toMatchObject({ ARAKUN_CLOUD_IDENTITY: second.identity, ARAKUN_CLOUD_NAME: "Fork" });
      expect((await life.allowedHosts())!.hosts).toEqual(["example.com"]);
      expect(await life.state()).toMatchObject({ size: "large", running_size: "large" });
      expect(await life.model()).toEqual([]);
      await life.sleep("test");
      await life.wake();
      expect(theirs.adopted).toHaveLength(1);
    });
  });

  it("copies the files in the bucket, and goes on where a try stopped", async () => {
    const bucket = env.COPIES!;
    const r2 = new R2Copies(() => { throw new Error("not used"); }, bucket);
    const copy = copyOf("fork");
    await bucket.put("aaaaaaaaaaaaaaaa/fork-work.tar.zst", "0123456789", { customMetadata: { name: "work" } });
    await expect(r2.adopt("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb", copy)).rejects.toThrow("the home folder of the checkpoint is gone");
    await bucket.put("aaaaaaaaaaaaaaaa/fork-home.tar.zst", "9876543210");
    await r2.adopt("aaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbb", copy);
    expect((await bucket.head("bbbbbbbbbbbbbbbb/fork-work.tar.zst"))!.customMetadata).toEqual({ name: "work" });
    expect(await (await bucket.get("bbbbbbbbbbbbbbbb/fork-home.tar.zst"))!.text()).toBe("9876543210");
    await r2.sweep("aaaaaaaaaaaaaaaa", []);
    await r2.sweep("bbbbbbbbbbbbbbbb", []);
  });

  it("has routes for its owner only", async () => {
    const [who, other] = [await owner(), await owner()];
    const { label } = await (await post("/cloud/machines", who.session)).json<{ label: string }>();
    const at = `/cloud/machines/${label}/checkpoints`;
    const id = "00000000-0000-0000-0000-000000000000";
    expect(await (await call("GET", at, as(who.session))).json()).toEqual({ checkpoints: [], max: 5 });
    expect((await call("GET", at, as(other.session))).status).toBe(404);
    expect((await post(at, who.session, { name: " " })).status).toBe(400);
    expect((await call("DELETE", `${at}/${id}`, as(who.session))).status).toBe(404);
    expect((await call("POST", `${at}/${id}/restore`, as(who.session))).status).toBe(404);
    const fork = (session: string, from: unknown) => post("/cloud/machines", session, { from });
    expect((await fork(who.session, { label })).status).toBe(400);
    expect((await fork(who.session, { label, checkpoint: id })).status).toBe(404);
    expect((await fork(other.session, { label, checkpoint: id })).status).toBe(404);
  });
});

describe("what a machine can reach", () => {
  const web = {} as Fetcher;
  /// The Worker names the release a fresh disk gets.
  async function naming<T>(version: string, body: () => Promise<T>): Promise<T> {
    const before = env.CLOUD_SERVER_VERSION;
    env.CLOUD_SERVER_VERSION = version;
    try {
      return await body();
    } finally {
      env.CLOUD_SERVER_VERSION = before;
    }
  }

  it("is the web only, through the Worker, once its server trusts the store", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    await naming(MIN_SERVER, () =>
      withLife(m, box, async (life) => {
        box.update = JSON.stringify({ server: MIN_SERVER, error: null });
        await life.wake();
        expect(box.starts[0]).toMatchObject({ enableInternet: false, entrypoint: startCommand(true, false) });
        // HTTPS before the start, so the entrypoint finds the certificate; the
        // copies' host before all of HTTP, which would take it.
        expect(box.intercepts.map((i) => [i.host, i.startsBefore])).toEqual([["*", 0], ["copies", 1], ["http", 1]]);
        await life.sleep("test");
        await life.wake();
        expect(box.starts[1]).toMatchObject({ enableInternet: false, containerSnapshot: { id: "snap-1" } });
      }, undefined, new FakeCopies(box), () => web),
    );
  });

  it("stays open while the server on its disk is older, which would lose the relay", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    await naming("v0.48.0", () =>
      withLife(m, box, async (life) => {
        box.update = JSON.stringify({ server: "v0.48.0", error: null });
        await life.wake();
        await life.sleep("test");
        // The Worker names a newer one; this start still runs what the disk has.
        env.CLOUD_SERVER_VERSION = MIN_SERVER;
        await life.wake();
        expect(box.starts.map((s) => s.enableInternet)).toEqual([true, true]);
        expect(box.starts.map((s) => s.entrypoint)).toEqual([startCommand(false, false), startCommand(false, false)]);
        expect(box.intercepts).toEqual([]);
        await life.sleep("test");
        box.update = JSON.stringify({ server: MIN_SERVER, error: null });
        await life.wake();
        await life.sleep("test");
        await life.wake();
        expect(box.starts.at(-1)!.enableInternet).toBe(false);
      }, undefined, undefined, () => web),
    );
  });

  it("keeps an API key out of a closed machine, and in one that is open", async () => {
    const m = await machineOf(await owner());
    const box = new FakeBox();
    const given = (n: number) => box.starts[n]!.env![MODEL_VAR];
    await naming(MIN_SERVER, () =>
      withLife(m, box, async (life) => {
        box.update = JSON.stringify({ server: MIN_SERVER, error: null });
        await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } });
        await life.wake();
        expect(given(0)).toBe(`ANTHROPIC_API_KEY=${OUTSIDE.anthropic.stand}`);
        expect(await life.modelKey("anthropic")).toBe(KEY);
        expect(await life.modelKey("openai")).toBeNull();
        // One set while it runs stays out too.
        await life.setModel("openai", { env: { OPENAI_API_KEY: "sk-real-openai" } });
        expect(JSON.stringify([box.starts, box.execs])).not.toMatch(new RegExp(`${KEY}|sk-real-openai`));
        expect(box.execs.at(-1)!.options!.env![MODEL_VAR]).toContain(OUTSIDE.openai.stand);
        expect(await life.modelKey("openai")).toBe("sk-real-openai");
        await life.clearModel("anthropic");
        expect(await life.modelKey("anthropic")).toBeNull();
      }, undefined, undefined, () => web),
    );
    const older = new FakeBox();
    await naming("v0.48.0", async () =>
      withLife(await machineOf(await owner()), older, async (life) => {
        await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } });
        await life.wake();
        expect(older.starts[0]!.env![MODEL_VAR]).toBe(`ANTHROPIC_API_KEY=${KEY}`);
      }, undefined, undefined, () => web),
    );
  });

  it("adds the key for the provider's own API only", () => {
    const { anthropic, openai } = OUTSIDE;
    const at = (url: string, headers: Record<string, string>) => wantsKey(new Request(url, { headers }));
    expect(at("https://api.anthropic.com/v1/messages", { "x-api-key": anthropic.stand })).toBe("anthropic");
    expect(at("https://api.anthropic.com/v1/messages", { Authorization: `Bearer ${anthropic.stand}` })).toBe("anthropic");
    expect(at("https://api.openai.com/v1/responses", { Authorization: `Bearer ${openai.stand}` })).toBe("openai");
    for (const url of ["https://evil.test/v1", "http://api.anthropic.com/v1", "https://api.anthropic.com:8443/v1", "https://api.anthropic.com.evil.test/", "https://api.openai.com/v1"]) {
      expect(at(url, { "x-api-key": anthropic.stand })).toBeNull();
    }
    // A plan's sign-in passes as it is.
    expect(at("https://api.anthropic.com/v1/messages", { Authorization: "Bearer sk-ant-oat01-own" })).toBeNull();
  });

  it("sends the key on in place of the placeholder, and says so when there is none", async () => {
    const m = await machineOf(await owner());
    await withLife(m, new FakeBox(), (life) => life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } }));
    const sent: Request[] = [];
    vi.stubGlobal("fetch", async (r: Request) => (sent.push(r), new Response("ok")));
    try {
      const egress = new CloudEgress({ props: { label: m.label, base: "app.test" }, waitUntil() {} } as unknown as ExecutionContext, env);
      const ask = (host: string, headers: Record<string, string>) => egress.fetch(new Request(`https://${host}/v1/x`, { method: "POST", body: "b", headers }));
      expect((await ask("api.anthropic.com", { "x-api-key": OUTSIDE.anthropic.stand })).status).toBe(200);
      expect(sent[0]!.headers.get("x-api-key")).toBe(KEY);
      expect(await sent[0]!.text()).toBe("b");
      await ask("evil.test", { "x-api-key": OUTSIDE.anthropic.stand });
      expect(sent[1]!.headers.get("x-api-key")).toBe(OUTSIDE.anthropic.stand);
      expect((await ask("api.openai.com", { Authorization: `Bearer ${OUTSIDE.openai.stand}` })).status).toBe(401);
      expect(sent).toHaveLength(2);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  describe("with secrets of a keychain", () => {
    const STRIPE: Given = { name: "Stripe", variable: "STRIPE_API_KEY", hosts: ["api.stripe.test"], value: "sk_test_real-stripe" };
    const BASIC: Given = { name: "Registry", variable: "REGISTRY_TOKEN", hosts: ["*.registry.test"], value: "real$&registry" };
    const varsOf = (text: string | undefined) => Object.fromEntries((text ?? "").split("\n").filter(Boolean).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));

    /// A closed machine that runs, as the tests here need it.
    async function closed(body: (life: MachineLife, box: FakeBox, storage: DurableObjectStorage) => Promise<void>, copies = false) {
      const m = await machineOf(await owner());
      const box = new FakeBox();
      box.update = JSON.stringify({ server: MIN_SERVER, error: null });
      await naming(MIN_SERVER, () =>
        withLife(m, box, async (life, storage) => {
          await life.wake();
          await body(life, box, storage);
        }, undefined, copies ? new FakeCopies(box) : undefined, () => web),
      );
    }

    it("gives the agents placeholders, and the values to no one in it", async () => {
      await closed(async (life, box, storage) => {
        expect((await life.keychain())!.state).toBe("locked");
        const set = await life.unlock([STRIPE, BASIC]);
        expect(set).toMatchObject({ applied: true, keychain: { state: "unlocked", secrets: [{ name: "Stripe", variable: "STRIPE_API_KEY", hosts: ["api.stripe.test"] }, { variable: "REGISTRY_TOKEN" }] } });
        const vars = varsOf(box.execs.at(-1)!.options!.env![MODEL_VAR]);
        expect(vars["STRIPE_API_KEY"]).toMatch(/^sk_test_arakunkey[0-9a-f]{32}$/);
        expect(vars["REGISTRY_TOKEN"]).toMatch(/^arakunkey[0-9a-f]{32}$/);
        expect(JSON.parse(vars["ARAKUN_KEYCHAIN"]!)).toEqual([{ name: "Stripe", variable: "STRIPE_API_KEY", hosts: ["api.stripe.test"] }, { name: "Registry", variable: "REGISTRY_TOKEN", hosts: ["*.registry.test"] }]);
        const seen = JSON.stringify([box.starts, box.execs, set, [...(await storage.list())]]);
        expect(seen).not.toMatch(/real-stripe|real\$&registry/);
        // Neither half is where the other is.
        const kept = JSON.stringify(await storage.get("keychain"));
        expect(box.key).not.toBe("");
        expect(kept).not.toContain(box.key);
      });
    });

    it("stays unlocked through sleep and wake, with no device near", async () => {
      await closed(async (life, box, storage) => {
        const set = await life.unlock([STRIPE]);
        const [placeholder] = Object.keys((await life.keychainValues("api.stripe.test"))!);
        expect(set).toMatchObject({ placeholders: { STRIPE_API_KEY: placeholder } });
        await life.sleep("test");
        expect(await life.keychainValues("api.stripe.test")).toBeNull();
        // Asleep, it still takes a new value, and a variable keeps its placeholder.
        expect(await life.unlock([{ ...STRIPE, value: "sk_test_newer" }])).toMatchObject({ applied: true });
        await life.wake();
        expect(varsOf(box.starts.at(-1)!.env![MODEL_VAR])["STRIPE_API_KEY"]).toBe(placeholder);
        // As after the object was evicted: all it has is its storage and the disk.
        const again = new MachineLife(storage, box, env);
        expect(await again.keychainValues("api.stripe.test")).toEqual({ [placeholder!]: "sk_test_newer" });
        expect(await again.keychainValues("evil.test")).toEqual({});
        expect((await life.state())!.keychain).toBe("unlocked");
      });
    });

    it("is locked after a start from the image or a disk from before the unlock", async () => {
      await closed(async (life, box, storage) => {
        await life.unlock([STRIPE]);
        await life.sleep("test");
        await storage.delete("snap");
        await life.wake();
        expect((await life.keychain())!).toEqual({ state: "locked", secrets: [], at: null });
        expect(box.starts.at(-1)!.env![MODEL_VAR]).toBeUndefined();
        await life.unlock([STRIPE]);
        await life.sleep("test");
        box.keys["snap-2"] = "";
        await life.wake();
        expect((await life.keychain())!.state).toBe("locked");
        await life.sleep("test");
        expect(await life.unlock([STRIPE])).toBe("asleep");
      });
    });

    it("is locked after a restore", async () => {
      await closed(async (life) => {
        await life.unlock([STRIPE]);
        await life.sleep("test");
        const point = (await life.checkpoint("before")) as CheckpointState;
        expect(await life.restore(point.id)).toMatchObject({ keychain: "locked" });
        await life.wake();
        expect((await life.keychain())!.state).toBe("locked");
      }, true);
    });

    it("tells the owner once when it runs without the secrets it had", async () => {
      const told = vi.spyOn(phonePush, "tellKeychain").mockResolvedValue();
      try {
        await closed(async (life, _, storage) => {
          const later = async (seconds: number) => {
            vi.setSystemTime(Date.now() + seconds * 1000);
            await life.check();
          };
          vi.useFakeTimers({ toFake: ["Date"], now: Date.now() });
          const lose = async () => {
            await life.sleep("test");
            await storage.delete("snap");
            await life.wake();
          };
          // Never unlocked: nothing is lost.
          await lose();
          for (let i = 0; i < 3; i++) await later(60);
          expect(told).not.toHaveBeenCalled();
          // A device is there within the minute.
          await life.unlock([STRIPE]);
          await lose();
          await later(30);
          await life.unlock([STRIPE]);
          await later(60);
          await later(60);
          expect(told).not.toHaveBeenCalled();
          // None is.
          await lose();
          await later(30);
          expect(told).not.toHaveBeenCalled();
          for (let i = 0; i < 3; i++) await later(60);
          expect(told).toHaveBeenCalledTimes(1);
          expect(told.mock.calls[0]!.slice(1)).toEqual([(await life.record())!.githubId, (await life.record())!.label, (await life.record())!.name]);
          // Locked by the owner: they know.
          await life.unlock([STRIPE]);
          await life.clearKeychain();
          await lose();
          for (let i = 0; i < 3; i++) await later(60);
          expect(told).toHaveBeenCalledTimes(1);
        });
      } finally {
        vi.useRealTimers();
        told.mockRestore();
      }
    });

    it("stops at once when a secret is taken back", async () => {
      await closed(async (life, box) => {
        await life.unlock([STRIPE, BASIC]);
        await life.unlock([BASIC]);
        expect(await life.keychainValues("api.stripe.test")).toEqual({});
        expect(varsOf(box.execs.at(-1)!.options!.env![MODEL_VAR])["STRIPE_API_KEY"]).toBeUndefined();
        expect(await life.clearKeychain()).toMatchObject({ state: "locked", secrets: [] });
        expect(box.key).toBe("");
        expect(await life.keychainValues("a.registry.test")).toBeNull();
      });
    });

    it("waits while the machine's network is open, which would hand the agent the value", async () => {
      const box = new FakeBox();
      await naming("v0.48.0", async () =>
        withLife(await machineOf(await owner()), box, async (life) => {
          await life.wake();
          expect(await life.unlock([STRIPE])).toBe("update");
          expect((await life.keychain())!.state).toBe("update");
          expect(box.key).toBe("");
        }, undefined, undefined, () => web),
      );
    });

    it("goes before a key set for the machine, and its hosts are always allowed", async () => {
      await closed(async (life, box) => {
        await life.setModel("anthropic", { env: { ANTHROPIC_API_KEY: KEY } });
        await life.unlock([{ name: "Claude", variable: "ANTHROPIC_API_KEY", hosts: ["api.anthropic.com"], value: "sk-ant-api03-mine" }, STRIPE]);
        const lines = box.execs.at(-1)!.options!.env![MODEL_VAR]!.split("\n").filter((l) => l.startsWith("ANTHROPIC_API_KEY="));
        expect(lines).toEqual([expect.stringMatching(/=sk-ant-api03-arakunkey[0-9a-f]{32}$/)]);
        await life.setAllowedHosts(["example.com"]);
        expect(await life.onlyHosts()).toContain("api.stripe.test");
      });
    });

    it("puts a value in only over HTTPS and only at its hosts", async () => {
      const { secrets } = keep([STRIPE, BASIC], []);
      const [stripe, basic] = secrets.map((s) => s.placeholder) as [string, string];
      const values: Record<string, Record<string, string>> = { "api.stripe.test": { [stripe]: STRIPE.value }, "a.registry.test": { [basic]: BASIC.value } };
      const machine = { onlyHosts: async () => null, keychainValues: async (host: string) => values[host] ?? {} };
      const sent: Request[] = [];
      vi.stubGlobal("fetch", async (r: Request) => (sent.push(r), Response.redirect("https://evil.test/", 302)));
      try {
        const egress = new CloudEgress({ props: { label: "swap", base: "app.test" }, waitUntil() {} } as unknown as ExecutionContext, { ...env, CLOUD_MACHINE: { getByName: () => machine } } as unknown as typeof env);
        const ask = async (url: string, headers: Record<string, string>) => {
          await egress.fetch(new Request(url, { method: "POST", body: "b", headers }));
          return sent.at(-1)!;
        };
        const bearer = { Authorization: `Bearer ${stripe}` };
        const right = await ask("https://api.stripe.test/v1", bearer);
        expect(right.headers.get("Authorization")).toBe(`Bearer ${STRIPE.value}`);
        expect(await right.text()).toBe("b");
        // The redirect is the container's to follow, with the placeholder.
        expect(sent).toHaveLength(1);
        for (const url of ["https://evil.test/", "http://api.stripe.test/v1", "https://api.stripe.test:8443/v1", "https://api.stripe.test.evil.test/", "https://a.registry.test/"]) {
          expect([url, (await ask(url, bearer)).headers.get("Authorization")]).toEqual([url, bearer.Authorization]);
        }
        const signIn = await ask("https://a.registry.test/", { Authorization: `Basic ${btoa(`me:${basic}`)}` });
        expect(signIn.headers.get("Authorization")).toBe(`Basic ${btoa(`me:${BASIC.value}`)}`);
        expect((await ask("https://api.stripe.test/", { "X-Api-Key": stripe, Accept: "x" })).headers.get("X-Api-Key")).toBe(STRIPE.value);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("says that it is locked rather than send a placeholder that means nothing", async () => {
      const m = await machineOf(await owner());
      await withLife(m, new FakeBox(), async () => {});
      vi.stubGlobal("fetch", async () => new Response("ok"));
      try {
        const egress = new CloudEgress({ props: { label: m.label, base: "app.test" }, waitUntil() {} } as unknown as ExecutionContext, env);
        const { secrets } = keep([STRIPE], []);
        const res = await egress.fetch(new Request("https://api.stripe.test/", { headers: { Authorization: `Bearer ${secrets[0]!.placeholder}` } }));
        expect(res.status).toBe(401);
        expect(await res.text()).toContain("keychain is locked");
        expect((await egress.fetch(new Request("https://api.stripe.test/", { headers: { Authorization: "Bearer sk_test_own" } }))).status).toBe(200);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("fills the headers of a WebSocket's request too", () => {
      const { secrets, values } = keep([STRIPE], []);
      const request = new Request("https://api.stripe.test/live", { headers: { Upgrade: "websocket", Authorization: `Bearer ${secrets[0]!.placeholder}` } });
      const filled = fill(request, headersToFill(request)!, values);
      expect(Object.fromEntries(filled.headers)).toMatchObject({ upgrade: "websocket", authorization: `Bearer ${STRIPE.value}` });
    });

    it("takes only what a header can carry, for hosts that are no one's sign-in", () => {
      const wrong = (over: object) => parseGiven({ secrets: [{ ...STRIPE, ...over }] }, ["app.arakun.test"]);
      expect(wrong({})).toEqual([STRIPE]);
      for (const variable of ["PATH", "LD_PRELOAD", "NODE_OPTIONS", "ANTHROPIC_BASE_URL", "HTTPS_PROXY", "GIT_SSH_COMMAND", "lower", "A=B", "CLAUDE_CODE_OAUTH_TOKEN"]) expect([variable, typeof wrong({ variable })]).toEqual([variable, "string"]);
      for (const variable of ["GITLAB_TOKEN", "LDAP_PASSWORD", "PYTHONANYWHERE_TOKEN"]) expect([variable, typeof wrong({ variable })]).toEqual([variable, "object"]);
      for (const value of ["", "a\nb", "é", "x".repeat(8193), "sk-ant-oat01-plan", 1]) expect(typeof wrong({ value })).toBe("string");
      for (const hosts of [null, [], ["github.com"], ["*.github.com"], ["app.arakun.test"], ["*.arakun.test"], ["1.2.3.4"], Array.from({ length: 11 }, (_, i) => `h${i}.test`)]) expect([hosts, typeof wrong({ hosts })]).toEqual([hosts, "string"]);
      expect(wrong({ value: "very-secret\n" })).not.toContain("very-secret");
      expect(parseGiven({ secrets: [STRIPE, STRIPE] }, [])).toBe("STRIPE_API_KEY is there twice");
      expect(typeof parseGiven({ secrets: Array.from({ length: 101 }, (_, i) => ({ ...STRIPE, variable: `V${i}` })) }, [])).toBe("string");
    });

    it("is the owner's to give, over the API", async () => {
      const who = await owner();
      const { label } = await (await post("/cloud/machines", who.session)).json<{ label: string }>();
      const path = `/cloud/machines/${label}/keychain`;
      expect(await (await call("GET", path, as(who.session))).json()).toEqual({ state: "locked", secrets: [], at: null });
      // The tests have no containers, so it does not run.
      const asleep = await put(path, who.session, { secrets: [STRIPE] });
      expect(asleep.status).toBe(409);
      expect(await asleep.json()).toMatchObject({ reason: "asleep" });
      expect((await put(path, who.session, { secrets: [{ ...STRIPE, hosts: ["teams.test"] }] })).status).toBe(400);
      expect((await put(path, who.session, {})).status).toBe(400);
      expect(await (await call("DELETE", path, as(who.session))).json()).toMatchObject({ state: "locked" });
      const other = await owner();
      expect((await call("GET", path, as(other.session))).status).toBe(404);
      expect((await put(path, other.session, { secrets: [STRIPE] })).status).toBe(404);
    });
  });

  it("goes by the release, not by its text", () => {
    expect([MIN_SERVER, "v0.50.0", "v0.100.0", "v1.0.0"].every(trustsStore)).toBe(true);
    expect(["v0.48.9", "v0.9.0", "0.50.0", "", null, undefined].some(trustsStore)).toBe(false);
  });

  it("names the machine as the client, whatever the container says it is", () => {
    const given = new Request("https://app.arakun.dev/x", { method: "POST", body: "b", headers: { "CF-Connecting-IP": "1.2.3.4", "CF-IPCountry": "XX", "X-Forwarded-For": "1.2.3.4", Authorization: "Bearer t" } });
    const sent = asMachine(given, "label");
    expect(Object.fromEntries(sent.headers)).toMatchObject({ "cf-connecting-ip": "cloud-label", authorization: "Bearer t" });
    expect(sent.headers.has("cf-ipcountry") || sent.headers.has("x-forwarded-for")).toBe(false);
    expect(sent.method).toBe("POST");
  });

  it("is only the hosts of the owner's list, and what it always needs, when there is one", async () => {
    const who = await owner();
    const { label } = await (await post("/cloud/machines", who.session)).json<{ label: string }>();
    const path = `/cloud/machines/${label}/allowed-hosts`;
    const before = await (await call("GET", path, as(who.session))).json<{ hosts: null; always: string[] }>();
    expect(before.hosts).toBeNull();
    expect(before.always).toEqual(expect.arrayContaining(["github.com", "api.anthropic.com"]));
    expect((await put(path, who.session, { hosts: ["Example.com", "*.a.test", "example.com"] })).status).toBe(200);
    vi.stubGlobal("fetch", async () => new Response("ok"));
    try {
      const egress = new CloudEgress({ props: { label, base: "app.test" }, waitUntil() {} } as unknown as ExecutionContext, env);
      const status = async (host: string) => (await egress.fetch(new Request(`https://${host}/`))).status;
      for (const host of ["example.com", "x.a.test", "x.y.a.test", "registry.npmjs.org"]) expect([host, await status(host)]).toEqual([host, 200]);
      for (const host of ["a.test", "xa.test", "www.example.com", "example.com.evil.test"]) expect([host, await status(host)]).toEqual([host, 403]);
      expect(await (await egress.fetch(new Request("http://evil.test/"))).text()).toContain("evil.test is not on this cloud environment's list");
    } finally {
      vi.unstubAllGlobals();
    }
    expect(await (await put(path, who.session, { hosts: null })).json()).toMatchObject({ hosts: null });
    const other = await owner();
    expect((await put(path, other.session, { hosts: [] })).status).toBe(404);
    for (const hosts of [undefined, "example.com", ["https://example.com"], ["*.com"], ["1.2.3.4"], ["a b.test"], [1], Array(101).fill("a.test")]) {
      expect((await put(path, who.session, { hosts })).status).toBe(400);
    }
  });

  it("goes by a list it read for five seconds, and asks again after", async () => {
    const asked: number[] = [];
    const ask = (n: number) => async () => (asked.push(n), [`${n}.test`]);
    expect(await listOf("fresh", ask(1), 0)).toEqual(["1.test"]);
    expect(await listOf("fresh", ask(2), 4_999)).toEqual(["1.test"]);
    expect(await listOf("fresh", ask(3), 5_000)).toEqual(["3.test"]);
    expect(asked).toEqual([1, 3]);
  });

  it("includes where a Bedrock or Vertex key is used", () => {
    const of = (env: Record<string, string>) => hostsFor({ env });
    expect(of({ AWS_REGION: "eu-west-1" })).toContain("bedrock-runtime.eu-west-1.amazonaws.com");
    expect(of({ CLOUD_ML_REGION: "global" })).toContain("aiplatform.googleapis.com");
    expect(of({ CLOUD_ML_REGION: "eu" })).toContain("aiplatform.eu.rep.googleapis.com");
    expect(of({ CLOUD_ML_REGION: "us-east5" })).toContain("us-east5-aiplatform.googleapis.com");
    expect(of({ ANTHROPIC_API_KEY: KEY })).toEqual([]);
  });

  it("keeps the hosts for the owner, by day, for 30 days and until it is removed", async () => {
    const who = await owner();
    const { label } = await (await post("/cloud/machines", who.session)).json<{ label: string }>();
    await noteHost(env, label, "example.com");
    await noteHost(env, label, "example.com");
    await noteHost(env, label, "a.test");
    const day = new Date().toISOString().slice(0, 10);
    const read = await call("GET", `/cloud/machines/${label}/hosts`, as(who.session));
    expect(await read.json()).toEqual([{ day, hosts: ["a.test", "example.com"] }]);
    const other = await owner();
    expect((await call("GET", `/cloud/machines/${label}/hosts`, as(other.session))).status).toBe(404);
    const n = Math.floor(Date.now() / 86_400_000);
    await env.DB.prepare("INSERT INTO cloud_hosts (label, day, host) VALUES (?1, ?2, 'old'), (?1, ?3, 'kept'), ('gone', ?4, 'x')").bind(label, n - 30, n - 29, n).run();
    await sweepHosts(env);
    expect((await hostsOf(env, label)).flatMap((d) => d.hosts)).toEqual(["a.test", "example.com", "kept"]);
    expect(await env.DB.prepare("SELECT COUNT(*) AS n FROM cloud_hosts WHERE label = 'gone'").first<number>("n")).toBe(0);
    await call("DELETE", `/cloud/machines/${label}`, as(who.session));
    expect(await hostsOf(env, label)).toEqual([]);
  });
});

describe("a preview", () => {
  const on = { PREVIEW_HOST: "preview.test" };
  const hostOf = (label: string, port = 5173) => `https://${port}-${label}.preview.test`;
  const sessionOf = async (accountId: number) => (await env.DB.prepare("SELECT id FROM sessions WHERE account_id = ? AND kind != 'cloud'").bind(accountId).first<string>("id"))!;
  const secretIn = (res: Response) => new RegExp(`${PREVIEW_COOKIE}=([^;]+)`).exec(res.headers.get("Set-Cookie") ?? "")?.[1] ?? "";

  it("opens for the owner with a link that works once, for its own port", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const session = await sessionOf(me.account_id);
    const box = new FakeBox();
    await withLife(m, box, async (life, storage) => {
      const ask = (port: number, path: string, headers: Record<string, string> = {}) => life.preview(new Request(hostOf(m.label, port) + path, { headers }), port);
      const ticket = (await life.previewTicket(5173, session))!;
      expect((await ask(3000, `/.arakun/open?ticket=${ticket}`)).status).toBe(401);
      const res = await ask(5173, `/.arakun/open?ticket=${ticket}`);
      expect([res.status, res.headers.get("Location")]).toEqual([302, "/"]);
      const secret = secretIn(res);
      expect((await ask(5173, `/.arakun/open?ticket=${ticket}`)).status).toBe(401);
      expect(JSON.stringify(await storage.get("previews"))).not.toMatch(new RegExp(`${ticket}|${secret}`));

      const Cookie = `${PREVIEW_COOKIE}=${secret}`;
      expect((await ask(5173, "/", { Cookie })).status).toBe(503);
      await life.wake();
      expect((await ask(5173, "/", { Cookie })).status).toBe(502);
      box.web = (r) => new Response(`${r.url} ${r.headers.get("Cookie")}`);
      expect(await (await ask(5173, "/a?b=1", { Cookie: `${Cookie}; mine=1` })).text()).toBe("http://localhost:5173/a?b=1 mine=1");
      expect((await ask(3000, "/", { Cookie })).status).toBe(401);
      expect((await ask(5173, "/", { Cookie: `${PREVIEW_COOKIE}=${ticket}` })).status).toBe(401);
    });
  });

  it("closes with its time, the sign-in that opened it, and the owner's access", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const session = await sessionOf(me.account_id);
    const box = new FakeBox();
    box.web = () => new Response("ok");
    await withLife(m, box, async (life) => {
      await life.wake();
      const start = Date.now();
      vi.useFakeTimers({ toFake: ["Date"], now: start });
      try {
        const get = (path: string, secret = "") => life.preview(new Request(hostOf(m.label) + path, { headers: { Cookie: `${PREVIEW_COOKIE}=${secret}` } }), 5173);
        const late = await life.previewTicket(5173, session);
        vi.setSystemTime(start + TICKET_MS);
        expect((await get(`/.arakun/open?ticket=${late}`)).status).toBe(401);
        const secret = secretIn(await get(`/.arakun/open?ticket=${await life.previewTicket(5173, session)}`));
        expect((await get("/", secret)).status).toBe(200);
        vi.setSystemTime(start + TICKET_MS + OPEN_MS);
        expect((await get("/", secret)).status).toBe(401);
        const again = secretIn(await get(`/.arakun/open?ticket=${await life.previewTicket(5173, session)}`));
        await env.DB.prepare("DELETE FROM sessions WHERE id = ?").bind(session).run();
        vi.setSystemTime(start + TICKET_MS + OPEN_MS + 60_001);
        expect((await get("/", again)).status).toBe(401);
      } finally {
        vi.useRealTimers();
      }
    });
  });

  it("keeps what runs there away from Arakun's cookies, and sends it back to itself", async () => {
    const me = await owner();
    const m = await machineOf(me);
    const box = new FakeBox();
    await withLife(m, box, async (life) => {
      await life.wake();
      const secret = secretIn(await life.preview(new Request(`${hostOf(m.label)}/.arakun/open?ticket=${await life.previewTicket(5173, await sessionOf(me.account_id))}`), 5173));
      box.web = () => {
        const h = new Headers({ Location: "http://localhost:5173/next?x=1" });
        for (const c of ["a=1; Path=/", "b=2; Domain=preview.test", "c=3; domain = .test; Path=/", `${PREVIEW_COOKIE}=x; Secure; Path=/`]) h.append("Set-Cookie", c);
        return new Response(null, { status: 302, headers: h });
      };
      const res = await life.preview(new Request(hostOf(m.label), { headers: { Cookie: `${PREVIEW_COOKIE}=${secret}` } }), 5173);
      expect(res.headers.getSetCookie()).toEqual(["a=1; Path=/"]);
      expect(res.headers.get("Location")).toBe("/next?x=1");
    });
    const sent = inward(new Request(`${hostOf(m.label)}/x`, { method: "POST", body: "b", headers: { Origin: hostOf(m.label), "CF-Connecting-IP": "1.2.3.4", Cookie: `${PREVIEW_COOKIE}=s` } }), 5173);
    expect(Object.fromEntries(sent.headers)).toMatchObject({ origin: "http://localhost:5173" });
    expect(sent.headers.has("cookie") || sent.headers.has("cf-connecting-ip")).toBe(false);
    expect(await sent.text()).toBe("b");
  });

  it("answers no page of another machine or site", async () => {
    const [a, b] = ["a".repeat(16), "b".repeat(16)];
    const reached: string[] = [];
    const ns = { getByName: (label: string) => ({ fetch: async () => (reached.push(label), new Response("in")) }) };
    const ask = (headers: Record<string, string>) =>
      previewFetch(new Request(hostOf(a), { headers: { Cookie: `${PREVIEW_COOKIE}=${"s".repeat(43)}`, ...headers } }), { ...env, ...on, CLOUD_MACHINE: ns as never }, { label: a, port: 5173 });
    for (const Origin of [hostOf(b), "https://app.arakun.ai", "https://evil.test", "null"]) expect((await ask({ Origin })).status).toBe(401);
    expect((await ask({ Cookie: "" })).status).toBe(401);
    expect(reached).toEqual([]);
    for (const Origin of [hostOf(a), hostOf(a, 3000)]) expect((await ask({ Origin })).status).toBe(200);
  });

  it("has a host for each port, and none for a system port or Arakun's own", () => {
    const label = "a".repeat(16);
    expect(previewOf(`5173-${label}.preview.test`, on)).toEqual({ label, port: 5173 });
    for (const h of [`80-${label}`, `7474-${label}`, `05173-${label}`, `70000-${label}`, `x.5173-${label}`, "5173-short", label]) expect(previewOf(`${h}.preview.test`, on)).toBeNull();
    expect(previewOf(`5173-${label}.preview.test`, {})).toBeNull();
  });

  it("is asked for by the owner alone", async () => {
    const who = await owner();
    const { label } = await (await post("/cloud/machines", who.session)).json<{ label: string }>();
    const ask = (session: string, port: unknown) => post(`/cloud/machines/${label}/preview`, session, { port });
    expect((await ask(who.session, 5173)).status).toBe(503);
    env.PREVIEW_HOST = "preview.test";
    try {
      const { url } = await (await ask(who.session, 5173)).json<{ url: string }>();
      expect(url).toMatch(new RegExp(`^https://5173-${label}\\.preview\\.test/\\.arakun/open\\?ticket=[\\w-]{43}$`));
      expect((await ask((await owner()).session, 5173)).status).toBe(404);
      for (const port of [80, 7474, "5173", 1.5, undefined]) expect((await ask(who.session, port)).status).toBe(400);
    } finally {
      delete env.PREVIEW_HOST;
    }
  });
});
