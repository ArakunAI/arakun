// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import { AccountWorkerVerifier, StaticVerifier, verifierFor } from "../src/auth";

function fakeAccountWorker(status: number, body: unknown) {
  const calls: Request[] = [];
  const f = (async (input: RequestInfo | URL, init?: RequestInit) => {
    calls.push(new Request(input, init));
    return new Response(JSON.stringify(body), { status });
  }) as typeof fetch;
  return { f, calls };
}

describe("verifiers", () => {
  it("asks the account Worker's /me with the bearer token", async () => {
    const { f, calls } = fakeAccountWorker(200, {
      github_id: 1001,
      login: "ada",
      flags: ["canvas", 7],
    });
    const v = new AccountWorkerVerifier("https://accounts.test", f);
    expect(await v.verify("tok")).toEqual({ id: "1001", login: "ada", flags: ["canvas"] });
    expect(calls[0]?.url).toBe("https://accounts.test/me");
    expect(calls[0]?.headers.get("authorization")).toBe("Bearer tok");
  });

  it("treats 401 as no session and other failures as errors", async () => {
    expect(
      await new AccountWorkerVerifier("https://a.test", fakeAccountWorker(401, {}).f).verify("x"),
    ).toBeNull();
    await expect(
      new AccountWorkerVerifier("https://a.test", fakeAccountWorker(500, {}).f).verify("x"),
    ).rejects.toThrow(/500/);
    await expect(
      new AccountWorkerVerifier("https://a.test", fakeAccountWorker(200, {}).f).verify("x"),
    ).rejects.toThrow(/github_id/);
  });

  it("uses fixed tokens only outside production and without an account origin", async () => {
    expect(await new StaticVerifier("a:1, b:2").verify("b")).toEqual({ id: "2" });
    expect(await new StaticVerifier("a:1:canvas+x").verify("a")).toEqual({
      id: "1",
      flags: ["canvas", "x"],
    });
    expect(
      await verifierFor({
        DEPLOY_ENV: "development",
        ACCOUNT_ORIGIN: "",
        DEV_TOKENS: "a:1",
      }).verify("a"),
    ).toEqual({ id: "1" });
    expect(
      await verifierFor({
        DEPLOY_ENV: "production",
        ACCOUNT_ORIGIN: "",
        DEV_TOKENS: "a:1",
      } as never).verify("a"),
    ).toBeNull();
    expect(
      verifierFor({
        DEPLOY_ENV: "production",
        ACCOUNT_ORIGIN: "https://app.arakun.dev",
        DEV_TOKENS: "a:1",
      }),
    ).toBeInstanceOf(AccountWorkerVerifier);
  });
});
