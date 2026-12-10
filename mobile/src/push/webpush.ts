// Opening a notice from the computer: Web Push, encrypted to this phone's key
// pair and auth secret (RFC 8291, aes128gcm from RFC 8188). The account host
// passes the sealed body on unread, in the push's `e`, so only this phone can
// read it. core/src/phone/push.rs is the computer's half. Android opens it
// here; iOS opens it in the notification service extension
// (modules/push/ios/Shared/WebPush.swift), which cannot run JavaScript.
import { gcm } from "@noble/ciphers/aes.js";
import { p256 } from "@noble/curves/nist.js";
import { hkdf } from "@noble/hashes/hkdf.js";
import { sha256 } from "@noble/hashes/sha2.js";

/** This phone's push keys: the P-256 private key's 32 bytes, and the 16-byte auth secret. */
export interface PushKeys {
  secret: Uint8Array;
  auth: Uint8Array;
}

export class PushFailure extends Error {
  constructor(readonly why: "header" | "key id" | "short" | "more than one record" | "sender key" | "padding" | "e" | "notice" | "does not decrypt") {
    super(why === "does not decrypt" ? "notice does not decrypt" : `malformed notice: ${why}`);
  }
}

const text = new TextEncoder();
const concat = (...parts: Uint8Array[]) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
};

export function b64url(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Null for what is not base64url; padding is taken. */
export function fromB64url(s: string): Uint8Array | null {
  const t = s.replace(/=+$/, "");
  if (!/^[A-Za-z0-9_-]*$/.test(t) || t.length % 4 === 1) return null;
  const bin = atob(t.replace(/-/g, "+").replace(/_/g, "/"));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

/** New keys, from the system's random bytes. */
export function makeKeys(): PushKeys {
  const auth = new Uint8Array(16);
  crypto.getRandomValues(auth);
  return { secret: p256.utils.randomSecretKey(), auth };
}

/** The public key, uncompressed (65 bytes): the subscription's `p256dh`. */
export function publicKey(keys: PushKeys): Uint8Array {
  return p256.getPublicKey(keys.secret, false);
}

/** How the keys are kept: the private key, then the auth secret, in base64url. */
export function storeKeys(keys: PushKeys): string {
  return b64url(concat(keys.secret, keys.auth));
}

/** Null for anything that is not 48 bytes making a key. */
export function readKeys(stored: string): PushKeys | null {
  const d = fromB64url(stored);
  if (!d || d.length !== 48) return null;
  const keys = { secret: d.slice(0, 32), auth: d.slice(32) };
  try {
    publicKey(keys);
  } catch {
    return null;
  }
  return keys;
}

/** The subscription the computer's `POST /push` takes, as a browser's `PushSubscription.toJSON()` writes it. */
export function subscription(keys: { p256dh: string; auth: string }, endpoint: string) {
  return { endpoint, keys };
}

/**
 * The plaintext of an aes128gcm body with one record (RFC 8188), encrypted to
 * `keys` as RFC 8291 says. The computer sends no more than one record, and its
 * padding is a 2 then zeros.
 */
export function decrypt(body: Uint8Array, keys: PushKeys): Uint8Array {
  // The header: salt (16), record size (4), key id length (1), then the key
  // id, which RFC 8291 makes the sender's public key.
  if (body.length < 21) throw new PushFailure("header");
  const rs = new DataView(body.buffer, body.byteOffset + 16, 4).getUint32(0);
  if (body[20] !== 65) throw new PushFailure("key id");
  const start = 21 + 65;
  if (body.length < start + 17) throw new PushFailure("short");
  if (body.length - start > rs) throw new PushFailure("more than one record");
  const salt = body.slice(0, 16);
  const sender = body.slice(21, start);
  const record = body.slice(start);

  let ecdh: Uint8Array;
  try {
    // The x coordinate alone, as WebCrypto and CryptoKit give it.
    ecdh = p256.getSharedSecret(keys.secret, sender, true).slice(1);
  } catch {
    throw new PushFailure("sender key");
  }
  // RFC 8291 §3.3 and §3.4: the auth secret salts the shared secret, then the
  // message's salt makes its key and nonce.
  const info = concat(text.encode("WebPush: info\0"), publicKey(keys), sender);
  const ikm = hkdf(sha256, ecdh, keys.auth, info, 32);
  const cek = hkdf(sha256, ikm, salt, text.encode("Content-Encoding: aes128gcm\0"), 16);
  const nonce = hkdf(sha256, ikm, salt, text.encode("Content-Encoding: nonce\0"), 12);

  let plain: Uint8Array;
  try {
    plain = gcm(cek, nonce).decrypt(record);
  } catch {
    throw new PushFailure("does not decrypt");
  }
  // The last record's delimiter is a 2, and only zeros may follow it.
  let end = plain.length - 1;
  while (end >= 0 && plain[end] === 0) end--;
  if (end < 0 || plain[end] !== 2) throw new PushFailure("padding");
  return plain.slice(0, end);
}

/** The JSON inside the push's `e`: the whole sealed body, in base64url. */
export function openSealed(e: string, keys: PushKeys): unknown {
  const body = fromB64url(e);
  if (!body) throw new PushFailure("e");
  const plain = decrypt(body, keys);
  try {
    return JSON.parse(new TextDecoder().decode(plain));
  } catch {
    throw new PushFailure("notice");
  }
}
