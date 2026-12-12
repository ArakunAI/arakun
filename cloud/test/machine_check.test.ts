// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import { Answered, check, CHECK_NAME, confined, Handshake, joiner, NoFile, workerApi, type Api, type Link } from "../scripts/machine_check";
import { b64url, concat, fromB64url, utf8 } from "../src/relay/frames";
import { labelOf } from "../src/relay/label";

const CHANNEL = 7;

/// The computer's half of the handshake, written here from the protocol rather
/// than taken from the script, so the two halves check each other.
async function computer(identity: CryptoKeyPair, hello: Uint8Array, channel: number) {
  const h = JSON.parse(new TextDecoder().decode(hello)) as { v: number; e: string; nonce: string };
  const ePhone = fromB64url(h.e)!;
  const nPhone = fromB64url(h.nonce)!;
  const eph = (await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])) as CryptoKeyPair;
  const ePc = new Uint8Array((await crypto.subtle.exportKey("raw", eph.publicKey)) as ArrayBuffer);
  const nPc = crypto.getRandomValues(new Uint8Array(16));
  const pub = new Uint8Array((await crypto.subtle.exportKey("raw", identity.publicKey)) as ArrayBuffer);
  const label = await labelOf(pub);
  const be = new Uint8Array(4);
  new DataView(be.buffer).setUint32(0, channel);
  const transcript = concat(utf8("arakun-phone-v1"), utf8(label), be, ePhone, ePc, nPhone, nPc);
  const sig = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, identity.privateKey, transcript));
  const peer = await crypto.subtle.importKey("raw", ePhone, { name: "ECDH", namedCurve: "P-256" }, false, []);
  const shared = await crypto.subtle.deriveBits({ name: "ECDH", public: peer } as unknown as SubtleCryptoDeriveKeyAlgorithm, eph.privateKey, 256);
  const hk = await crypto.subtle.importKey("raw", shared, "HKDF", false, ["deriveBits"]);
  const keys = new Uint8Array(
    await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: concat(nPhone, nPc), info: utf8("arakun-phone-v1 keys") }, hk, 512),
  );
  const aes = (raw: Uint8Array) => crypto.subtle.importKey("raw", raw, "AES-GCM", false, ["encrypt", "decrypt"]);
  const toPc = await aes(keys.slice(0, 32));
  const toPhone = await aes(keys.slice(32));
  const iv = (n: number) => {
    const out = new Uint8Array(12);
    new DataView(out.buffer).setBigUint64(4, BigInt(n));
    return out;
  };
  let sent = 0;
  const reply = utf8(JSON.stringify({ v: 1, pub: b64url(pub), e: b64url(ePc), nonce: b64url(nPc), sig: b64url(sig), arakun: "test" }));
  return {
    label,
    reply,
    async seal(plain: Uint8Array): Promise<Uint8Array> {
      const n = sent++;
      const head = new Uint8Array(8);
      new DataView(head.buffer).setBigUint64(0, BigInt(n));
      const body = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv: iv(n), additionalData: new Uint8Array([2]) }, toPhone, plain));
      return concat(head, body);
    },
    async open(payload: Uint8Array): Promise<Uint8Array> {
      const n = Number(new DataView(payload.buffer, payload.byteOffset).getBigUint64(0));
      return new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv: iv(n), additionalData: new Uint8Array([2]) }, toPc, payload.subarray(8)));
    },
  };
}

async function identity(): Promise<CryptoKeyPair> {
  return (await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
}

describe("the sealed link to a machine's server", () => {
  it("agrees on keys with the computer and talks both ways", async () => {
    const me = await identity();
    const phone = await Handshake.begin();
    const pc = await computer(me, phone.hello(), CHANNEL);
    const session = await phone.finish(pc.reply, pc.label, CHANNEL);
    const sealed = await session.seal(utf8("from the check"));
    expect(new TextDecoder().decode(await pc.open(sealed))).toBe("from the check");
    expect([...sealed.subarray(0, 8)]).toEqual([0, 0, 0, 0, 0, 0, 0, 0]);
    expect(new TextDecoder().decode(await session.open(await pc.seal(utf8("one"))))).toBe("one");
    expect(new TextDecoder().decode(await session.open(await pc.seal(utf8("two"))))).toBe("two");
  });

  it("refuses a computer that is not the machine it made", async () => {
    const phone = await Handshake.begin();
    const pc = await computer(await identity(), phone.hello(), CHANNEL);
    await expect(phone.finish(pc.reply, "aaaaaaaaaaaaaaaa", CHANNEL)).rejects.toThrow(/label/);
  });

  it("refuses a handshake signed for another channel", async () => {
    const phone = await Handshake.begin();
    const pc = await computer(await identity(), phone.hello(), CHANNEL + 1);
    await expect(phone.finish(pc.reply, pc.label, CHANNEL)).rejects.toThrow(/signature/);
  });

  it("refuses a frame out of order", async () => {
    const me = await identity();
    const phone = await Handshake.begin();
    const pc = await computer(me, phone.hello(), CHANNEL);
    const session = await phone.finish(pc.reply, pc.label, CHANNEL);
    await pc.seal(utf8("lost"));
    await expect(session.open(await pc.seal(utf8("second")))).rejects.toThrow(/order/);
  });
});

describe("joining a message sent in pieces", () => {
  it("passes a whole message and joins pieces", () => {
    const join = joiner();
    expect(join({ type: "inbox" })).toEqual({ type: "inbox" });
    const text = JSON.stringify({ type: "file", text: "hello" });
    const bytes = utf8(text);
    expect(join({ part: { body: b64url(bytes.subarray(0, 5)), more: true } })).toBeNull();
    expect(join({ part: { body: b64url(bytes.subarray(5)), more: false } })).toEqual({ type: "file", text: "hello" });
  });
});

/// A Worker and a machine that do what they are told, and remember it.
function fakes(
  opts: { failAt?: string; leftovers?: string[]; awake?: string; file?: string | null; offlineLooks?: number; onWake?: () => void; sandbox?: string } = {},
) {
  const calls: string[] = [];
  const machines = [...(opts.leftovers ?? [])];
  let offline = opts.offlineLooks ?? 0;
  let wrote: string | null = null;
  const fail = (what: string) => {
    if (opts.failAt === what) throw new Error(`${what} broke`);
  };
  const api: Api = {
    async list() {
      calls.push("list");
      return machines.map((label) => ({ label, name: CHECK_NAME, running: label === opts.awake }));
    },
    async make(name) {
      calls.push(`make ${name}`);
      fail("make");
      if (opts.failAt === "make refused") {
        machines.push("otherrunsmachine");
        throw new Answered("POST /cloud/machines answered 409: an account has at most 1 cloud machine", 409);
      }
      if (opts.failAt === "make 500") {
        machines.push("newlabelnewlabel");
        throw new Answered("POST /cloud/machines answered 500: internal error", 500);
      }
      machines.push("newlabelnewlabel");
      // Made, but the answer never came back.
      fail("make's answer");
      return "newlabelnewlabel";
    },
    async wake(label) {
      calls.push(`wake ${label}`);
      opts.onWake?.();
      fail("wake");
    },
    async online(label) {
      calls.push(`online ${label}`);
      return offline-- <= 0;
    },
    async sleep(label) {
      calls.push(`sleep ${label}`);
      fail("sleep");
    },
    async state(label) {
      calls.push(`state ${label}`);
      return { running: false, snapshot: true };
    },
    async remove(label) {
      calls.push(`remove ${label}`);
      fail("remove");
      machines.splice(machines.indexOf(label), 1);
    },
  };
  const connect = async (label: string): Promise<Link> => {
    calls.push(`connect ${label}`);
    return {
      async addPlace(path) {
        return path;
      },
      async run(_place, command) {
        if (command.includes("arakun-server --version")) {
          fail("server");
          return 'server arakun-server 0.36.0\nupdate {"server":"v0.36.0","error":null}\nend-versions\n';
        }
        if (command.includes("/opt/arakun/bin/sandbox")) {
          fail("sandbox");
          return opts.sandbox ?? "sandbox-says here=yes tmp=yes work=no home=no run=0\nsandbox-done\n";
        }
        fail("run");
        const nonce = /arakun-check-[0-9a-f]+/.exec(command)![0];
        wrote = nonce;
        return `wrote ${nonce}\n`;
      },
      async type(_place, input, until) {
        fail("type");
        // The shell echoes the line, then prints what it ran.
        const echo = `$ ${input}`;
        if (until(echo)) throw new Error("the echo passed for the output");
        const out = `${echo}typed-${/arakun-check-[0-9a-f]+/.exec(input)![0]}\n`;
        if (!until(out)) throw new Error("nothing came from the machine in time");
        return out;
      },
      async readFile(_place, path) {
        if (opts.file === null) throw new NoFile(`the server could not read ${path}: No such file or directory`);
        return opts.file ?? `${wrote}\n`;
      },
      close() {},
    };
  };
  return { calls, api, connect };
}

describe("the machine check", () => {
  it("makes, wakes, runs, sleeps, wakes from the snapshot, finds the file and removes", async () => {
    const f = fakes();
    const log: string[] = [];
    const result = await check({ api: f.api, connect: f.connect, log: (l) => log.push(l), pollMs: 0 });
    expect(result).toEqual({ ok: true });
    expect(log.filter((l) => l.startsWith("ok")).map((l) => l.replace(/  \(\d+ s\)$/, ""))).toEqual([
      "ok   remove an earlier check's machine",
      "ok   make",
      "ok   wake",
      "ok   the server",
      "ok   run a command",
      "ok   run in the sandbox",
      "ok   type in a terminal",
      "ok   sleep",
      "ok   wake from the snapshot",
      "ok   find the file",
      "ok   remove",
    ]);
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("names the step that failed and still removes the machine", async () => {
    const f = fakes({ failAt: "sleep" });
    const log: string[] = [];
    const result = await check({ api: f.api, connect: f.connect, log: (l) => log.push(l), pollMs: 0 });
    expect(result).toEqual({ ok: false, step: "sleep", error: "sleep broke" });
    expect(log).toContain("FAIL sleep: sleep broke");
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("fails when a terminal with no command does not answer what is typed", async () => {
    const f = fakes({ failAt: "type" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: false, step: "type in a terminal", error: "type broke" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("fails when the sandbox lets an agent write outside its folder", async () => {
    const f = fakes({ sandbox: "sandbox-says here=yes tmp=yes work=yes home=no run=0\nsandbox-done\n" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: false, step: "run in the sandbox", error: "the sandbox is not an agent's: work=yes (want no)" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("fails with what bwrap printed when the sandbox does not start", async () => {
    const f = fakes({ sandbox: "bwrap: No permissions to create new namespace\nsandbox-done\n" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toMatchObject({ ok: false, step: "run in the sandbox" });
    expect((result as { error: string }).error).toContain("No permissions to create new namespace");
  });

  it("fails at finding the file when it is not what was written", async () => {
    const f = fakes({ file: "something else\n" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toMatchObject({ ok: false, step: "find the file" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("fails at remove when the machine will not go", async () => {
    const f = fakes({ failAt: "remove" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: false, step: "remove", error: "remove broke" });
  });

  it("removes nothing it did not make when making fails", async () => {
    const f = fakes({ failAt: "make" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: false, step: "make", error: "make broke" });
    expect(f.calls.some((c) => c.startsWith("remove"))).toBe(false);
  });

  it("first removes a machine an earlier check left behind", async () => {
    const f = fakes({ leftovers: ["oldlabeloldlabel"] });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: true });
    expect(f.calls.indexOf("remove oldlabeloldlabel")).toBeLessThan(f.calls.indexOf(`make ${CHECK_NAME}`));
  });

  it("leaves an awake machine of another check alone and fails", async () => {
    const f = fakes({ leftovers: ["otherlabelother1"], awake: "otherlabelother1" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toMatchObject({ ok: false, step: "remove an earlier check's machine" });
    expect(f.calls.some((c) => c.startsWith("remove") || c.startsWith("make"))).toBe(false);
  });

  it("removes a machine made by a make whose answer was lost", async () => {
    const f = fakes({ failAt: "make's answer" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: false, step: "make", error: "make's answer broke" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("leaves another run's machine alone when the Worker refused the make", async () => {
    const f = fakes({ failAt: "make refused" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toMatchObject({ ok: false, step: "make" });
    expect(f.calls.some((c) => c.startsWith("remove"))).toBe(false);
  });

  it("removes a machine a make that answered 500 may have made", async () => {
    const f = fakes({ failAt: "make 500" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toMatchObject({ ok: false, step: "make" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("lets a make finish after a stop and removes what it made", async () => {
    const stop = new AbortController();
    const f = fakes();
    const make = f.api.make;
    f.api.make = async (name) => {
      stop.abort();
      return make(name);
    };
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0, signal: stop.signal });
    expect(result).toEqual({ ok: false, step: "wake", error: "stopped" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("waits for the server to reach the relay", async () => {
    const f = fakes({ offlineLooks: 2 });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0 });
    expect(result).toEqual({ ok: true });
    expect(f.calls.filter((c) => c.startsWith("online")).length).toBe(4);
  });

  it("still removes the machine when it is stopped from outside", async () => {
    const stop = new AbortController();
    const f = fakes({ onWake: () => stop.abort() });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0, signal: stop.signal });
    expect(result).toEqual({ ok: false, step: "wake", error: "stopped" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });
});

describe("reading the sandbox step", () => {
  it("takes the confined answer and ignores the echo of the command", () => {
    const echo = `$ printf "%s-%s here=%s" sandbox says; printf '%s-%s\\n' sandbox done\r\n`;
    expect(confined(`${echo}sandbox-says here=yes tmp=yes work=no home=no run=0\r\nsandbox-done\r\n`)).toBe("here=yes tmp=yes work=no home=no run=0");
    expect(() => confined(`${echo}sandbox-done\r\n`)).toThrow(/did not run/);
  });

  it("names every answer that is not a sandboxed agent's", () => {
    expect(() => confined("sandbox-says here=no tmp=yes work=no home=yes run=3\n")).toThrow("the sandbox is not an agent's: here=no (want yes), home=yes (want no), run=3 (want 0)");
  });
});

describe("the machine check across a deploy", () => {
  const okSteps = (log: string[]) => log.filter((l) => l.startsWith("ok")).map((l) => l.replace(/  \(\d+ s\)$/, ""));

  it("says which server the machine runs", async () => {
    const f = fakes();
    const log: string[] = [];
    await check({ api: f.api, connect: f.connect, log: (l) => log.push(l), pollMs: 0 });
    expect(log).toContain("     server arakun-server 0.36.0");
    expect(log).toContain('     update {"server":"v0.36.0","error":null}');
  });

  it("before it, writes the file, puts the machine to sleep and keeps it", async () => {
    const f = fakes();
    const log: string[] = [];
    const result = await check({ api: f.api, connect: f.connect, log: (l) => log.push(l), pollMs: 0, across: "before" });
    expect(result).toEqual({ ok: true, kept: { label: "newlabelnewlabel", nonce: expect.stringMatching(/^arakun-check-[0-9a-f]{16}$/) } });
    expect(okSteps(log)).toEqual([
      "ok   remove an earlier check's machine",
      "ok   make",
      "ok   wake",
      "ok   the server",
      "ok   run a command",
      "ok   run in the sandbox",
      "ok   type in a terminal",
      "ok   sleep",
    ]);
    expect(f.calls.some((c) => c.startsWith("remove"))).toBe(false);
  });

  it("before it, still removes the machine when a step fails", async () => {
    const f = fakes({ failAt: "sleep" });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0, across: "before" });
    expect(result).toEqual({ ok: false, step: "sleep", error: "sleep broke" });
    expect(f.calls.at(-1)).toBe("remove newlabelnewlabel");
  });

  it("after it, wakes the kept machine, finds the file and removes it", async () => {
    const f = fakes({ leftovers: ["keptlabelkeptlab"], file: "arakun-check-0123456789abcdef\n" });
    const log: string[] = [];
    const result = await check({ api: f.api, connect: f.connect, log: (l) => log.push(l), pollMs: 0, across: { after: "arakun-check-0123456789abcdef" } });
    expect(result).toEqual({ ok: true });
    expect(okSteps(log)).toEqual(["ok   find the kept machine", "ok   wake from the snapshot", "ok   the server", "ok   find the file", "ok   remove"]);
    expect(f.calls.some((c) => c.startsWith("make"))).toBe(false);
    expect(f.calls.at(-1)).toBe("remove keptlabelkeptlab");
  });

  it("after it, fails when the file is gone, and still removes the machine", async () => {
    const f = fakes({ leftovers: ["keptlabelkeptlab"], file: null });
    const result = await check({ api: f.api, connect: f.connect, log: () => {}, pollMs: 0, across: { after: "arakun-check-0123456789abcdef" } });
    expect(result).toMatchObject({ ok: false, step: "find the file" });
    expect(f.calls.at(-1)).toBe("remove keptlabelkeptlab");
  });

  it("after a new image, expects the disk to have started empty", async () => {
    const gone = fakes({ leftovers: ["keptlabelkeptlab"], file: null });
    const log: string[] = [];
    expect(await check({ api: gone.api, connect: gone.connect, log: (l) => log.push(l), pollMs: 0, across: { after: null } })).toEqual({ ok: true });
    expect(okSteps(log)).toContain("ok   find the file gone");
    const kept = fakes({ leftovers: ["keptlabelkeptlab"], file: "arakun-check-0123456789abcdef\n" });
    expect(await check({ api: kept.api, connect: kept.connect, log: () => {}, pollMs: 0, across: { after: null } })).toMatchObject({
      ok: false,
      step: "find the file gone",
    });
    expect(kept.calls.at(-1)).toBe("remove keptlabelkeptlab");
    // A link that fails says nothing about the disk.
    const cut = fakes({ leftovers: ["keptlabelkeptlab"] });
    const connect = cut.connect;
    cut.connect = async (label) => ({
      ...(await connect(label)),
      readFile: async () => {
        throw new Error("nothing came from the machine in time");
      },
    });
    expect(await check({ api: cut.api, connect: cut.connect, log: () => {}, pollMs: 0, across: { after: null } })).toMatchObject({
      ok: false,
      step: "find the file gone",
    });
  });

  it("after it, fails when no machine was kept, or the kept one is awake", async () => {
    const none = fakes();
    expect(await check({ api: none.api, connect: none.connect, log: () => {}, pollMs: 0, across: { after: "x" } })).toMatchObject({
      ok: false,
      step: "find the kept machine",
    });
    expect(none.calls.some((c) => c.startsWith("remove") || c.startsWith("make"))).toBe(false);
    const two = fakes({ leftovers: ["keptlabelkeptlab", "otherlabelother1"] });
    expect(await check({ api: two.api, connect: two.connect, log: () => {}, pollMs: 0, across: { after: "x" } })).toMatchObject({
      ok: false,
      step: "find the kept machine",
    });
    const awake = fakes({ leftovers: ["keptlabelkeptlab"], awake: "keptlabelkeptlab" });
    expect(await check({ api: awake.api, connect: awake.connect, log: () => {}, pollMs: 0, across: { after: "x" } })).toMatchObject({
      ok: false,
      step: "find the kept machine",
    });
    expect(awake.calls.some((c) => c.startsWith("remove"))).toBe(false);
  });
});

describe("the Worker's routes for the check", () => {
  /// A fetch that answers from a list, one answer a call, and notes each call.
  function answers(...list: Response[]) {
    const seen: string[] = [];
    const f = (async (url: string, init: RequestInit) => {
      seen.push(`${init.method} ${new URL(url).pathname}`);
      const next = list.shift();
      if (!next) throw new Error("no more answers");
      return next;
    }) as unknown as typeof fetch;
    return { seen, f };
  }

  it("wakes again while the Worker answers 503, and stops at a refusal", async () => {
    const a = answers(Response.json({ error: "starting" }, { status: 503 }), Response.json({ label: "x" }));
    await workerApi("https://w.example", "s", a.f, 0).wake("abc");
    expect(a.seen).toEqual(["POST /cloud/machines/abc/wake", "POST /cloud/machines/abc/wake"]);
    const b = answers(Response.json({ error: "the hours are used", limit: "allowance_used" }, { status: 403 }));
    await expect(workerApi("https://w.example", "s", b.f, 0).wake("abc")).rejects.toThrow("the wake answered 403: the hours are used");
    const c = answers(Response.json({ error: "cloud machines are not set up here" }, { status: 503 }));
    await expect(workerApi("https://w.example", "s", c.f, 0).wake("abc")).rejects.toThrow("the wake answered 503: cloud machines are not set up here");
    expect(c.seen.length).toBe(1);
  });

  it("counts a machine that is gone already as removed", async () => {
    const a = answers(Response.json({ error: "no such cloud machine" }, { status: 404 }), Response.json({ error: "boom" }, { status: 500 }));
    const api = workerApi("https://w.example", "s", a.f, 0);
    await api.remove("abc");
    await expect(api.remove("abc")).rejects.toThrow("the removal answered 500: boom");
  });
});
