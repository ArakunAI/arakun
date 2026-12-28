import { actions, answerMessage, category, readAsk, readNotice, subject, subtitle } from "./notice";
import { decrypt, fromB64url, makeKeys, openSealed, publicKey, PushFailure, readKeys, storeKeys, b64url } from "./webpush";

const b64 = (s: string) => fromB64url(s)!;

// The user agent's keys and the message in RFC 8291 Appendix A, as the Swift
// and Kotlin tests have them.
const rfcKeys = { secret: b64("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94"), auth: b64("BTBZMqHH6r4Tts7J_aSIgg") };
const rfcBody = b64(
  "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
);
// A notice sealed to `rfcKeys` the way core/src/phone/push.rs seals one, with
// five zero bytes of padding after the delimiter.
const paddedNotice =
  "AAECAwQFBgcICQoLDA0ODwAAEABBBMI-9dwJM25aCrYnGb2s7YEUVwrFyD4jrsaqGUYlrosfH6Mfx-vx6c5Eta6FMaffzAJPdmUOx5ngcfuyzp1gIENPpQy46bMS7f-3Oc-ty7mrrREnxX6w9BMjER4xoOnSTwNB_BfR6FyO80O7xhd3bFc9t0ge6OJkCkvw2KkesErz2BR5MQfDS3iYu6uPEjja11bsvZEh1Wq3GxCbRrxPBYnhSWK2680QSw";

const failure = (f: () => unknown) => {
  try {
    f();
  } catch (e) {
    return e instanceof PushFailure ? e.why : String(e);
  }
  return "no failure";
};

describe("opening a notice", () => {
  it("decrypts the RFC 8291 example", () => {
    expect(b64url(publicKey(rfcKeys))).toBe("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4");
    expect(new TextDecoder().decode(decrypt(rfcBody, rfcKeys))).toBe("When I grow up, I want to be a watermelon");
  });

  it("reads a notice the computer sealed, padding and all", () => {
    const n = readNotice(openSealed(paddedNotice, rfcKeys));
    expect(n).toEqual({ kind: "input", session: "s1", title: "Fix the relay", body: "Allow cargo test?", environment: "", env: "", secs: null, ask: null });
    expect(readNotice(openSealed(paddedNotice + "==", rfcKeys))).toEqual(n);
  });

  it("refuses what is not for these keys, or was changed", () => {
    expect(failure(() => decrypt(rfcBody, makeKeys()))).toBe("does not decrypt");
    const bad = rfcBody.slice();
    bad[bad.length - 1] ^= 1;
    expect(failure(() => decrypt(bad, rfcKeys))).toBe("does not decrypt");
    const salt = rfcBody.slice();
    salt[0] ^= 1;
    expect(failure(() => decrypt(salt, rfcKeys))).toBe("does not decrypt");
  });

  it("refuses a broken header", () => {
    expect(failure(() => decrypt(rfcBody.slice(0, 20), rfcKeys))).toBe("header");
    const idlen = rfcBody.slice();
    idlen[20] = 64;
    expect(failure(() => decrypt(idlen, rfcKeys))).toBe("key id");
    expect(failure(() => decrypt(rfcBody.slice(0, 21 + 65 + 16), rfcKeys))).toBe("short");
    const rs = rfcBody.slice();
    new DataView(rs.buffer).setUint32(16, 18);
    expect(failure(() => decrypt(rs, rfcKeys))).toBe("more than one record");
    // Not a point on the curve.
    const key = rfcBody.slice();
    key[22] ^= 1;
    expect(failure(() => decrypt(key, rfcKeys))).toBe("sender key");
    expect(failure(() => openSealed("not base64!", rfcKeys))).toBe("e");
    // The RFC's plaintext is not JSON.
    expect(failure(() => openSealed(b64url(rfcBody), rfcKeys))).toBe("notice");
  });

  it("keeps keys and reads them back", () => {
    const k = makeKeys();
    expect(publicKey(k)).toHaveLength(65);
    expect(publicKey(k)[0]).toBe(4);
    expect(readKeys(storeKeys(k))).toEqual(k);
    expect(readKeys(storeKeys(k).slice(0, 60))).toBeNull();
    expect(readKeys(b64url(new Uint8Array(48)))).toBeNull();
    expect(storeKeys(makeKeys())).not.toBe(storeKeys(k));
  });
});

const permission = {
  kind: "input",
  session: "s1",
  title: "Fix the relay",
  body: "Needs permission: cargo test",
  ask: {
    type: "permission",
    tool_call_id: "t1",
    options: [
      { id: "yes", name: "Allow", kind: "allow_once" },
      { id: "no", name: "Deny", kind: "reject_once" },
    ],
  },
};

describe("what a notice says", () => {
  it("has a subtitle with the environment and the turn's length", () => {
    expect(readNotice({ kind: "done", session: "s1", title: "t", body: "b", env: "app", secs: 252 })?.secs).toBe(252);
    expect(subtitle("app", 252)).toBe("app · 4m 12s");
    expect(subtitle("app", 42)).toBe("app · 42s");
    expect(subtitle("app", 60)).toBe("app · 1m 0s");
    expect(subtitle("app", null)).toBe("app");
    expect(subtitle("", 90)).toBe("");
  });

  it("needs a session", () => {
    expect(readNotice({ kind: "done", title: "t" })).toBeNull();
    expect(readNotice([])).toBeNull();
    // The account host's own is about an environment.
    expect(readNotice({"kind":"keychain","environment":"abcdefghijklmnop","title":"lumen needs your keychain","body":"Open Arakun to unlock it."})).toMatchObject({ kind: "keychain", session: "", environment: "abcdefghijklmnop", title: "lumen needs your keychain" });
    expect(readNotice({ session: "s9", environment: "x" })?.environment).toBe("");
    // A failed run is about its automation, on the computer that has it.
    const run = readNotice({ kind: "error", automation: "7", computer: "abc123", title: "Nightly tests", body: "Stopped at step 2: exit code 1" })!;
    expect(run).toMatchObject({ kind: "error", session: "", environment: "", automation: "7", computer: "abc123" });
    expect(subject(run)).toBe("automation:abc123:7");
    expect(readNotice({ session: "s9", automation: "7" })?.automation).toBeUndefined();
    expect(readNotice({ session: "s9" })).toEqual({ kind: "", session: "s9", environment: "", title: "", body: "", env: "", secs: null, ask: null });
  });

  it("gives a permission a button per option, allowing only unlocked", () => {
    const ask = readNotice(permission)!.ask!;
    expect(actions(ask)).toEqual([
      { id: "option:yes", title: "Allow", unlock: true, destructive: false, typed: false },
      { id: "option:no", title: "Deny", unlock: false, destructive: true, typed: false },
    ]);
    expect(answerMessage(ask, "s1", "option:yes")).toEqual({ type: "permission", session: "s1", option: "yes", tool_call_id: "t1" });
    expect(answerMessage(ask, "s1", "option:maybe")).toBeNull();
    expect(answerMessage(ask, "s1", "reply", "yes")).toBeNull();
  });

  it("gives a question a button per choice", () => {
    const ask = readAsk({ type: "question", tool_call_id: "t2", choices: ["Postgres", "SQLite"] })!;
    expect(actions(ask).map((a) => a.id)).toEqual(["choice:0", "choice:1"]);
    expect(answerMessage(ask, "s1", "choice:1")).toEqual({ type: "answer", session: "s1", answers: ["SQLite"], tool_call_id: "t2" });
    expect(answerMessage(ask, "s1", "choice:2")).toBeNull();
  });

  it("takes a typed reply to a question without choices", () => {
    const ask = readAsk({ type: "question", tool_call_id: "t3", choices: [] })!;
    expect(actions(ask)).toEqual([{ id: "reply", title: "Reply", unlock: false, destructive: false, typed: true }]);
    expect(answerMessage(ask, "s1", "reply", "  use the staging one \n")?.answers).toEqual(["use the staging one"]);
    expect(answerMessage(ask, "s1", "reply", "   ")).toBeNull();
    expect(answerMessage(ask, "s1", "reply")).toBeNull();
  });

  it("gives no buttons for what the app can't answer", () => {
    expect(readAsk({ type: "permission", options: [{ id: "a", name: "A", kind: "allow_once" }] })).toBeNull();
    expect(readAsk({ type: "survey", tool_call_id: "t" })).toBeNull();
    expect(readAsk({ type: "permission", tool_call_id: "t", options: [] })).toBeNull();
    expect(readAsk({ type: "question", tool_call_id: "t", choices: ["a", "b", "c", "d"] })).toBeNull();
    expect(readNotice({ kind: "done", session: "s1", ask: { type: "question", tool_call_id: "t", choices: [] } })?.ask).toBeNull();
  });

  it("shares a category between the same buttons", () => {
    const a = readAsk({ type: "question", tool_call_id: "t1", choices: ["A", "B"] })!;
    const b = readAsk({ type: "question", tool_call_id: "t2", choices: ["A", "B"] })!;
    const c = readAsk({ type: "question", tool_call_id: "t1", choices: ["A", "C"] })!;
    expect(category(a)).toBe(category(b));
    expect(category(a)).not.toBe(category(c));
    expect(category(a)).toMatch(/^ask\.[0-9a-f]+$/);
  });
});
