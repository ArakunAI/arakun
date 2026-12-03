// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import { check, CHECK_NAME, Handshake, joiner, type Api, type Link } from "../scripts/machine_check";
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
function fakes(opts: { failAt?: string; leftovers?: string[]; file?: string } = {}) {
  const calls: string[] = [];
  let wrote: string | null = null;
  const fail = (what: string) => {
    if (opts.failAt === what) throw new Error(`${what} broke`);
  };
  const api: Api = {
    async list() {
      calls.push("list");
      return (opts.leftovers ?? []).map((label) => ({ label, name: CHECK_NAME }));
    },
    async make(name) {
      calls.push(`make ${name}`);
      fail("make");
      return "newlabelnewlabel";
    },
    async wake(label) {
      calls.push(`wake ${label}`);
      fail("wake");
    },
    async online(label) {
      calls.push(`online ${label}`);
      return true;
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
    },
  };
  const connect = async (label: string): Promise<Link> => {
    calls.push(`connect ${label}`);
    return {
      async addPlace(path) {
        return path;
      },
      async run(_place, command) {
        fail("run");
        const nonce = /arakun-check-[0-9a-f]+/.exec(command)![0];
        wrote = nonce;
        return `wrote ${nonce}\n`;
      },
      async readFile() {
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
      "ok   run a command",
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
});
