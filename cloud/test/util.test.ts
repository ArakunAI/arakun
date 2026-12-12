// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import { BodyTimeout, accountHosts, b64url, bodyBytes, bodyText, fromB64url } from "../src/util";

describe("accountHosts", () => {
  it("lists the hosts in lower case, the canonical one first", () => {
    expect(accountHosts({ ACCOUNT_HOSTS: " App.Arakun.dev , app.arakun.ai,," })).toEqual(["app.arakun.dev", "app.arakun.ai"]);
  });

  it("is empty when unset or blank", () => {
    expect(accountHosts({})).toEqual([]);
    expect(accountHosts({ ACCOUNT_HOSTS: " , " })).toEqual([]);
  });
});

describe("fromB64url", () => {
  it("reads strict base64url without padding", () => {
    expect(fromB64url("AA")).toEqual(new Uint8Array([0]));
    expect(fromB64url("_-8")).toEqual(new Uint8Array([0xff, 0xef]));
    expect(fromB64url("")).toEqual(new Uint8Array([]));
    const bytes = crypto.getRandomValues(new Uint8Array(65));
    expect(fromB64url(b64url(bytes))).toEqual(bytes);
  });

  it("refuses a second spelling of the same bytes", () => {
    // "AB" decodes to the same zero byte as "AA": only its unused bits differ.
    expect(atob("AB==")).toBe(atob("AA=="));
    expect(fromB64url("AB")).toBeNull();
    expect(fromB64url("AAB")).toBeNull();
    expect(fromB64url("AA==")).toBeNull();
    expect(fromB64url("+/8")).toBeNull();
    expect(fromB64url("A")).toBeNull();
  });
});

/// A body that sends `first` and then nothing more, without ending.
function stalled(first: string): Request {
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(new TextEncoder().encode(first));
    },
  });
  return new Request("https://teams.test/x", { method: "POST", body, duplex: "half" } as RequestInit);
}

describe("bodyBytes", () => {
  it("reads a body up to the limit", async () => {
    const request = new Request("https://teams.test/x", { method: "POST", body: "hello" });
    expect(new TextDecoder().decode((await bodyBytes(request, 5))!)).toBe("hello");
    expect(await bodyBytes(new Request("https://teams.test/x", { method: "POST", body: "hello!" }), 5)).toBeNull();
  });

  it("gives up on a body that does not arrive in time", async () => {
    await expect(bodyBytes(stalled("<h1>"), 1024, 20)).rejects.toBeInstanceOf(BodyTimeout);
  });

  it("is no body at all for a caller that wants text", async () => {
    const original = globalThis.setTimeout;
    // The default deadline, made short for the test.
    globalThis.setTimeout = ((fn: () => void) => original(fn, 20)) as typeof setTimeout;
    try {
      expect(await bodyText(stalled("{"), 1024)).toBeNull();
    } finally {
      globalThis.setTimeout = original;
    }
  });
});
