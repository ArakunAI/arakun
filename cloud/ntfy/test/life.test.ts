// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import { BACKSTOP_MS, INSTANCE, NtfyLife, forwarded, startEnv, type Box, type Store } from "../src/life";

/// A container that is up after `failures` refused health checks.
function fakeBox(failures = 0) {
  const calls = { starts: [] as ContainerStartupOptions[], timeouts: [] as number[], destroyed: 0, forwarded: [] as Request[] };
  let running = false;
  let refused = failures;
  const port = {
    async fetch(input: RequestInfo | URL): Promise<Response> {
      const req = input instanceof Request ? input : new Request(input);
      if (new URL(req.url).pathname === "/v1/health") {
        if (refused-- > 0) throw new Error("connection refused");
        return Response.json({ healthy: true });
      }
      calls.forwarded.push(req);
      return new Response("ok");
    },
  } as unknown as Fetcher;
  const box: Box = {
    get running() {
      return running;
    },
    images: { ntfy: "registry/ntfy@sha256:abc" },
    start(o) {
      calls.starts.push(o!);
      running = true;
    },
    monitor: () => new Promise(() => {}),
    async destroy() {
      calls.destroyed++;
      running = false;
    },
    getTcpPort: () => port,
    async setInactivityTimeout(ms) {
      calls.timeouts.push(Number(ms));
    },
  };
  return { box, calls };
}

/// The object's storage, in memory.
function memStore(): Store {
  const m = new Map<string, unknown>();
  return {
    get: (async (k: string) => m.get(k)) as Store["get"],
    put: (async (k: string, v: unknown) => {
      m.set(k, v);
    }) as Store["put"],
  };
}

const env = { NTFY_BASE_URL: "https://ntfy.example", NTFY_AUTH_USERS: "rik:$2a$10$hash:admin", NTFY_AUTH_ACCESS: " " };
const noSleep = async () => {};

describe("startEnv", () => {
  it("passes the base URL and only the auth lists that are set", () => {
    expect(startEnv(env)).toEqual({ NTFY_BASE_URL: "https://ntfy.example", NTFY_AUTH_USERS: "rik:$2a$10$hash:admin" });
  });
});

describe("forwarded", () => {
  it("replaces a client's X-Forwarded-For with its real IP", () => {
    const req = new Request("https://ntfy.example/alerts", {
      headers: { "X-Forwarded-For": "6.6.6.6", "CF-Connecting-IP": "1.2.3.4" },
    });
    expect(forwarded(req).headers.get("X-Forwarded-For")).toBe("1.2.3.4");
  });

  it("goes to the container over plain HTTP", () => {
    const req = new Request("https://ntfy.example/alerts/json?poll=1", {
      method: "POST",
      body: "hi",
      headers: { "X-Forwarded-Proto": "https", "CF-Visitor": '{"scheme":"https"}' },
    });
    const out = forwarded(req);
    expect(out.url).toBe("http://ntfy.example/alerts/json?poll=1");
    expect(out.method).toBe("POST");
    expect(out.headers.has("X-Forwarded-Proto")).toBe(false);
  });

  it("drops it when there is no client IP", () => {
    const req = new Request("https://ntfy.example/alerts", { headers: { "X-Forwarded-For": "6.6.6.6" } });
    expect(forwarded(req).headers.has("X-Forwarded-For")).toBe(false);
  });
});

describe("NtfyLife", () => {
  it("starts the container on the first request and forwards it", async () => {
    const { box, calls } = fakeBox(2);
    const life = new NtfyLife(box, env, memStore(), noSleep);
    const res = await life.fetch(new Request("https://ntfy.example/alerts", { method: "POST", body: "hi" }));
    expect(await res.text()).toBe("ok");
    expect(calls.starts).toHaveLength(1);
    expect(calls.starts[0]).toMatchObject({ image: "registry/ntfy@sha256:abc", instance: INSTANCE, enableInternet: true });
    expect(calls.timeouts).toEqual([BACKSTOP_MS]);
    expect(calls.forwarded.map((r) => new URL(r.url).pathname)).toEqual(["/alerts"]);
  });

  it("starts once for requests that come during a start", async () => {
    const { box, calls } = fakeBox(3);
    const life = new NtfyLife(box, env, memStore(), noSleep);
    await Promise.all([life.fetch(new Request("https://ntfy.example/a")), life.fetch(new Request("https://ntfy.example/b"))]);
    expect(calls.starts).toHaveLength(1);
    expect(calls.forwarded).toHaveLength(2);
  });

  it("keepUp renews the timeout of a running container without a new start", async () => {
    const { box, calls } = fakeBox();
    const life = new NtfyLife(box, env, memStore(), noSleep);
    await life.keepUp();
    await life.keepUp();
    expect(calls.starts).toHaveLength(1);
    expect(calls.timeouts).toEqual([BACKSTOP_MS, BACKSTOP_MS, BACKSTOP_MS]);
  });

  it("keepUp restarts ntfy once when the auth secrets changed", async () => {
    const { box, calls } = fakeBox();
    const store = memStore();
    await new NtfyLife(box, env, store, noSleep).keepUp();
    const changed = { ...env, NTFY_AUTH_TOKENS: "alerts:tk_new:Alerts" };
    const life = new NtfyLife(box, changed, store, noSleep);
    await life.keepUp();
    await life.keepUp();
    expect(calls.destroyed).toBe(1);
    expect(calls.starts).toHaveLength(2);
    expect(calls.starts[1]?.env).toMatchObject({ NTFY_AUTH_TOKENS: "alerts:tk_new:Alerts" });
  });

  it("restarts a container started before fingerprints were kept", async () => {
    const { box, calls } = fakeBox();
    box.start({ image: "old" });
    await new NtfyLife(box, env, memStore(), noSleep).keepUp();
    expect(calls.destroyed).toBe(1);
    expect(calls.starts).toHaveLength(2);
  });

  it("answers 503 and stops a container that never gets healthy", async () => {
    const { box, calls } = fakeBox(Number.POSITIVE_INFINITY);
    let now = 0;
    const realNow = Date.now;
    Date.now = () => now;
    try {
      const life = new NtfyLife(box, env, memStore(), async (ms) => {
        now += ms;
      });
      const res = await life.fetch(new Request("https://ntfy.example/alerts"));
      expect(res.status).toBe(503);
      expect(calls.destroyed).toBe(1);
      expect(box.running).toBe(false);
    } finally {
      Date.now = realNow;
    }
  });

  it("answers 503 without a container", async () => {
    const life = new NtfyLife(undefined, env, memStore(), noSleep);
    expect((await life.fetch(new Request("https://ntfy.example/alerts"))).status).toBe(503);
  });
});
