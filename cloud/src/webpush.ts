// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Web Push encryption (RFC 8291, aes128gcm from RFC 8188), for the notices
// the Worker itself sends to a phone. The phone opens them with the same code
// that opens a computer's (ios/ArakunKit WebPush.swift, android/kit
// WebPush.kt), so the Worker seals exactly as core/src/phone/push.rs does.

import { utf8 } from "./util";

/// One record holds the whole notice; the phones read this size.
const RECORD_SIZE = 4096;

/// `plaintext` sealed to a subscription's `p256dh` (65 bytes) and `auth` (16).
/// Throws when the key is not a point on the curve.
export async function sealPush(p256dh: Uint8Array, auth: Uint8Array, plaintext: Uint8Array): Promise<Uint8Array> {
  const subtle = crypto.subtle;
  const theirs = await subtle.importKey("raw", p256dh, { name: "ECDH", namedCurve: "P-256" }, false, []);
  const ours = (await subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"])) as CryptoKeyPair;
  const ourPub = new Uint8Array((await subtle.exportKey("raw", ours.publicKey)) as ArrayBuffer);
  // The runtime reads `public`; workers-types spells it `$public`.
  const ecdh = { name: "ECDH", public: theirs } as unknown as SubtleCryptoDeriveKeyAlgorithm;
  const shared = new Uint8Array(await subtle.deriveBits(ecdh, ours.privateKey, 256));
  // RFC 8291 §3.4: the auth secret and both keys go into the input key.
  const ikm = await hkdf(auth, shared, concat(utf8("WebPush: info\0"), p256dh, ourPub), 32);
  const salt = crypto.getRandomValues(new Uint8Array(16));
  const cek = await hkdf(salt, ikm, utf8("Content-Encoding: aes128gcm\0"), 16);
  const nonce = await hkdf(salt, ikm, utf8("Content-Encoding: nonce\0"), 12);
  const key = await subtle.importKey("raw", cek, "AES-GCM", false, ["encrypt"]);
  // 0x02 marks the last (and only) record.
  const ct = new Uint8Array(await subtle.encrypt({ name: "AES-GCM", iv: nonce }, key, concat(plaintext, new Uint8Array([2]))));
  const header = new Uint8Array(16 + 4 + 1);
  header.set(salt);
  new DataView(header.buffer).setUint32(16, RECORD_SIZE);
  header[20] = ourPub.length;
  return concat(header, ourPub, ct);
}

async function hkdf(salt: Uint8Array, ikm: Uint8Array, info: Uint8Array, length: number): Promise<Uint8Array> {
  const key = await crypto.subtle.importKey("raw", ikm, "HKDF", false, ["deriveBits"]);
  return new Uint8Array(await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt, info }, key, length * 8));
}

function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}
