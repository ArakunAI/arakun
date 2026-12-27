// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// An account's sealed keychain: what the Worker keeps, who may ask for it and
// that two devices cannot overwrite each other.
import { env } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { newCloudSession } from "../src/auth";
import { MAX_DEVICES, MAX_SEALED, WAIT_DAYS } from "../src/keychain";
import { b64url, DAY, hex, now } from "../src/util";
import { expectJson } from "./clients";
import { ADMIN, as, call, signIn, type SignedIn } from "./helpers";

interface Keys {
  id: string;
  sig_pub: string;
  enc_pub: string;
}

interface State {
  account_id: number;
  keychain: { revision: number; generation: number; sealed: string; recovery: string; updated_at: number } | null;
  devices: (Keys & { name: string; envelope: string | null; created_at: number })[];
}

const bytes = (n: number, fill = 7) => b64url(new Uint8Array(n).fill(fill));

async function newKeys(): Promise<Keys> {
  const point = async () => {
    const pair = (await crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])) as CryptoKeyPair;
    return new Uint8Array((await crypto.subtle.exportKey("raw", pair.publicKey)) as ArrayBuffer);
  };
  const [sig, enc] = [await point(), await point()];
  const both = new Uint8Array([...sig, ...enc]);
  const id = hex(new Uint8Array(await crypto.subtle.digest("SHA-256", both))).slice(0, 32);
  return { id, sig_pub: b64url(sig), enc_pub: b64url(enc) };
}

function send(who: SignedIn, method: string, path: string, body?: unknown): Promise<Response> {
  return call(method, path, { ...as(who.session), "Content-Type": "application/json" }, body === undefined ? undefined : JSON.stringify(body));
}

const read = async (who: SignedIn) => expectJson<State>(await send(who, "GET", "/keychain"), 200);

async function join(who: SignedIn, name = "laptop"): Promise<Keys> {
  const keys = await newKeys();
  await expectJson(await send(who, "POST", "/keychain/devices", { sig_pub: keys.sig_pub, enc_pub: keys.enc_pub, name }), 200);
  return keys;
}

const first = (d: Keys) => ({ revision: 1, generation: 1, sealed: bytes(64, 1), recovery: bytes(200, 2), envelopes: { [d.id]: bytes(200, 3) } });

/// An account with a keychain on one approved device.
async function keychain(githubId: number, login: string): Promise<{ who: SignedIn; device: Keys }> {
  const who = await signIn(githubId, login);
  const device = await join(who);
  await expectJson(await send(who, "PUT", "/keychain", first(device)), 200);
  return { who, device };
}

describe("a keychain", () => {
  it("is empty until a device makes one, and then comes back as it was sent", async () => {
    const who = await signIn(8101, "kc-new");
    expect(await read(who)).toEqual({ account_id: who.account_id, keychain: null, devices: [] });
    const device = await join(who, "Studio");
    expect((await read(who)).devices).toMatchObject([{ id: device.id, name: "Studio", envelope: null }]);
    const answer = await expectJson(await send(who, "PUT", "/keychain", first(device)), 200);
    expect(answer).toEqual({ revision: 1, generation: 1 });
    const state = await read(who);
    expect(state.keychain).toMatchObject({ revision: 1, generation: 1, sealed: bytes(64, 1), recovery: bytes(200, 2) });
    expect(state.devices).toMatchObject([{ ...device, envelope: bytes(200, 3) }]);
  });

  it("takes a save only on top of the revision it read", async () => {
    const { who } = await keychain(8102, "kc-stale");
    await expectJson(await send(who, "PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64, 4) }), 200);
    const stale = await expectJson(await send(who, "PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64, 5) }), 409);
    expect(stale).toEqual({ error: "the keychain changed since it was read", revision: 2, generation: 1 });
    expect((await read(who)).keychain?.sealed).toBe(bytes(64, 4));
    await expectJson(await send(who, "PUT", "/keychain", { revision: 9, generation: 1, sealed: bytes(64, 6) }), 409);
  });

  it("lets one of two devices that save at once through", async () => {
    const { who } = await keychain(8103, "kc-race");
    const [a, b] = [await join(who, "a"), await join(who, "b")];
    const save = (d: Keys, fill: number) =>
      send(who, "PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64, fill), envelopes: { [d.id]: bytes(200, fill) } });
    const answers = await Promise.all([save(a, 11), save(b, 12)]);
    expect(answers.map((r) => r.status).sort()).toEqual([200, 409]);
    const won = answers[0]!.status === 200 ? { d: a, fill: 11 } : { d: b, fill: 12 };
    const state = await read(who);
    expect(state.keychain?.sealed).toBe(bytes(64, won.fill));
    // The one that lost wrote no envelope either.
    const approved = state.devices.filter((d) => d.envelope !== null).map((d) => d.id);
    expect(approved).toContain(won.d.id);
    expect(approved).toHaveLength(2);
  });

  it("approves a waiting device in the same save", async () => {
    const { who, device } = await keychain(8104, "kc-approve");
    const phone = await join(who, "phone");
    await expectJson(await send(who, "PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64), envelopes: { [phone.id]: bytes(200, 9) } }), 200);
    const envelopes = Object.fromEntries((await read(who)).devices.map((d) => [d.id, d.envelope]));
    expect(envelopes).toEqual({ [device.id]: bytes(200, 3), [phone.id]: bytes(200, 9) });
    // An approved device's envelope changes only with a new generation.
    await expectJson(await send(who, "PUT", "/keychain", { revision: 3, generation: 1, sealed: bytes(64), envelopes: { [device.id]: bytes(200, 8) } }), 200);
    expect((await read(who)).devices.find((d) => d.id === device.id)?.envelope).toBe(bytes(200, 3));
    const unknown = { revision: 4, generation: 1, sealed: bytes(64), envelopes: { ["0".repeat(32)]: bytes(200) } };
    await expectJson(await send(who, "PUT", "/keychain", unknown), 409);
    expect((await read(who)).keychain?.revision).toBe(3);
  });

  it("drops the devices a new generation leaves out, and keeps the waiting ones", async () => {
    const { who, device } = await keychain(8105, "kc-remove");
    const lost = await join(who, "lost");
    await expectJson(await send(who, "PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64), envelopes: { [lost.id]: bytes(200) } }), 200);
    const waiting = await join(who, "waiting");
    const next = { revision: 3, generation: 2, sealed: bytes(64, 6), recovery: bytes(200, 6), envelopes: { [device.id]: bytes(200, 6) } };
    await expectJson(await send(who, "PUT", "/keychain", next), 200);
    const state = await read(who);
    expect(state.keychain).toMatchObject({ revision: 3, generation: 2, recovery: bytes(200, 6) });
    expect(Object.fromEntries(state.devices.map((d) => [d.id, d.envelope]))).toEqual({ [device.id]: bytes(200, 6), [waiting.id]: null });
    // Back to the old generation: refused.
    await expectJson(await send(who, "PUT", "/keychain", { revision: 4, generation: 1, sealed: bytes(64) }), 409);
  });

  it("needs a recovery part and a device for a new generation", async () => {
    const { who, device } = await keychain(8106, "kc-generation");
    const next = { revision: 2, generation: 2, sealed: bytes(64), recovery: bytes(200), envelopes: { [device.id]: bytes(200) } };
    await expectJson(await send(who, "PUT", "/keychain", { ...next, recovery: undefined }), 400);
    await expectJson(await send(who, "PUT", "/keychain", { ...next, envelopes: {} }), 400);
    await expectJson(await send(who, "PUT", "/keychain", { ...next, generation: 3 }), 409);
    // The recovery part belongs to the key, so a save under the same key cannot change it.
    await expectJson(await send(who, "PUT", "/keychain", { ...next, generation: 1 }), 400);
    expect((await read(who)).keychain?.revision).toBe(1);
  });

  it("takes a request back, but not an approved device", async () => {
    const { who, device } = await keychain(8107, "kc-cancel");
    const waiting = await join(who);
    expect((await send(who, "DELETE", `/keychain/devices/${waiting.id}`)).status).toBe(204);
    await expectJson(await send(who, "DELETE", `/keychain/devices/${waiting.id}`), 404);
    await expectJson(await send(who, "DELETE", `/keychain/devices/${device.id}`), 409);
    expect((await read(who)).devices.map((d) => d.id)).toEqual([device.id]);
  });

  it("registers a device once, under the id its keys give", async () => {
    const { who, device } = await keychain(8108, "kc-device");
    const again = await expectJson(await send(who, "POST", "/keychain/devices", { sig_pub: device.sig_pub, enc_pub: device.enc_pub, name: "Renamed" }), 200);
    expect(again).toEqual({ id: device.id });
    expect((await read(who)).devices).toMatchObject([{ name: "Renamed", envelope: bytes(200, 3) }]);
    const keys = await newKeys();
    const good = { sig_pub: keys.sig_pub, enc_pub: keys.enc_pub, name: "x" };
    for (const bad of [{ sig_pub: bytes(65, 1) }, { enc_pub: "no" }, { name: "" }, { name: "x".repeat(81) }, { name: "a\nb" }]) {
      await expectJson(await send(who, "POST", "/keychain/devices", { ...good, ...bad }), 400);
    }
  });

  it("holds a limited number of devices, and forgets old requests", async () => {
    const { who } = await keychain(8109, "kc-many");
    for (let i = 1; i < MAX_DEVICES; i++) await join(who, `d${i}`);
    const keys = await newKeys();
    const one = { sig_pub: keys.sig_pub, enc_pub: keys.enc_pub, name: "one more" };
    await expectJson(await send(who, "POST", "/keychain/devices", one), 409);
    await env.DB.prepare("UPDATE keychain_devices SET created_at = ? WHERE account_id = ?").bind(now() - WAIT_DAYS * DAY - 1, who.account_id).run();
    await expectJson(await send(who, "POST", "/keychain/devices", one), 200);
    // The approved one stays, however old.
    expect((await read(who)).devices).toHaveLength(2);
  });

  it("refuses what is too big or not base64url", async () => {
    const { who } = await keychain(8110, "kc-size");
    const save = (over: object) => send(who, "PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64), ...over });
    await expectJson(await save({ sealed: bytes(MAX_SEALED + 1) }), 413);
    await expectJson(await save({ sealed: "a b" }), 400);
    await expectJson(await save({ sealed: "" }), 400);
    await expectJson(await save({ revision: 1.5 }), 400);
    await expectJson(await save({ envelopes: { x: bytes(10) } }), 400);
    await expectJson(await save({ sealed: bytes(MAX_SEALED) }), 200);
  });

  it("is only its own account's", async () => {
    const { who, device } = await keychain(8111, "kc-mine");
    const other = await signIn(8112, "kc-other");
    expect((await read(other)).keychain).toBeNull();
    await expectJson(await send(other, "DELETE", `/keychain/devices/${device.id}`), 404);
    await expectJson(await send(other, "PUT", "/keychain", first(device)), 409);
    expect((await send(other, "DELETE", "/keychain")).status).toBe(204);
    expect((await read(who)).keychain?.revision).toBe(1);
  });

  it("answers no one without a session, nor a cloud environment, nor a blocked account", async () => {
    const { who, device } = await keychain(8113, "kc-closed");
    expect((await call("GET", "/keychain")).status).toBe(401);
    const cloud = await newCloudSession(env, who.account_id, "k".repeat(16), "Cloud");
    const paths: [string, string, unknown?][] = [
      ["GET", "/keychain"],
      ["PUT", "/keychain", { revision: 2, generation: 1, sealed: bytes(64) }],
      ["DELETE", "/keychain"],
      ["POST", "/keychain/devices", { sig_pub: device.sig_pub, enc_pub: device.enc_pub, name: "x" }],
      ["DELETE", `/keychain/devices/${device.id}`],
    ];
    for (const [method, path, body] of paths) {
      const res = await call(method, path, { ...as(cloud!.session), "Content-Type": "application/json" }, body ? JSON.stringify(body) : undefined);
      expect(res.status, `${method} ${path}`).toBe(401);
    }
    await call("PUT", `/admin/users/${who.account_id}/block`, { ...ADMIN, "Content-Type": "application/json" }, "{}");
    expect((await send(who, "GET", "/keychain")).status).toBe(403);
  });

  it("can be thrown away with its devices, and made again", async () => {
    const { who } = await keychain(8114, "kc-again");
    expect((await send(who, "DELETE", "/keychain")).status).toBe(204);
    expect(await read(who)).toMatchObject({ keychain: null, devices: [] });
    const device = await join(who);
    await expectJson(await send(who, "PUT", "/keychain", first(device)), 200);
  });

  it("goes with the account, and its export says what is kept", async () => {
    const { who, device } = await keychain(8115, "kc-gone");
    const out = await expectJson(await send(who, "GET", "/me/export"), 200);
    expect(out.keychain).toMatchObject({ revision: 1, generation: 1, size: bytes(64).length });
    expect(out.keychain_devices).toMatchObject([{ id: device.id, name: "laptop", approved: true }]);
    expect(JSON.stringify(out)).not.toContain(bytes(200, 3));
    expect((await send(who, "DELETE", "/me", { confirm: "kc-gone" })).status).toBe(204);
    for (const table of ["keychains", "keychain_devices"]) {
      const row = await env.DB.prepare(`SELECT COUNT(*) AS n FROM ${table} WHERE account_id = ?`).bind(who.account_id).first<{ n: number }>();
      expect(row?.n, table).toBe(0);
    }
  });
});
