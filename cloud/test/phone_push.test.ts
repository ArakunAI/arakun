// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Teams notices the Worker sends to the apps itself (src/phone_push.ts,
// src/webpush.ts): the subscription route, what a message in a channel sends
// to Apple, a cloud environment that needs the keychain, and what the phone
// can read of them.
import { env } from "cloudflare:test";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { forgetTokens } from "../src/push";
import { b64url, fromB64url, utf8 } from "../src/util";
import { sealPush } from "../src/webpush";
import { tellKeychain } from "../src/phone_push";
import { as, call, github, signIn } from "./helpers";
import { join, message, openChannel, openEvents, team, type Member, type TeamSetup, type User } from "./clients";

const ORIGIN = "https://teams.test";

/// What Apple was sent, and how it answers next.
let apple: { req: Request; body: { e: string } }[] = [];
let answer: () => Response = () => new Response(null, { status: 200 });

beforeEach(() => {
  forgetTokens();
  apple = [];
  answer = () => new Response(null, { status: 200 });
  // Over the fake GitHub of setup.ts, which still takes everything else.
  const inner = vi.mocked(globalThis.fetch).getMockImplementation()!;
  vi.mocked(globalThis.fetch).mockImplementation(async (input, init) => {
    const req = new Request(input, init);
    if (!req.url.startsWith("https://api.push.apple.com/") && !req.url.startsWith("https://api.sandbox.push.apple.com/")) return inner(input, init);
    apple.push({ req, body: await req.json<{ e: string }>() });
    return answer();
  });
});

/// A phone's Web Push keys, as the apps make them.
interface Keys {
  pair: CryptoKeyPair;
  p256dh: Uint8Array;
  auth: Uint8Array;
}

async function phoneKeys(): Promise<Keys> {
  const pair = (await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])) as CryptoKeyPair;
  const p256dh = new Uint8Array((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
  return { pair, p256dh, auth: crypto.getRandomValues(new Uint8Array(16)) };
}

async function hkdf(salt: Uint8Array, ikm: Uint8Array, info: string | Uint8Array, length: number): Promise<Uint8Array> {
  const key = await crypto.subtle.importKey("raw", ikm as BufferSource, "HKDF", false, ["deriveBits"]);
  const i = typeof info === "string" ? utf8(info) : info;
  return new Uint8Array(await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: salt as BufferSource, info: i as BufferSource }, key, length * 8));
}

/// Opens a notice as the phone does (RFC 8291, read from the RFC rather than
/// from src/webpush.ts).
async function open(keys: Keys, body: Uint8Array): Promise<string> {
  const salt = body.slice(0, 16);
  const rs = new DataView(body.buffer, body.byteOffset).getUint32(16);
  const idlen = body[20]!;
  const senderPub = body.slice(21, 21 + idlen);
  const ct = body.slice(21 + idlen);
  expect(rs).toBe(4096);
  expect(idlen).toBe(65);
  const theirs = await crypto.subtle.importKey("raw", senderPub as BufferSource, { name: "ECDH", namedCurve: "P-256" }, false, []);
  const ecdh = { name: "ECDH", public: theirs } as unknown as SubtleCryptoDeriveKeyAlgorithm;
  const shared = new Uint8Array(await crypto.subtle.deriveBits(ecdh, keys.pair.privateKey, 256));
  const info = new Uint8Array([...utf8("WebPush: info\0"), ...keys.p256dh, ...senderPub]);
  const ikm = await hkdf(keys.auth, shared, info, 32);
  const cek = await hkdf(salt, ikm, "Content-Encoding: aes128gcm\0", 16);
  const nonce = await hkdf(salt, ikm, "Content-Encoding: nonce\0", 12);
  const key = await crypto.subtle.importKey("raw", cek as BufferSource, "AES-GCM", false, ["decrypt"]);
  const plain = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv: nonce as BufferSource }, key, ct as BufferSource));
  expect(plain[plain.length - 1]).toBe(2);
  return new TextDecoder().decode(plain.slice(0, -1));
}

/// A session of the iOS app for an account that has one already.
async function phoneOf(u: User): Promise<string> {
  // `/me` names the account; sign-in takes the GitHub user.
  const id = github.accounts.get(u.login.toLowerCase())!.id;
  const got = await signIn(id, u.login, `gho_phone_${id}_${crypto.randomUUID()}`, { kind: "ios" });
  return got.session;
}

function token(n: number): string {
  return n.toString(16).padStart(2, "0").repeat(32);
}

function subscribe(session: string, keys: Keys, endpoint = `${ORIGIN}/push/v1/apns/${token(1)}`, extra: Record<string, unknown> = {}): Promise<Response> {
  const body = { endpoint, keys: { p256dh: b64url(keys.p256dh), auth: b64url(keys.auth) }, ...extra };
  return call("PUT", "/push/subscription", { ...as(session), "Content-Type": "application/json" }, JSON.stringify(body));
}

async function rows(): Promise<{ account_id: number; service: string; token: string }[]> {
  return (await env.DB.prepare("SELECT account_id, service, token FROM phone_push ORDER BY token").all<{ account_id: number; service: string; token: string }>()).results;
}

/// Sends a message as the member and waits for its ack.
async function send(t: TeamSetup, from: Member, text: string): Promise<number> {
  const s = await openChannel(from.user, from.device, t.teamId, t.channelId);
  s.send(await message(t.teamId, t.channelId, from.device, 1, t.keys.get(1)!, text));
  const ack = await s.inbox.next();
  s.ws.close();
  if (typeof ack.seq !== "number") throw new Error(`expected an ack, got ${JSON.stringify(ack)}`);
  return ack.seq;
}

/// Waits for Apple to have been sent `n` notices.
async function told(n: number): Promise<void> {
  for (let i = 0; i < 300 && apple.length < n; i++) await new Promise((r) => setTimeout(r, 10));
  expect(apple).toHaveLength(n);
}

/// Lets background work after a send settle, for checks that nothing went out.
async function settle(): Promise<void> {
  await new Promise((r) => setTimeout(r, 300));
}

describe("the seal", () => {
  it("opens with the phone's key and auth secret, and with nothing else", async () => {
    const keys = await phoneKeys();
    const sealed = await sealPush(keys.p256dh, keys.auth, utf8('{"kind":"teams"}'));
    expect(await open(keys, sealed)).toBe('{"kind":"teams"}');
    const other = await phoneKeys();
    await expect(open({ ...keys, auth: other.auth }, sealed)).rejects.toThrow();
  });
});

describe("the subscription", () => {
  it("keeps an app's endpoint and keys, once per session and per token", async () => {
    const t = await team();
    const phone = await phoneOf(t.owner.user);
    const keys = await phoneKeys();
    expect((await subscribe(phone, keys)).status).toBe(204);
    expect((await subscribe(phone, keys, `${ORIGIN}/push/v1/apns/${token(2)}`)).status).toBe(204);
    expect(await rows()).toEqual([{ account_id: t.owner.user.id, service: "apns", token: token(2) }]);
    // Another session with the same token takes it over.
    const again = await phoneOf(t.owner.user);
    expect((await subscribe(again, keys, `${ORIGIN}/push/v1/apns/${token(2)}`)).status).toBe(204);
    expect(await rows()).toHaveLength(1);
    expect((await call("DELETE", "/push/subscription", as(again))).status).toBe(204);
    expect(await rows()).toEqual([]);
  });

  it("goes with the session when the app signs out", async () => {
    const t = await team();
    const phone = await phoneOf(t.owner.user);
    expect((await subscribe(phone, await phoneKeys())).status).toBe(204);
    expect((await call("POST", "/auth/logout", as(phone))).status).toBe(204);
    expect(await rows()).toEqual([]);
  });

  it("refuses the desktop, a stranger's endpoint and keys that are not keys", async () => {
    const t = await team();
    const keys = await phoneKeys();
    expect((await subscribe(t.owner.user.session, keys)).status).toBe(403);
    expect((await subscribe("nobody", keys)).status).toBe(401);
    const phone = await phoneOf(t.owner.user);
    for (const endpoint of [
      `https://fcm.googleapis.com/fcm/send/abc`,
      `https://evil.test/push/v1/apns/${token(1)}`,
      `${ORIGIN}/push/v1/apns/not-hex`,
      `${ORIGIN}/push/v1/apns/${token(1)}?x=1`,
    ]) {
      expect((await subscribe(phone, keys, endpoint)).status).toBe(400);
    }
    const bad = { ...keys, p256dh: new Uint8Array(65).fill(4) };
    expect((await subscribe(phone, bad)).status).toBe(400);
    expect((await subscribe(phone, { ...keys, auth: new Uint8Array(8) })).status).toBe(400);
    expect((await call("GET", "/push/subscription", as(phone))).status).toBe(405);
    expect(await rows()).toEqual([]);
  });
});

describe("a cloud environment that lost its secrets", () => {
  const LABEL = "abcdefghijklmnop";

  it("tells the owner's phones that take it, sealed, and no one else's", async () => {
    const t = await team();
    const m = await join(t);
    const keys = await phoneKeys();
    const takes = { kinds: ["keychain", "later"] };
    expect((await subscribe(await phoneOf(t.owner.user), keys, `${ORIGIN}/push/v1/apns/${token(1)}`, takes)).status).toBe(204);
    // An app from before this notice, and another account.
    expect((await subscribe(await phoneOf(t.owner.user), await phoneKeys(), `${ORIGIN}/push/v1/apns/${token(2)}`)).status).toBe(204);
    expect((await subscribe(await phoneOf(m.user), await phoneKeys(), `${ORIGIN}/push/v1/apns/${token(3)}`, takes)).status).toBe(204);
    await tellKeychain(env, t.owner.user.id, LABEL, "lumen");
    expect(apple).toHaveLength(1);
    const { req, body } = apple[0]!;
    expect(req.url).toBe(`https://api.push.apple.com/3/device/${token(1)}`);
    expect(req.headers.get("apns-priority")).toBe("10");
    expect(req.headers.get("apns-collapse-id")).toMatch(/^keychain:[0-9a-f]{32}$/);
    expect(JSON.stringify(body)).not.toContain("lumen");
    expect(JSON.parse(await open(keys, fromB64url(body.e)!))).toEqual({ kind: "keychain", environment: LABEL, title: "lumen needs your keychain", body: "Open Arakun to unlock it." });
  });

  it("leaves Teams out for an app that takes only this one", async () => {
    const t = await team();
    const m = await join(t);
    expect((await subscribe(await phoneOf(m.user), await phoneKeys(), undefined, { kinds: ["keychain"] })).status).toBe(204);
    await send(t, t.owner, "one");
    await settle();
    expect(apple).toEqual([]);
    expect((await subscribe(await phoneOf(m.user), await phoneKeys(), undefined, { kinds: "keychain" })).status).toBe(400);
  });
});

describe("a message in a channel", () => {
  it("tells the other members' phones which channel moved, sealed, and not the sender's", async () => {
    const t = await team();
    const m = await join(t);
    const memberKeys = await phoneKeys();
    expect((await subscribe(await phoneOf(m.user), memberKeys, `${ORIGIN}/push/v1/apns-sandbox/${token(7)}`)).status).toBe(204);
    expect((await subscribe(await phoneOf(t.owner.user), await phoneKeys(), `${ORIGIN}/push/v1/apns/${token(8)}`)).status).toBe(204);
    expect(await send(t, t.owner, "a secret plan")).toBe(1);
    await told(1);
    await settle();
    expect(apple).toHaveLength(1);
    const { req, body } = apple[0]!;
    expect(req.url).toBe(`https://api.sandbox.push.apple.com/3/device/${token(7)}`);
    // Apple reads the collapse key in the clear: a hash, not the channel id.
    const collapse = req.headers.get("apns-collapse-id")!;
    expect(collapse).toMatch(/^teams:[0-9a-f]{32}$/);
    expect(collapse).not.toContain(t.channelId);
    expect(req.headers.get("apns-priority")).toBe("5");
    expect(JSON.stringify(body)).not.toContain("secret");
    const notice = JSON.parse(await open(memberKeys, fromB64url(body.e)!));
    expect(notice).toEqual({ kind: "teams", team_id: t.teamId, channel_id: t.channelId, seq: 1 });
  });

  it("tells a phone once while the channel is busy", async () => {
    const t = await team();
    const m = await join(t);
    expect((await subscribe(await phoneOf(m.user), await phoneKeys())).status).toBe(204);
    await send(t, t.owner, "one");
    await told(1);
    await send(t, t.owner, "two");
    await send(t, t.owner, "three");
    await settle();
    expect(apple).toHaveLength(1);
  });

  it("tries again on the next message when Apple did not take the last", async () => {
    const t = await team();
    const m = await join(t);
    expect((await subscribe(await phoneOf(m.user), await phoneKeys())).status).toBe(204);
    answer = () => new Response(null, { status: 503 });
    await send(t, t.owner, "one");
    await told(1);
    await settle();
    answer = () => new Response(null, { status: 200 });
    await send(t, t.owner, "two");
    await told(2);
    await send(t, t.owner, "three");
    await settle();
    expect(apple).toHaveLength(2);
  });

  it("leaves a member alone whose computer is on", async () => {
    const t = await team();
    const on = await join(t);
    expect((await subscribe(await phoneOf(on.user), await phoneKeys(), `${ORIGIN}/push/v1/apns/${token(3)}`)).status).toBe(204);
    const ev = await openEvents(on.user, `/teams/${t.teamId}/events`);
    await send(t, t.owner, "one");
    expect(await ev.inbox.next()).toMatchObject({ type: "head", seq: 1 });
    await settle();
    expect(apple).toEqual([]);
    ev.ws.close();
  });

  it("forgets a phone Apple says is gone", async () => {
    const t = await team();
    const m = await join(t);
    expect((await subscribe(await phoneOf(m.user), await phoneKeys())).status).toBe(204);
    answer = () => Response.json({ reason: "Unregistered" }, { status: 410 });
    await send(t, t.owner, "one");
    await told(1);
    for (let i = 0; i < 100 && (await rows()).length > 0; i++) await new Promise((r) => setTimeout(r, 10));
    expect(await rows()).toEqual([]);
  }, 20_000);
});
