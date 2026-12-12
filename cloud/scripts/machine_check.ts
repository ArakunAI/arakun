// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The machine check (scripts/machine-check.ts runs it): with an account that
// may have a cloud machine, make one, wake it, run a command on it and one in
// the agents' sandbox, put it to sleep, wake it from the snapshot, find the
// file the command wrote, and remove it. The machine is removed however the
// check ends.
//
// Across a deploy, in two runs: `before` stops after the sleep and keeps the
// machine; `after` wakes it from its snapshot on the new deploy, finds the
// file (or, after a new image, finds it gone) and removes the machine. That is
// how a deploy is shown to keep the disks (cloud/README.md, "Cloud machines").
//
// It reaches the machine as a device of the account does: through the relay's
// door, /machines/<label>/ws, with the end-to-end handshake of
// core/src/phone/e2e.rs, written here again from the protocol (this side of
// the license line takes no code from the other). The machine's server then
// takes the same JSON messages as from the app: `add_place`, `term_open` and
// `read_file`.

import { CONTROL, DATA, HELLO, b64url, concat, fromB64url, parsePhoneFrame, phoneFrame, utf8 } from "../src/relay/frames.ts";
import { hex, labelOf } from "../src/relay/label.ts";

/// What the check names its machine, so a later run knows one an interrupted
/// run left behind.
export const CHECK_NAME = "Machine check";
/// Where the command writes: a folder of the image that the terminal's user
/// (`agent`) may write to and the server may read (machine/Dockerfile).
export const PLACE = "/work";
export const FILE = "arakun-check.txt";

// ---- the end-to-end handshake (core/src/phone/e2e.rs) ----------------------

const VERSION = 1;
const TRANSCRIPT_TAG = "arakun-phone-v1";
const KEYS_INFO = "arakun-phone-v1 keys";
const NONCE_LEN = 16;
const POINT_LEN = 65;

/// The device's half of a handshake: an ephemeral ECDH key and a nonce.
export class Handshake {
  private readonly key: CryptoKeyPair;
  private readonly pub: Uint8Array;
  private readonly nonce: Uint8Array;

  private constructor(key: CryptoKeyPair, pub: Uint8Array, nonce: Uint8Array) {
    this.key = key;
    this.pub = pub;
    this.nonce = nonce;
  }

  static async begin(): Promise<Handshake> {
    const key = (await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])) as CryptoKeyPair;
    const pub = new Uint8Array((await crypto.subtle.exportKey("raw", key.publicKey)) as ArrayBuffer);
    return new Handshake(key, pub, crypto.getRandomValues(new Uint8Array(NONCE_LEN)));
  }

  /// The hello frame's payload.
  hello(): Uint8Array {
    return utf8(JSON.stringify({ v: VERSION, e: b64url(this.pub), nonce: b64url(this.nonce) }));
  }

  /// Checks the computer's answer: its key is the one `label` derives from,
  /// and it signed this very exchange on `channel`. Then the shared keys.
  async finish(reply: Uint8Array, label: string, channel: number): Promise<Sealed> {
    let v: Record<string, unknown>;
    try {
      v = JSON.parse(new TextDecoder().decode(reply)) as Record<string, unknown>;
    } catch {
      throw new Error("the machine's hello is not JSON");
    }
    if (v["v"] !== VERSION) throw new Error(`the machine speaks version ${String(v["v"])}, not ${VERSION}`);
    const field = (name: string, len: number): Uint8Array => {
      const bytes = typeof v[name] === "string" ? fromB64url(v[name]) : null;
      if (!bytes || bytes.length !== len) throw new Error(`the machine's hello has a bad ${name}`);
      return bytes;
    };
    const pub = field("pub", POINT_LEN);
    if ((await labelOf(pub)) !== label) throw new Error("the machine's key is not its label's");
    const e = field("e", POINT_LEN);
    const nonce = field("nonce", NONCE_LEN);
    const sig = field("sig", 64);
    const be = new Uint8Array(4);
    new DataView(be.buffer).setUint32(0, channel);
    const transcript = concat(utf8(TRANSCRIPT_TAG), utf8(label), be, this.pub, e, this.nonce, nonce);
    const verifier = await crypto.subtle.importKey("raw", pub as BufferSource, { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    const ok = await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, verifier, sig as BufferSource, transcript as BufferSource);
    if (!ok) throw new Error("the machine's signature does not match the handshake");
    const peer = await crypto.subtle.importKey("raw", e as BufferSource, { name: "ECDH", namedCurve: "P-256" }, false, []);
    const shared = await crypto.subtle.deriveBits({ name: "ECDH", public: peer } as unknown as SubtleCryptoDeriveKeyAlgorithm, this.key.privateKey, 256);
    const hk = await crypto.subtle.importKey("raw", shared, "HKDF", false, ["deriveBits"]);
    const keys = new Uint8Array(
      await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: concat(this.nonce, nonce) as BufferSource, info: utf8(KEYS_INFO) as BufferSource }, hk, 512),
    );
    const aes = (raw: Uint8Array) => crypto.subtle.importKey("raw", raw as BufferSource, "AES-GCM", false, ["encrypt", "decrypt"]);
    // Phone to computer first, then computer to phone.
    return new Sealed(await aes(keys.slice(0, 32)), await aes(keys.slice(32)));
  }
}

/// One sealed channel: AES-256-GCM, a counter per direction.
export class Sealed {
  private readonly out: CryptoKey;
  private readonly in: CryptoKey;
  private sent = 0;
  private opened = 0;

  constructor(out: CryptoKey, inbound: CryptoKey) {
    this.out = out;
    this.in = inbound;
  }

  /// A data frame's payload: the counter, then the ciphertext and its tag.
  async seal(plain: Uint8Array): Promise<Uint8Array> {
    const n = this.sent++;
    const body = await crypto.subtle.encrypt({ name: "AES-GCM", iv: iv(n), additionalData: AAD }, this.out, plain as BufferSource);
    return concat(counter(n), new Uint8Array(body));
  }

  /// The plaintext of the next data frame. Calls must come in the frames' order.
  async open(payload: Uint8Array): Promise<Uint8Array> {
    if (payload.length < 8) throw new Error("a sealed frame too short");
    const n = Number(new DataView(payload.buffer, payload.byteOffset).getBigUint64(0));
    if (n !== this.opened) throw new Error("a sealed frame out of order");
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: iv(n), additionalData: AAD }, this.in, payload.subarray(8) as BufferSource);
    this.opened++;
    return new Uint8Array(plain);
  }
}

const AAD = new Uint8Array([DATA]);

function counter(n: number): Uint8Array {
  const out = new Uint8Array(8);
  new DataView(out.buffer).setBigUint64(0, BigInt(n));
  return out;
}

/// Four zero bytes, then the counter.
function iv(n: number): Uint8Array {
  const out = new Uint8Array(12);
  out.set(counter(n), 4);
  return out;
}

/// Joins the `{part: {body, more}}` pieces a server sends a big message in:
/// a whole message as it came, null while pieces are due, the joined one at
/// the last piece.
export function joiner(): (msg: Record<string, unknown>) => Record<string, unknown> | null {
  let bytes: Uint8Array[] = [];
  return (msg) => {
    const part = msg["part"] as { body?: unknown; more?: unknown } | undefined;
    if (!part) {
      bytes = [];
      return msg;
    }
    const piece = typeof part.body === "string" ? fromB64url(part.body) : null;
    if (!piece) throw new Error("a piece of a message does not read");
    bytes.push(piece);
    if (part.more === true) return null;
    const whole = concat(...bytes);
    bytes = [];
    return JSON.parse(new TextDecoder().decode(whole)) as Record<string, unknown>;
  };
}

// ---- the link to a machine's server ---------------------------------------

/// What the check asks of a machine's server.
export interface Link {
  /// Makes `path` one of the server's folders; its path as the server keeps it.
  addPlace(path: string): Promise<string>;
  /// Runs `command` in a terminal in `place` and returns what it printed once
  /// `until` holds for it.
  run(place: string, command: string, until: (output: string) => boolean): Promise<string>;
  /// Opens the login shell in `place` with no command, as the app does, types
  /// `input` once it has printed something (its prompt), and returns what it
  /// printed once `until` holds for it.
  type(place: string, input: string, until: (output: string) => boolean): Promise<string>;
  /// The text of `path` in `place`.
  readFile(place: string, path: string): Promise<string>;
  close(): void;
}

type Message = Record<string, unknown>;

/// The server answered that it could not read a file (it is missing, say),
/// as opposed to a link that failed.
export class NoFile extends Error {}

/// How long one answer from the server may take.
const ANSWER_MS = 60_000;

/// A device's socket at the machine's door, after the handshake.
export async function openLink(base: string, label: string, session: string, WS: typeof WebSocket = WebSocket): Promise<Link> {
  const url = `${base.replace(/^http/, "ws")}/machines/${label}/ws?page=${hex(crypto.getRandomValues(new Uint8Array(8)))}`;
  // Node's WebSocket sends headers given this way with the upgrade.
  const ws = new (WS as unknown as new (url: string, init: unknown) => WebSocket)(url, { headers: { Authorization: `Bearer ${session}` } });
  ws.binaryType = "arraybuffer";
  const frames: { type: number; payload: Uint8Array }[] = [];
  let waiting: (() => void) | null = null;
  let ended: string | null = null;
  const wakeUp = () => {
    const w = waiting;
    waiting = null;
    w?.();
  };
  ws.addEventListener("message", (ev) => {
    const data = (ev as MessageEvent).data;
    if (typeof data === "string") return;
    const f = parsePhoneFrame(new Uint8Array(data as ArrayBuffer));
    if (f) frames.push(f);
    wakeUp();
  });
  ws.addEventListener("close", (ev) => {
    ended ??= `the socket closed (${(ev as CloseEvent).code} ${(ev as CloseEvent).reason})`;
    wakeUp();
  });
  ws.addEventListener("error", () => {
    ended ??= "the socket failed";
    wakeUp();
  });

  const frame = async (deadline: number): Promise<{ type: number; payload: Uint8Array }> => {
    for (;;) {
      const f = frames.shift();
      if (f) {
        if (f.type === CONTROL) {
          const msg = JSON.parse(new TextDecoder().decode(f.payload)) as Message;
          if (msg["type"] === "bye" || msg["type"] === "limit") throw new Error(`the relay said ${JSON.stringify(msg)}`);
        }
        return f;
      }
      if (ended) throw new Error(ended);
      const left = deadline - Date.now();
      if (left <= 0) throw new Error("nothing came from the machine in time");
      await new Promise<void>((resolve) => {
        const t = setTimeout(resolve, left);
        waiting = () => {
          clearTimeout(t);
          resolve();
        };
      });
    }
  };

  const fail = (e: unknown): never => {
    ws.close(1000, "done");
    throw e;
  };
  // The relay numbers the channel, then the handshake signs it.
  let deadline = Date.now() + ANSWER_MS;
  let channel = 0;
  try {
    while (channel === 0) {
      const f = await frame(deadline);
      if (f.type !== CONTROL) continue;
      const msg = JSON.parse(new TextDecoder().decode(f.payload)) as Message;
      if (msg["type"] === "open" && typeof msg["channel"] === "number") channel = msg["channel"];
    }
  } catch (e) {
    fail(e);
  }
  const hs = await Handshake.begin();
  ws.send(phoneFrame(HELLO, hs.hello()));
  let sealed: Sealed | null = null;
  try {
    while (!sealed) {
      const f = await frame(deadline);
      if (f.type === HELLO) sealed = await hs.finish(f.payload, label, channel);
    }
  } catch (e) {
    fail(e);
  }
  const channelKeys = sealed!;

  const join = joiner();
  let writing = Promise.resolve();
  const send = (msg: Message) => {
    writing = writing.then(async () => ws.send(phoneFrame(DATA, await channelKeys.seal(utf8(JSON.stringify(msg))))));
    return writing;
  };
  /// The next message `pick` takes; others go by. `pick` throws for an error
  /// meant for this request.
  const answer = async <T>(pick: (msg: Message) => T | undefined): Promise<T> => {
    deadline = Date.now() + ANSWER_MS;
    for (;;) {
      const f = await frame(deadline);
      if (f.type !== DATA) continue;
      const msg = join(JSON.parse(new TextDecoder().decode(await channelKeys.open(f.payload))) as Message);
      if (!msg) continue;
      const got = pick(msg);
      if (got !== undefined) return got;
    }
  };

  /// A terminal in `place`, running `command` or else the login shell, with
  /// `input` typed at its first output; what it printed once `until` holds.
  const term = async (place: string, command: string | null, input: string | null, until: (output: string) => boolean): Promise<string> => {
    const id = `check-${hex(crypto.getRandomValues(new Uint8Array(4)))}`;
    await send({ type: "term_open", term: id, place, ...(command === null ? {} : { run: command }), cols: 120, rows: 40 });
    let out = "";
    let typed = input === null;
    try {
      return await answer((m) => {
        if (m["type"] === "error" && m["about"] === "term_open") throw new Error(`the terminal did not open: ${String(m["message"])}`);
        if (m["term"] !== id) return undefined;
        if (m["type"] === "term_exit") throw new Error(`the terminal ended (${String(m["code"])}) after: ${JSON.stringify(out)}`);
        if (m["type"] !== "term_output" || typeof m["data"] !== "string") return undefined;
        const data = atob(m["data"]);
        out += data;
        void send({ type: "term_seen", term: id, at: Number(m["at"] ?? 0) + data.length });
        if (!typed) {
          typed = true;
          void send({ type: "term_input", term: id, data: btoa(input ?? "") });
        }
        return until(out) ? out : undefined;
      });
    } finally {
      await send({ type: "term_close", term: id });
    }
  };

  return {
    async addPlace(path) {
      await send({ type: "add_place", path });
      return answer((m) => {
        if (m["type"] === "place_failed") throw new Error(`the server did not add ${path}: ${String(m["message"])}`);
        return m["type"] === "place_added" && typeof m["path"] === "string" ? m["path"] : undefined;
      });
    },
    async run(place, command, until) {
      return term(place, command, null, until);
    },
    async type(place, input, until) {
      return term(place, null, input, until);
    },
    async readFile(place, path) {
      await send({ type: "read_file", place, path });
      return answer((m) => {
        if (m["type"] !== "file" || m["path"] !== path) return undefined;
        if (typeof m["error"] === "string") throw new NoFile(`the server could not read ${path}: ${m["error"]}`);
        return typeof m["text"] === "string" ? m["text"] : undefined;
      });
    },
    close() {
      ws.close(1000, "done");
    },
  };
}

// ---- the Worker's routes ---------------------------------------------------

/// What the check asks of the Worker, as the machine's owner.
export interface Api {
  /// The account's cloud machines.
  list(): Promise<{ label: string; name: string; running: boolean }[]>;
  /// Makes one and returns its label.
  make(name: string): Promise<string>;
  /// Returns once it runs.
  wake(label: string): Promise<void>;
  /// Whether its server is connected to the relay.
  online(label: string): Promise<boolean>;
  /// Returns once it sleeps, after the snapshot.
  sleep(label: string): Promise<void>;
  state(label: string): Promise<{ running: boolean; snapshot: boolean } | null>;
  remove(label: string): Promise<void>;
}

/// How long one request may take. A wake waits for the container to start.
const REQUEST_MS = 120_000;
/// How long a wake may keep being refused for a reason that passes (the
/// container still starting, a cut connection). The first start pulls the image.
const WAKE_MS = 10 * 60_000;

/// The routes of cloud_machines.ts and machines.ts, with the account's session.
export function workerApi(base: string, session: string, f: typeof fetch = fetch, retryMs = 5000): Api {
  const call = async (method: string, path: string, body?: unknown): Promise<Response> =>
    f(`${base}${path}`, {
      method,
      headers: { Authorization: `Bearer ${session}`, ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(REQUEST_MS),
    });
  const refused = async (what: string, res: Response): Promise<Answered> => {
    const text = await res.text();
    let why = text.slice(0, 300);
    try {
      why = String((JSON.parse(text) as { error?: unknown }).error ?? why);
    } catch {
      // Not JSON: the text as it came.
    }
    return new Answered(`${what} answered ${res.status}: ${why}`, res.status);
  };
  const machines = async (): Promise<{ label: string; name: string; running: boolean; snapshot: boolean }[]> => {
    const res = await call("GET", "/cloud/machines");
    if (!res.ok) throw await refused("GET /cloud/machines", res);
    return (await res.json()) as { label: string; name: string; running: boolean; snapshot: boolean }[];
  };
  return {
    list: machines,
    async make(name) {
      const res = await call("POST", "/cloud/machines", { name });
      if (res.status !== 201) throw await refused("POST /cloud/machines", res);
      return ((await res.json()) as { label: string }).label;
    },
    async wake(label) {
      const until = Date.now() + WAKE_MS;
      for (;;) {
        let last: string;
        try {
          const res = await call("POST", `/cloud/machines/${label}/wake`);
          if (res.ok) {
            await res.body?.cancel();
            return;
          }
          const e = await refused("the wake", res);
          // A 4xx is an answer: a limit, a missing flag, no such machine.
          // So is a Worker without containers, which waiting does not change.
          if (res.status < 500 || e.message.includes("not set up here")) throw e;
          last = e.message;
        } catch (e) {
          if (e instanceof Answered) throw e;
          last = message(e);
        }
        if (Date.now() > until) throw new Error(`it did not start in ${WAKE_MS / 60_000} minutes; last: ${last}`);
        await pause(retryMs);
      }
    },
    async online(label) {
      const res = await call("GET", "/machines");
      if (!res.ok) throw await refused("GET /machines", res);
      const list = (await res.json()) as { label: string; online: boolean }[];
      return list.some((m) => m.label === label && m.online);
    },
    async sleep(label) {
      const res = await call("POST", `/cloud/machines/${label}/sleep`);
      if (res.status !== 204) throw await refused("the sleep", res);
    },
    async state(label) {
      return (await machines()).find((m) => m.label === label) ?? null;
    },
    async remove(label) {
      const res = await call("DELETE", `/cloud/machines/${label}`);
      // Gone already is what a removal wants.
      if (res.status !== 204 && res.status !== 404) throw await refused("the removal", res);
    },
  };
}

/// The Worker's answer to a request it did not do, with its status. A
/// request that got no answer (a timeout, a dropped connection) throws
/// something else.
export class Answered extends Error {
  readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.status = status;
  }
}

function pause(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

// ---- the check -------------------------------------------------------------

export type Result = { ok: true; kept?: { label: string; nonce: string } } | { ok: false; step: string; error: string };

/// What the server prints for the check: its version and machine/update's
/// status. On the first wake after a release the version is the one before:
/// the update stages the new one for the next start. The end mark is printed
/// in two halves, so the terminal's echo of the command never passes for it.
const VERSIONS =
  `printf 'server %s\\n' "$(arakun-server --version)"; printf 'update %s\\n' "$(cat /var/opt/arakun/update.json 2>/dev/null || echo none)"; printf '%s-%s\\n' end versions`;

/// The one folder of /work the sandbox step lets bubblewrap write.
const BOX = `${PLACE}/arakun-check-sandbox`;
/// Written from inside the sandbox when it leaks; removed after the step.
const OUTSIDE = "arakun-check-outside";

/// Inside the sandbox: which writes work and how much of /run is left. No
/// single quotes: SANDBOX puts it in a pair.
const INSIDE =
  `w() { if touch "$1" 2>/dev/null; then echo yes; else echo no; fi; }; ` +
  `printf "%s-%s here=%s tmp=%s work=%s home=%s run=%s\\n" sandbox says "$(w ./x)" "$(w /tmp/x)" "$(w ${PLACE}/${OUTSIDE})" "$(w "$HOME/${OUTSIDE}")" "$(ls -A /run | wc -l | tr -d \" \")"`;

/// bubblewrap as a sandboxed agent gets it: through machine/run as `agent`
/// (ARAKUN_BWRAP), with the core of the arguments core/src/agent/sandbox.rs
/// gives it. The end mark comes however bwrap ends, so a failure shows what
/// it printed rather than a timeout.
const SANDBOX = [
  `mkdir -p ${BOX}`,
  `/opt/arakun/bin/sandbox --die-with-parent --new-session --unshare-pid --unshare-ipc --unshare-uts --unshare-cgroup-try ` +
    `--ro-bind / / --dev /dev --proc /proc --tmpfs /run --tmpfs /tmp --bind ${BOX} ${BOX} --chdir ${BOX} -- sh -c '${INSIDE}' 2>&1`,
  `rm -rf ${BOX} ${PLACE}/${OUTSIDE} "$HOME/${OUTSIDE}"`,
  `printf '%s-%s\\n' sandbox done`,
].join("; ");

/// What the sandbox must allow and refuse, as INSIDE prints it.
const CONFINED = { here: "yes", tmp: "yes", work: "no", home: "no", run: "0" };

/// Reads what the sandbox step printed; throws when the sandbox did not run
/// or let something through.
export function confined(out: string): string {
  const said = /sandbox-says (here=\S+ tmp=\S+ work=\S+ home=\S+ run=\S+)/.exec(out);
  if (!said) throw new Error(`bubblewrap did not run: ${JSON.stringify(out.replace(/\r/g, "").trim().slice(-300))}`);
  const got = Object.fromEntries(said[1]!.split(" ").map((kv) => kv.split("=") as [string, string]));
  const wrong = Object.entries(CONFINED)
    .filter(([k, v]) => got[k] !== v)
    .map(([k, v]) => `${k}=${got[k]} (want ${v})`);
  if (wrong.length) throw new Error(`the sandbox is not an agent's: ${wrong.join(", ")}`);
  return said[1]!;
}

export interface Deps {
  api: Api;
  /// A link to the machine's server, after the handshake.
  connect(label: string): Promise<Link>;
  log(line: string): void;
  /// Between two looks at whether the machine is online. 0 in the tests.
  pollMs?: number;
  /// Aborted when the check is stopped from outside; the machine still goes.
  signal?: AbortSignal;
  /// Half of a check across a deploy: `before` keeps the machine asleep with
  /// the file; `after` wakes the kept one and expects the file to hold the
  /// nonce `before` wrote, or, when null, the disk to have started empty.
  across?: "before" | { after: string | null };
}

/// How long the server may take to dial the relay after a start.
const ONLINE_MS = 3 * 60_000;

/// Runs the check and says where it failed. Whatever happens, the machine it
/// made is removed; a removal that fails fails the check.
export async function check(deps: Deps): Promise<Result> {
  const { api, log } = deps;
  const poll = deps.pollMs ?? 2000;
  const nonce = `arakun-check-${hex(crypto.getRandomValues(new Uint8Array(8)))}`;
  let failed: { step: string; error: string } | null = null;
  let label: string | null = null;
  let makeError: unknown = null;
  let kept = false;
  const across = deps.across;

  /// `stoppable` false lets the step finish after a stop, for one whose
  /// result the cleanup needs.
  const step = async <T>(name: string, run: () => Promise<T>, stoppable = true): Promise<T> => {
    const t0 = Date.now();
    try {
      const out = await (stoppable ? Promise.race([run(), stopped(deps.signal)]) : run());
      log(`ok   ${name}  (${Math.round((Date.now() - t0) / 1000)} s)`);
      return out;
    } catch (e) {
      if (name === "make") makeError = e;
      log(`FAIL ${name}: ${message(e)}`);
      failed = { step: name, error: message(e) };
      throw e;
    }
  };
  const online = async (l: string) => {
    const until = Date.now() + ONLINE_MS;
    while (!(await api.online(l))) {
      if (deps.signal?.aborted) throw new Error("stopped");
      if (Date.now() > until) throw new Error(`its server did not reach the relay in ${ONLINE_MS / 1000} s`);
      await pause(poll);
    }
  };
  const linked = async <T>(l: string, use: (link: Link) => Promise<T>): Promise<T> => {
    const link = await deps.connect(l);
    try {
      return await use(link);
    } finally {
      link.close();
    }
  };

  const server = (l: string) =>
    step("the server", () =>
      linked(l, async (link) => {
        const out = await link.run(PLACE, VERSIONS, (o) => o.includes("end-versions"));
        for (const line of out.split(/\r?\n/)) if (/^(server|update) /.test(line)) log(`     ${line}`);
      }),
    );

  if (across !== undefined && across !== "before") {
    try {
      label = await step("find the kept machine", async () => {
        const found = (await api.list()).filter((m) => m.name === CHECK_NAME);
        if (found.length !== 1) throw new Error(`${found.length} machines are named ${CHECK_NAME}; run the check with --before-deploy first`);
        if (found[0]!.running) throw new Error(`${found[0]!.label} is awake: it may be another check's`);
        return found[0]!.label;
      });
      const l = label;
      await step("wake from the snapshot", async () => {
        await api.wake(l);
        await online(l);
      });
      await server(l);
      if (across.after === null) {
        await step("find the file gone", () =>
          linked(l, async (link) => {
            const text = await link.readFile(PLACE, FILE).catch((e: unknown) => {
              if (e instanceof NoFile) return null;
              throw e;
            });
            if (text !== null) throw new Error(`${FILE} is still there: the disk was kept`);
          }),
        );
      } else {
        const nonce = across.after;
        await step("find the file", () =>
          linked(l, async (link) => {
            const text = await link.readFile(PLACE, FILE);
            if (text.trim() !== nonce) throw new Error(`${FILE} holds ${JSON.stringify(text.slice(0, 100))}, not ${nonce}`);
          }),
        );
      }
    } catch {
      // Named in `failed` by the step; the machine goes below.
    } finally {
      const t0 = Date.now();
      try {
        if (label !== null) {
          await api.remove(label);
          log(`ok   remove  (${Math.round((Date.now() - t0) / 1000)} s)`);
        }
      } catch (e) {
        log(`FAIL remove: ${message(e)}`);
        failed ??= { step: "remove", error: message(e) };
      }
    }
    const f = failed as { step: string; error: string } | null;
    return f ? { ok: false, ...f } : { ok: true };
  }

  try {
    await step("remove an earlier check's machine", async () => {
      for (const m of await api.list()) {
        if (m.name !== CHECK_NAME) continue;
        // An awake one may be another check's, still running: two checks at
        // once would take each other's machine away.
        if (m.running) throw new Error(`${m.label} is awake: another check may be running; it sleeps after 15 idle minutes`);
        await api.remove(m.label);
      }
    });
    // Not stopped halfway: a make left running could finish after the
    // cleanup, and its machine would stay. The next step sees the stop.
    label = await step("make", () => api.make(CHECK_NAME), false);
    const l = label;
    await step("wake", async () => {
      await api.wake(l);
      await online(l);
    });
    await server(l);
    await step("run a command", () =>
      linked(l, async (link) => {
        const place = await link.addPlace(PLACE);
        // What it prints is read back from the file, so the echo of the
        // command line itself never passes for it.
        const wrote = `wrote ${nonce}`;
        await link.run(place, `printf '%s\\n' ${nonce} > ${FILE} && printf 'wrote %s\\n' "$(cat ${FILE})"`, (out) => out.includes(wrote));
      }),
    );
    // Agents run sandboxed by default here: bubblewrap needs user namespaces,
    // which a kernel or image change can take away (cloud/README.md, Users).
    await step("run in the sandbox", () =>
      linked(l, async (link) => {
        log(`     ${confined(await link.run(PLACE, SANDBOX, (out) => out.includes("sandbox-done")))}`);
      }),
    );
    // The terminal the app opens: the login shell with no command, typed
    // into. One that ran a command can still stall here (a blank tab).
    await step("type in a terminal", () =>
      linked(l, async (link) => {
        // In two halves, as above, so the echo of the line never passes for it.
        const typed = `typed-${nonce}`;
        await link.type(PLACE, `printf '%s-%s\\n' typed ${nonce}\n`, (out) => out.includes(typed));
      }),
    );
    await step("sleep", async () => {
      await api.sleep(l);
      const s = await api.state(l);
      if (!s) throw new Error("the machine is gone");
      if (s.running) throw new Error("it still runs");
      if (!s.snapshot) throw new Error("it has no snapshot");
    });
    if (across === "before") {
      kept = true;
      return { ok: true, kept: { label: l, nonce } };
    }
    await step("wake from the snapshot", async () => {
      await api.wake(l);
      await online(l);
    });
    await step("find the file", () =>
      linked(l, async (link) => {
        const text = await link.readFile(PLACE, FILE);
        if (text.trim() !== nonce) throw new Error(`${FILE} holds ${JSON.stringify(text.slice(0, 100))}, not ${nonce}`);
      }),
    );
  } catch {
    // Named in `failed` by the step; the machine goes below.
  } finally {
    // Not raced against the signal: the machine must go however the check
    // stops. A make that got no answer, or a 5xx, may still have made one:
    // it is found by its name. One the Worker refused with a 4xx made none,
    // and a machine of that name is then another run's.
    const t0 = Date.now();
    try {
      const made = kept ? [] : label !== null ? [label] : failedAt(failed) === "make" && !(makeError instanceof Answered && makeError.status < 500) ? (await api.list()).filter((m) => m.name === CHECK_NAME).map((m) => m.label) : [];
      for (const l of made) await api.remove(l);
      if (made.length) log(`ok   remove  (${Math.round((Date.now() - t0) / 1000)} s)`);
    } catch (e) {
      log(`FAIL remove: ${message(e)}`);
      failed ??= { step: "remove", error: message(e) };
    }
  }
  const f = failed as { step: string; error: string } | null;
  return f ? { ok: false, ...f } : { ok: true };
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/// The step a failure names, read through a function so the type checker
/// does not narrow `failed` to what it was before the steps ran.
function failedAt(failed: { step: string } | null): string | null {
  return failed?.step ?? null;
}

/// Never resolves; rejects when the signal aborts.
function stopped(signal: AbortSignal | undefined): Promise<never> {
  return new Promise((_, reject) => {
    if (!signal) return;
    if (signal.aborted) reject(new Error("stopped"));
    signal.addEventListener("abort", () => reject(new Error("stopped")), { once: true });
  });
}
