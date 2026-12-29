// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// The Worker against a real R2 bucket inside workerd: what a link shows, and
// that a shared page never gets this host's origin.
import { SELF, env } from "cloudflare:test";
import { beforeEach, describe, expect, it } from "vitest";
import worker, { pagePolicy, rawPolicy } from "../worker/index";

const ID = "abcdefghijklmnopqrstuvwx";
const PAGE = "<!doctype html><title>Hello</title><script>document.cookie</script>";

function get(path: string, init?: RequestInit): Promise<Response> {
  return SELF.fetch(`https://artifacts.test${path}`, init);
}

/// Stores a page as the cloud Worker does.
async function store(id = ID, title = "Café plan"): Promise<void> {
  await env.ARTIFACTS.put(id, PAGE, {
    httpMetadata: { contentType: "text/html; charset=utf-8" },
    customMetadata: { title: encodeURIComponent(title), created_at: "1700000000" },
  });
}

beforeEach(async () => {
  for (const o of (await env.ARTIFACTS.list()).objects) await env.ARTIFACTS.delete(o.key);
});

describe("GET /raw/<id>", () => {
  it("serves the page sandboxed, with no origin of this host", async () => {
    await store();
    const res = await get(`/raw/${ID}`);
    expect(res.status).toBe(200);
    expect(await res.text()).toBe(PAGE);
    expect(res.headers.get("Content-Type")).toBe("text/html; charset=utf-8");
    const policy = res.headers.get("Content-Security-Policy")!;
    expect(policy).toBe(rawPolicy());
    const sandbox = policy.split("; ")[0]!;
    expect(sandbox).toMatch(/^sandbox allow-scripts /);
    // With it the page would be a page of artifacts.arakun.dev.
    expect(sandbox).not.toContain("allow-same-origin");
    expect(sandbox).not.toContain("allow-top-navigation");
    expect(policy).toContain("form-action 'none'");
    expect(policy).toContain("frame-ancestors 'self'");
    expect(res.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(res.headers.get("Referrer-Policy")).toBe("no-referrer");
    expect(res.headers.get("X-Robots-Tag")).toBe("noindex");
    expect(res.headers.get("Cache-Control")).toBe("no-cache");
  });

  it("is HTML whatever type was stored", async () => {
    await env.ARTIFACTS.put(ID, PAGE, { httpMetadata: { contentType: "application/javascript" } });
    const res = await get(`/raw/${ID}`);
    expect(res.headers.get("Content-Type")).toBe("text/html; charset=utf-8");
    expect(res.headers.get("Content-Security-Policy")).toBe(rawPolicy());
    await res.text();
  });

  it("answers 304 to the same ETag, and a HEAD without the body", async () => {
    await store();
    const first = await get(`/raw/${ID}`);
    const etag = first.headers.get("ETag")!;
    await first.text();
    expect(etag).toBeTruthy();
    const again = await get(`/raw/${ID}`, { headers: { "If-None-Match": etag } });
    expect(again.status).toBe(304);
    expect(again.headers.get("Content-Security-Policy")).toBe(rawPolicy());
    const head = await get(`/raw/${ID}`, { method: "HEAD" });
    expect(head.status).toBe(200);
    expect(await head.text()).toBe("");
  });

  it("is a 404 for an unknown, removed or misspelled ID", async () => {
    for (const path of [`/raw/${ID}`, "/raw/short", "/raw/ABCDEFGHIJKLMNOPQRSTUVWX", `/raw/${ID}/more`, "/raw/"]) {
      const res = await get(path);
      expect(res.status, path).toBe(404);
      expect(res.headers.get("Content-Type"), path).not.toContain("text/html");
      await res.text();
    }
    await store();
    await env.ARTIFACTS.delete(ID);
    const gone = await get(`/raw/${ID}`);
    expect(gone.status).toBe(404);
    await gone.text();
  });
});

describe("GET /api/shares/<id>", () => {
  it("says what the artifact is called", async () => {
    await store();
    const res = await get(`/api/shares/${ID}`);
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ id: ID, title: "Café plan", size: PAGE.length, created_at: 1700000000 });
    expect(res.headers.get("Cache-Control")).toBe("no-store");
  });

  it("names a page stored without a title", async () => {
    await env.ARTIFACTS.put(ID, PAGE, { customMetadata: { title: "%E0%A4%A" } });
    const body = await (await get(`/api/shares/${ID}`)).json<{ title: string; created_at: number }>();
    expect(body.title).toBe("Untitled");
    expect(body.created_at).toBeGreaterThan(1700000000);
  });

  it("is a JSON 404 for an unknown ID or path", async () => {
    for (const path of [`/api/shares/${ID}`, "/api/shares/nope", "/api/shares", "/api/other"]) {
      const res = await get(path);
      expect(res.status, path).toBe(404);
      expect(await res.json(), path).toHaveProperty("error");
    }
  });
});

describe("POST /api/report", () => {
  const HOST = "https://artifacts.test";
  const BODY = JSON.stringify({ id: ID, reason: "harmful", note: "" });
  let seen: { url: string; method: string; headers: Headers; body: string }[] = [];
  let answer: () => Response;
  const CLOUD = {
    fetch: async (input: RequestInfo | URL, init?: RequestInit) => {
      const req = new Request(input, init);
      seen.push({ url: req.url, method: req.method, headers: req.headers, body: await req.text() });
      return answer();
    },
  } as unknown as Fetcher;
  const send = (headers: Record<string, string>, over: Partial<Env> = {}) =>
    worker.fetch(new Request(`${HOST}/api/report`, { method: "POST", headers, body: BODY }), { ...env, CLOUD, CLOUD_ORIGIN: "https://cloud.test", ...over });

  beforeEach(() => {
    seen = [];
    answer = () => Response.json({ ok: true }, { status: 202 });
  });

  it("goes to the cloud Worker with the visitor's address and nothing else of theirs", async () => {
    const res = await send({ Origin: HOST, "CF-Connecting-IP": "10.0.0.1", Cookie: "a=b", Authorization: "Bearer x" });
    expect(res.status).toBe(202);
    expect(seen).toHaveLength(1);
    expect(seen[0]).toMatchObject({ url: "https://cloud.test/artifacts/report", method: "POST", body: BODY });
    expect(seen[0]!.headers.get("CF-Connecting-IP")).toBe("10.0.0.1");
    expect(seen[0]!.headers.get("Cookie")).toBeNull();
    expect(seen[0]!.headers.get("Authorization")).toBeNull();
  });

  it("answers what the cloud Worker did, and 502 when it did not", async () => {
    answer = () => Response.json({ error: "too many requests" }, { status: 429 });
    expect((await send({ Origin: HOST })).status).toBe(429);
    answer = () => {
      throw new Error("down");
    };
    expect((await send({ Origin: HOST })).status).toBe(502);
  });

  it("is refused from a shared page, whose origin is null, and on the old host", async () => {
    expect((await send({})).status).toBe(403);
    for (const Origin of ["null", "https://elsewhere.test"]) expect((await send({ Origin })).status).toBe(403);
    expect((await send({ Origin: HOST }, { CANONICAL_HOST: "artifacts.arakun.ai" })).status).toBe(405);
    expect(seen).toEqual([]);
  });
});

describe("the rest", () => {
  it("takes nothing but GET and HEAD", async () => {
    await store();
    for (const method of ["POST", "PUT", "DELETE"]) {
      const res = await get(`/raw/${ID}`, { method });
      expect(res.status, method).toBe(405);
      await res.text();
    }
    expect(await env.ARTIFACTS.head(ID)).not.toBeNull();
  });

  it("puts the page policy on our own page, which may frame only this host", async () => {
    // The assets are the build, which the tests do not make.
    const assets = { fetch: async () => new Response("<!doctype html>", { headers: { "Content-Type": "text/html" } }) } as unknown as Fetcher;
    const res = await worker.fetch(new Request(`https://artifacts.test/${ID}`), { ...env, ASSETS: assets });
    expect(await res.text()).toBe("<!doctype html>");
    expect(res.headers.get("Content-Security-Policy")).toBe(pagePolicy());
    expect(pagePolicy()).toContain("frame-src 'self'");
    expect(pagePolicy()).toContain("script-src 'self'");
    expect(res.headers.get("X-Robots-Tag")).toBe("noindex");
  });
});

describe("the old host", () => {
  const at = (url: string, host?: string) => worker.fetch(new Request(url), { ...env, CANONICAL_HOST: host });

  it("sends every path to the same path and query on CANONICAL_HOST", async () => {
    for (const path of [`/${ID}`, `/${ID}?v=2&x=a%20b`, `/raw/${ID}`, `/api/shares/${ID}`, "/"]) {
      const res = await at(`https://artifacts.arakun.dev${path}`, "artifacts.arakun.ai");
      expect(res.status, path).toBe(301);
      expect(res.headers.get("Location"), path).toBe(`https://artifacts.arakun.ai${path}`);
    }
  });

  it("is not sent on from CANONICAL_HOST itself, nor anywhere while it is unset", async () => {
    await store();
    const here = await at(`https://Artifacts.Arakun.ai/api/shares/${ID}`, "artifacts.arakun.ai");
    expect(here.status).toBe(200);
    await here.text();
    const unset = await at(`https://artifacts.arakun.dev/api/shares/${ID}`);
    expect(unset.status).toBe(200);
    await unset.text();
  });
});
