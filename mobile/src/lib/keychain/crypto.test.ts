// Against what core/src/keychain/crypto.rs wrote, and both ways here.
import vectors from "../../../test/vectors/keychain.json";
import {
  b64, checked, compareNumbers, deviceFrom, newCode, newDevice, newKey, open, openEnvelope, openWithCode, parseCode, readEnvelope, seal, sealEnvelope, sealToCode, unb64, Unopened,
  type Device, type Of,
} from "./crypto";

const OF: Of = { account: vectors.account, keychain: vectors.keychain, generation: vectors.generation };

test("opens what core sealed", async () => {
  const key = unb64(vectors.key);
  // Only the receiving half is in the file.
  const to: Device = { keys: { sig: "", enc: vectors.to_enc }, public: checked(vectors.to) };
  const e = readEnvelope(vectors.envelope);
  expect(e.keychain).toBe(OF.keychain);
  expect(openEnvelope(e, 7, 3, to, checked(vectors.from))).toEqual(key);
  expect(open(OF, vectors.revision, key, vectors.sealed)).toBe(vectors.plain);
  expect(openWithCode(7, 3, vectors.recovery, parseCode(vectors.code)!)).toEqual({ keychain: OF.keychain, key });
  expect(await compareNumbers(vectors.to.id, [vectors.from.id, "00".repeat(16)])).toEqual(vectors.numbers);
});

test("an envelope opens only for its device and place", () => {
  const [a, b, key] = [newDevice(), newDevice(), newKey()];
  const text = sealEnvelope(OF, key, b.public, a);
  const e = readEnvelope(text);
  expect(e.from).toBe(a.public.id);
  expect(openEnvelope(e, 7, 3, b, a.public)).toEqual(key);
  expect(() => openEnvelope(e, 8, 3, b, a.public)).toThrow(Unopened);
  expect(() => openEnvelope(e, 7, 4, b, a.public)).toThrow(Unopened);
  expect(() => openEnvelope(e, 7, 3, a, a.public)).toThrow(Unopened);
  expect(() => openEnvelope(e, 7, 3, b, b.public)).toThrow(Unopened);
  for (const at of [0, 1, 20, 40, 100, 120, 150, 205]) {
    const bytes = unb64(text);
    bytes[at] ^= 1;
    expect(() => openEnvelope(readEnvelope(b64(bytes)), 7, 3, b, a.public)).toThrow(Unopened);
  }
});

test("a keychain opens only as the revision it was sealed as", () => {
  const key = newKey();
  const sealed = seal(OF, 5, key, "ключ");
  expect(open(OF, 5, key, sealed)).toBe("ключ");
  expect(() => open(OF, 4, key, sealed)).toThrow(Unopened);
  expect(() => open({ ...OF, generation: 4 }, 5, key, sealed)).toThrow(Unopened);
  for (const bad of ["", "AQ", "not base64!", "A"]) expect(() => open(OF, 5, key, bad)).toThrow(Unopened);
});

test("a device id stands for its keys", () => {
  const [a, b] = [newDevice(), newDevice()];
  expect(deviceFrom(a.keys)).toEqual(a);
  expect(checked(a.public)).toEqual(a.public);
  expect(() => checked({ ...a.public, enc_pub: b.public.enc_pub })).toThrow(Unopened);
  expect(() => checked({ id: a.public.id, sig_pub: "", enc_pub: "" })).toThrow(Unopened);
});

test("a recovery code reads as people type it and opens its own generation", () => {
  const [code, key] = [newCode(), newKey()];
  expect(code).toMatch(/^([0-9A-HJKMNP-TV-Z]{4} ){7}[0-9A-HJKMNP-TV-Z]{4}$/);
  expect(parseCode(code.toLowerCase().replace(/ /g, "-").replace(/0/g, "o").replace(/1/g, "l"))).toBe(code);
  for (const bad of [code.slice(1), `${code}0`, "U", ""]) expect(parseCode(bad)).toBeNull();
  const sealed = sealToCode(OF, key, code);
  expect(openWithCode(7, 3, sealed, code).key).toEqual(key);
  expect(() => openWithCode(7, 4, sealed, code)).toThrow(Unopened);
  expect(() => openWithCode(7, 3, sealed, newCode())).toThrow(Unopened);
});

test("the numbers cover every device", async () => {
  const numbers = await compareNumbers("c", ["a", "b"]);
  expect(numbers.every((n) => /^\d{5}$/.test(n))).toBe(true);
  expect(await compareNumbers("c", ["b", "a", "b"])).toEqual(numbers);
  expect(await compareNumbers("c", ["a"])).not.toEqual(numbers);
});
