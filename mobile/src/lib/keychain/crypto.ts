// The keychain's cryptography, byte for byte as core/src/keychain/crypto.rs
// does it; the tests read test/vectors/keychain.json, which core writes. A
// random key seals the keychain. Each device has two P-256 key pairs, one to
// sign and one to receive that key in an envelope. The recovery code opens a
// copy of it too.
import { gcm } from "@noble/ciphers/aes.js";
import { p256 } from "@noble/curves/nist.js";
import { hkdf } from "@noble/hashes/hkdf.js";
import { pbkdf2Async } from "@noble/hashes/pbkdf2.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, concatBytes, hexToBytes, utf8ToBytes } from "@noble/hashes/utils.js";

/** The first byte of everything sealed here. */
const V = 1;
const PREFIX = "arakun-keychain/v1";
const POINT = 65;
const NONCE = 12;
const TAG = 16;
const SIG = 64;
const KEY = 32;
const ID = 16;
const COMPARE_ROUNDS = 1 << 15;

/** Something did not open: a wrong key or code, or it was changed on the way. */
export class Unopened extends Error {
  constructor() {
    super("The keychain does not open with this device's key.");
  }
}

const DIGITS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/** base64url without padding. */
export function b64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    const chars = Math.min(bytes.length - i, 3) + 1;
    for (let j = 0; j < chars; j++) out += DIGITS[(n >> (18 - 6 * j)) & 63];
  }
  return out;
}

export function unb64(text: string): Uint8Array {
  const out = new Uint8Array(Math.floor((text.length * 3) / 4));
  let bits = 0;
  let n = 0;
  let at = 0;
  for (const c of text) {
    const v = DIGITS.indexOf(c);
    if (v < 0) throw new Unopened();
    n = ((n << 6) | v) & 0xffff;
    bits += 6;
    if (bits >= 8) out[at++] = (n >> (bits -= 8)) & 255;
  }
  // As core reads it: no lone last character, and nothing in the bits left over.
  if (text.length % 4 === 1 || (n & ((1 << bits) - 1)) !== 0) throw new Unopened();
  return out;
}

function random(length: number): Uint8Array {
  return crypto.getRandomValues(new Uint8Array(length));
}

export const newKey = () => random(KEY);
/** A new id for a keychain or a secret. */
export const newId = () => bytesToHex(random(ID));

/** Which keychain something is sealed for. */
export interface Of {
  account: number;
  keychain: string;
  generation: number;
}

const label = (of: Of, what: string, rest: string | number) => `${PREFIX}/${what}|${of.account}|${of.keychain}|${of.generation}|${rest}`;

// ---- a device ---------------------------------------------------------------

/** What everyone may know of a device. The id is a hash of its keys. */
export interface Public {
  id: string;
  sig_pub: string;
  enc_pub: string;
}

/** The device's private keys, as the phone's secure store keeps them. */
export interface DeviceKeys {
  sig: string;
  enc: string;
}

export interface Device {
  keys: DeviceKeys;
  public: Public;
}

function idOf(sig: Uint8Array, enc: Uint8Array): string {
  return bytesToHex(sha256(concatBytes(sig, enc)).subarray(0, ID));
}

export function deviceFrom(keys: DeviceKeys): Device {
  const [sig, enc] = [keys.sig, keys.enc].map((k) => p256.getPublicKey(unb64(k), false));
  return { keys, public: { id: idOf(sig, enc), sig_pub: b64(sig), enc_pub: b64(enc) } };
}

export function newDevice(): Device {
  return deviceFrom({ sig: b64(p256.utils.randomSecretKey()), enc: b64(p256.utils.randomSecretKey()) });
}

/** `row`'s keys, if they are the ones its id stands for. */
export function checked(row: Public): Public {
  const [sig, enc] = [unb64(row.sig_pub), unb64(row.enc_pub)];
  const whole = (p: Uint8Array) => p.length === POINT && p[0] === 4;
  if (!whole(sig) || !whole(enc) || idOf(sig, enc) !== row.id) throw new Unopened();
  return { id: row.id, sig_pub: row.sig_pub, enc_pub: row.enc_pub };
}

// ---- sealing ----------------------------------------------------------------

/** `nonce || ciphertext || tag`, under a new random nonce. */
function sealWith(key: Uint8Array, ad: string, plain: Uint8Array): Uint8Array {
  const nonce = random(NONCE);
  return concatBytes(nonce, gcm(key, nonce, utf8ToBytes(ad)).encrypt(plain));
}

function openWith(key: Uint8Array, ad: string, sealed: Uint8Array): Uint8Array {
  if (sealed.length < NONCE + TAG) throw new Unopened();
  try {
    return gcm(key, sealed.subarray(0, NONCE), utf8ToBytes(ad)).decrypt(sealed.subarray(NONCE));
  } catch {
    throw new Unopened();
  }
}

function asKey(bytes: Uint8Array): Uint8Array {
  if (bytes.length !== KEY) throw new Unopened();
  return bytes;
}

/** Seals the keychain as `revision`, the one this save makes. */
export function seal(of: Of, revision: number, key: Uint8Array, plain: string): string {
  return b64(concatBytes(Uint8Array.of(V), sealWith(key, label(of, "keychain", revision), utf8ToBytes(plain))));
}

export function open(of: Of, revision: number, key: Uint8Array, sealed: string): string {
  const bytes = unb64(sealed);
  if (bytes[0] !== V) throw new Unopened();
  return new TextDecoder().decode(openWith(key, label(of, "keychain", revision), bytes.subarray(1)));
}

// ---- envelopes --------------------------------------------------------------

// Where an envelope's parts end: version, keychain, sender, one-use public
// key, then nonce and sealed key, then signature.
const E_KEYCHAIN = 1 + ID;
const E_FROM = E_KEYCHAIN + ID;
const E_EPH = E_FROM + POINT;
const E_CT = E_EPH + NONCE + KEY + TAG;
const E_LEN = E_CT + SIG;

const sealer = (mine: Uint8Array, theirs: Uint8Array, eph: Uint8Array, info: string) =>
  // The x coordinate: the compressed point without its first byte.
  hkdf(sha256, p256.getSharedSecret(mine, theirs, true).subarray(1), eph, utf8ToBytes(info), KEY);

/** What an envelope's signature covers: whom it is for, and all before it. */
const signed = (info: string, body: Uint8Array) => concatBytes(utf8ToBytes(`${info}|`), body);

/** Seals `key` to the device `to`, signed by `from`. */
export function sealEnvelope(of: Of, key: Uint8Array, to: Public, from: Device): string {
  const once = p256.utils.randomSecretKey();
  const eph = p256.getPublicKey(once, false);
  const info = label(of, "envelope", to.id);
  const box = sealWith(sealer(once, unb64(to.enc_pub), eph, info), info, key);
  const body = concatBytes(Uint8Array.of(V), hexToBytes(of.keychain), hexToBytes(from.public.id), eph, box);
  return b64(concatBytes(body, p256.sign(signed(info, body), unb64(from.keys.sig))));
}

/** An envelope that has not been opened. Neither id is true until `openEnvelope` says so. */
export interface Envelope {
  bytes: Uint8Array;
  keychain: string;
  from: string;
}

export function readEnvelope(text: string): Envelope {
  const bytes = unb64(text);
  if (bytes.length !== E_LEN || bytes[0] !== V) throw new Unopened();
  return { bytes, keychain: bytesToHex(bytes.subarray(1, E_KEYCHAIN)), from: bytesToHex(bytes.subarray(E_KEYCHAIN, E_FROM)) };
}

/** The key in `e`, if it is for `me` and `from` signed it. The caller checks that it trusts `from`. */
export function openEnvelope(e: Envelope, account: number, generation: number, me: Device, from: Public): Uint8Array {
  const info = label({ account, keychain: e.keychain, generation }, "envelope", me.public.id);
  const eph = e.bytes.subarray(E_FROM, E_EPH);
  let key: Uint8Array;
  try {
    const body = signed(info, e.bytes.subarray(0, E_CT));
    // Core signs with either half of s, so both are good.
    if (from.id !== e.from || !p256.verify(e.bytes.subarray(E_CT), body, unb64(from.sig_pub), { lowS: false })) throw new Unopened();
    key = sealer(unb64(me.keys.enc), eph, eph, info);
  } catch {
    throw new Unopened();
  }
  return asKey(openWith(key, info, e.bytes.subarray(E_EPH, E_CT)));
}

// ---- the recovery code ------------------------------------------------------

/** Crockford's base32: no I, L, O or U, so a code copied by hand reads one way. */
const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE = 32;

/** 160 random bits, as eight groups of four. */
export function newCode(): string {
  const chars = Array.from(random(CODE), (b) => ALPHABET[b & 31]).join("");
  return chars.match(/.{4}/g)!.join(" ");
}

/** The code as a person types it: any case, spaces or dashes, O for 0 and I or L for 1. Null when it is not one. */
export function parseCode(text: string): string | null {
  const chars = text
    .replace(/[\s-]/g, "")
    .toUpperCase()
    .replace(/O/g, "0")
    .replace(/[IL]/g, "1");
  if (chars.length !== CODE || [...chars].some((c) => !ALPHABET.includes(c))) return null;
  return chars.match(/.{4}/g)!.join(" ");
}

const codeKey = (code: string, info: string) => hkdf(sha256, utf8ToBytes(code.replace(/ /g, "")), utf8ToBytes(PREFIX), utf8ToBytes(info), KEY);

/** Seals the keychain's key to `code`. */
export function sealToCode(of: Of, key: Uint8Array, code: string): string {
  const info = label(of, "recovery", "");
  return b64(concatBytes(Uint8Array.of(V), hexToBytes(of.keychain), sealWith(codeKey(code, info), info, key)));
}

/** The keychain's id and key. Only who has the code can have sealed them. */
export function openWithCode(account: number, generation: number, sealed: string, code: string): { keychain: string; key: Uint8Array } {
  const bytes = unb64(sealed);
  if (bytes.length < E_KEYCHAIN || bytes[0] !== V) throw new Unopened();
  const keychain = bytesToHex(bytes.subarray(1, E_KEYCHAIN));
  const info = label({ account, keychain, generation }, "recovery", "");
  return { keychain, key: asKey(openWith(codeKey(code, info), info, bytes.subarray(E_KEYCHAIN))) };
}

// ---- the numbers to compare -------------------------------------------------

const known = new Map<string, Promise<string[]>>();

/** Six groups of five digits, which match on two devices only if the server told both the truth. Slow on purpose, so kept. */
export function compareNumbers(joining: string, approved: readonly string[]): Promise<string[]> {
  const what = `${joining}|${[...new Set(approved)].sort().join("|")}`;
  let numbers = known.get(what);
  if (!numbers) {
    numbers = pbkdf2Async(sha256, utf8ToBytes(what), utf8ToBytes(`${PREFIX}/compare`), { c: COMPARE_ROUNDS, dkLen: 30 }).then((out) =>
      Array.from({ length: 6 }, (_, i) => {
        const n = out.subarray(i * 5, i * 5 + 5).reduce((n, b) => n * 256 + b, 0);
        return String(n % 100_000).padStart(5, "0");
      }),
    );
    known.set(what, numbers);
  }
  return numbers;
}
