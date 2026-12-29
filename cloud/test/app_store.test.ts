// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import { addTester, connected, reinvite, removeTester, StoreError } from "../src/stores/app_store";
import { appStore, readJwt } from "./helpers";

const EMAIL = "me@icloud.com";
let store: typeof env;

beforeEach(() => {
  store = { ...env, ...appStore.env() };
});

const failure = (run: Promise<unknown>) =>
  run.then(
    () => null,
    (e: unknown) => e as StoreError,
  );

it("is connected only with all four values", () => {
  expect(connected(env)).toBe(false);
  expect(connected(store)).toBe(true);
  for (const key of ["ASC_KEY", "ASC_KEY_ID", "ASC_ISSUER_ID", "ASC_BETA_GROUP"]) expect(connected({ ...store, [key]: undefined }), key).toBe(false);
});

describe("adding a tester", () => {
  it("creates them in the group, with a token Apple takes", async () => {
    const ref = await addTester(store, EMAIL);
    expect(appStore.group).toEqual(new Set([ref]));
    expect(appStore.calls.map((c) => c.line)).toEqual(["POST /v1/betaTesters"]);
    expect(appStore.calls[0]!.body).toEqual({
      data: { type: "betaTesters", attributes: { email: EMAIL }, relationships: { betaGroups: { data: [{ type: "betaGroups", id: "group-1" }] } } },
    });
    const { ok, header, claims } = await readJwt(appStore.calls[0]!.authorization.replace("Bearer ", ""));
    expect(ok).toBe(true);
    expect(header).toEqual({ alg: "ES256", kid: "ASC123", typ: "JWT" });
    expect(claims).toMatchObject({ iss: "issuer-1", aud: "appstoreconnect-v1" });
    expect(Number(claims["exp"]) - Number(claims["iat"])).toBeLessThanOrEqual(20 * 60);
  });

  it("adds one Apple knows already, and never one with a similar email", async () => {
    appStore.testers.set("other", `x${EMAIL}`);
    appStore.testers.set("known", EMAIL.toUpperCase());
    expect(await addTester(store, EMAIL)).toBe("known");
    expect(appStore.group).toEqual(new Set(["known"]));
  });

  it("says what Apple said, without the email and cut to 500 characters", async () => {
    appStore.refuses = { status: 409, detail: `${EMAIL} can't be added. ${"x".repeat(600)}` };
    const e = await failure(addTester(store, EMAIL));
    expect(e).toBeInstanceOf(StoreError);
    expect(e!.message).toContain("App Store Connect: the email can't be added.");
    expect(e!.message).toHaveLength(500);
  });

  it("says when Apple can't be reached or the key is wrong", async () => {
    appStore.refuses = "throw";
    expect((await failure(addTester(store, EMAIL)))!.message).toContain("could not be reached");
    expect((await failure(addTester({ ...store, ASC_KEY: "no", ASC_KEY_ID: "OTHER" }, EMAIL)))!.message).toContain("not a valid .p8 key");
  });
});

describe("removing a tester", () => {
  it("takes them out by ID, or by email when they were added by hand", async () => {
    const ref = await addTester(store, EMAIL);
    await removeTester(store, ref, EMAIL);
    expect(appStore.group.size).toBe(0);
    appStore.group.add(ref);
    await removeTester(store, null, EMAIL);
    expect(appStore.group.size).toBe(0);
  });

  it("is done when Apple has no such tester, but not when the group is wrong", async () => {
    await removeTester(store, null, EMAIL);
    await removeTester(store, "gone", EMAIL);
    const ref = await addTester(store, EMAIL);
    expect(await failure(removeTester({ ...store, ASC_BETA_GROUP: "wrong" }, ref, EMAIL))).toBeInstanceOf(StoreError);
  });
});

it("sends the invite again for the group's app", async () => {
  await reinvite(store, "tester-9", EMAIL);
  expect(appStore.calls.map((c) => c.line)).toEqual(["GET /v1/betaGroups/group-1/app", "POST /v1/betaTesterInvitations"]);
  expect(appStore.calls[1]!.body).toEqual({
    data: {
      type: "betaTesterInvitations",
      relationships: { app: { data: { type: "apps", id: "app-1" } }, betaTester: { data: { type: "betaTesters", id: "tester-9" } } },
    },
  });
});
