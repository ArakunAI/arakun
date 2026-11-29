// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// minisign signatures, made in the Worker with the widget key, in the format
// the app checks with `minisign-verify` (src/extensions_view/widget_index.rs).
//
// Only the prehashed algorithm ("ED"): the message is hashed with BLAKE2b-512
// and that hash is signed with Ed25519, which is what `minisign -S` writes
// and the only kind the app takes. The trusted comment is signed too, with
// the signature, as minisign does.
//
// The secret key is minisign's file, made without a password
// (`minisign -G -W`). A password-protected key needs scrypt at minisign's
// settings, 1 GiB of memory, which a Worker does not have; see
// cloud/tools/widget-keygen.md.

import { blake2b } from "@noble/hashes/blake2.js";

const ED = [0x45, 0x64]; // "Ed": the key's algorithm
const ED_HASHED = [0x45, 0x44]; // "ED": a prehashed signature
const B2 = [0x42, 0x32]; // "B2": the key's checksum is BLAKE2b-256
const SCRYPT = [0x53, 0x63]; // "Sc": the key is sealed with a password
const SECRET_KEY_LEN = 158;
const PUBLIC_KEY_LEN = 42;
const SIGNATURE_LEN = 74;
/// PKCS#8 for an Ed25519 key, before its 32-byte seed (RFC 8410).
const PKCS8_PREFIX = [0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];

export interface SecretKey {
  keyId: Uint8Array;
  seed: Uint8Array;
  publicKey: Uint8Array;
}

export interface PublicKey {
  keyId: Uint8Array;
  publicKey: Uint8Array;
}

function equal(a: ArrayLike<number>, b: ArrayLike<number>): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i]! ^ b[i]!;
  return diff === 0;
}

function concat(...parts: ArrayLike<number>[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

function fromBase64(text: string): Uint8Array | null {
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(text)) return null;
  try {
    return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
}

function toBase64(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s);
}

/// The base64 line of a minisign file: the first line that is not a comment.
function payload(text: string): Uint8Array | null {
  const line = text
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l.length > 0 && !l.startsWith("untrusted comment:"));
  return line ? fromBase64(line) : null;
}

/// Reads a secret key file as `minisign -G -W` writes it. The error never
/// holds any of the key.
export function parseSecretKey(text: string): SecretKey {
  const b = payload(text);
  if (!b || b.length !== SECRET_KEY_LEN) throw new Error("the widget key is not a minisign secret key");
  if (!equal(b.subarray(0, 2), ED)) throw new Error("the widget key is not an Ed25519 minisign key");
  const kdf = b.subarray(2, 4);
  if (equal(kdf, SCRYPT)) throw new Error("the widget key has a password; make one with minisign -G -W");
  if (!equal(kdf, [0, 0]) || !equal(b.subarray(4, 6), B2)) throw new Error("the widget key is not a minisign secret key");
  const keyId = b.slice(54, 62);
  const sk = b.subarray(62, 126);
  const checksum = b.subarray(126, 158);
  if (!equal(blake2b(concat(ED, keyId, sk), { dkLen: 32 }), checksum)) throw new Error("the widget key's checksum is wrong");
  return { keyId, seed: sk.slice(0, 32), publicKey: sk.slice(32, 64) };
}

/// A secret key file, as `minisign -G -W` writes it. For the tests and for
/// cloud/tools; the Worker never makes keys.
export function encodeSecretKey(key: SecretKey): string {
  const sk = concat(key.seed, key.publicKey);
  const checksum = blake2b(concat(ED, key.keyId, sk), { dkLen: 32 });
  const bytes = concat(ED, [0, 0], B2, new Uint8Array(32), new Uint8Array(8), new Uint8Array(8), key.keyId, sk, checksum);
  return `untrusted comment: minisign secret key ${keyIdHex(key.keyId)}\n${toBase64(bytes)}\n`;
}

/// The public key file for a key: what goes in `WIDGET_KEYS` in the app.
export function encodePublicKey(key: PublicKey): string {
  return `untrusted comment: minisign public key ${keyIdHex(key.keyId)}\n${toBase64(concat(ED, key.keyId, key.publicKey))}\n`;
}

export function parsePublicKey(text: string): PublicKey {
  const b = payload(text);
  if (!b || b.length !== PUBLIC_KEY_LEN || !equal(b.subarray(0, 2), ED)) throw new Error("not a minisign public key");
  return { keyId: b.slice(2, 10), publicKey: b.slice(10, 42) };
}

/// minisign shows the key ID as a little-endian number in hex.
function keyIdHex(keyId: Uint8Array): string {
  return Array.from(keyId)
    .reverse()
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("")
    .toUpperCase();
}

async function signer(seed: Uint8Array): Promise<CryptoKey> {
  return crypto.subtle.importKey("pkcs8", concat(PKCS8_PREFIX, seed), { name: "Ed25519" }, false, ["sign"]);
}

async function ed25519(key: CryptoKey, data: Uint8Array): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.sign("Ed25519", key, data));
}

/// Signs `message` with a trusted comment, in minisign's signature file
/// format. The comment must be one line.
export async function sign(key: SecretKey, message: Uint8Array, trustedComment: string): Promise<string> {
  if (/[\r\n]/.test(trustedComment)) throw new Error("a trusted comment is one line");
  const k = await signer(key.seed);
  const sig = await ed25519(k, blake2b(message, { dkLen: 64 }));
  const global = await ed25519(k, concat(sig, new TextEncoder().encode(trustedComment)));
  return [
    "untrusted comment: signature from minisign secret key",
    toBase64(concat(ED_HASHED, key.keyId, sig)),
    `trusted comment: ${trustedComment}`,
    toBase64(global),
    "",
  ].join("\n");
}

/// Whether `signature` is `key`'s prehashed signature of `message`, its
/// trusted comment included: what `minisign-verify` checks with legacy
/// signatures refused, as the app calls it.
export async function verify(key: PublicKey, message: Uint8Array, signature: string): Promise<boolean> {
  const lines = signature.split(/\r?\n/);
  if (lines.length < 4 || !lines[0]!.startsWith("untrusted comment:") || !lines[2]!.startsWith("trusted comment: ")) return false;
  const sig = fromBase64(lines[1]!.trim());
  const global = fromBase64(lines[3]!.trim());
  if (!sig || sig.length !== SIGNATURE_LEN || !global || global.length !== 64) return false;
  if (!equal(sig.subarray(0, 2), ED_HASHED) || !equal(sig.subarray(2, 10), key.keyId)) return false;
  const k = await crypto.subtle.importKey("raw", key.publicKey, { name: "Ed25519" }, false, ["verify"]);
  const bare = sig.slice(10);
  const comment = new TextEncoder().encode(lines[2]!.slice("trusted comment: ".length));
  return (
    (await crypto.subtle.verify("Ed25519", k, bare, blake2b(message, { dkLen: 64 }))) &&
    (await crypto.subtle.verify("Ed25519", k, global, concat(bare, comment)))
  );
}
