// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env } from "cloudflare:test";
import { expect, it } from "vitest";
import { importPkcs8, signJwt } from "../src/jwt";
import { readJwt } from "./helpers";

it("signs a token that the public half of the key verifies", async () => {
  const key = await importPkcs8(env.APNS_KEY!, { name: "ECDSA", namedCurve: "P-256" });
  const jwt = await signJwt({ alg: "ES256", kid: "K" }, { iss: "us" }, key!, { name: "ECDSA", hash: "SHA-256" });
  expect(await readJwt(jwt)).toEqual({ ok: true, header: { alg: "ES256", kid: "K" }, claims: { iss: "us" } });
});

it("answers null for a key that is not one", async () => {
  expect(await importPkcs8("not a key", { name: "ECDSA", namedCurve: "P-256" })).toBeNull();
});
