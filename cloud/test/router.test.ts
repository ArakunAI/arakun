// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { createExecutionContext, env, SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import worker from "../src/index";

const LABEL = "k7f3q2m4xwab4c5d";

/** The page's scripts, as its index.html names them: Expo's export hashes the names. */
async function pageScripts(host = "app.arakun.dev"): Promise<string[]> {
  const html = await (await SELF.fetch(`https://${host}/`)).text();
  const all = [...html.matchAll(/src="(\/_expo\/static\/js\/web\/[^"]+\.js)"/g)].map((m) => m[1]!);
  expect(all.length).toBeGreaterThan(0);
  return all;
}

const pageScript = async () => (await pageScripts()).at(-1)!;

describe("the one Worker", () => {
  it("tells an old app or page under a label to update", async () => {
    const res = await SELF.fetch(`https://${LABEL}.arakun.dev/_relay`);
    expect(res.status).toBe(410);
    expect(await res.json()).toEqual({ update: true });
  });

  it("serves the teams API on a host that is not a label", async () => {
    const res = await SELF.fetch("https://app.arakun.dev/healthz");
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ ok: true, cloud_stopped: false });
  });

  it("keeps the relay's paths out of the teams host", async () => {
    const res = await SELF.fetch("https://app.arakun.dev/_relay");
    expect(res.status).toBe(404);
  });

  it("serves the phone page on the account host", async () => {
    const res = await SELF.fetch("https://app.arakun.dev/");
    expect(res.status).toBe(200);
    expect(res.headers.get("Content-Type")).toMatch(/^text\/html/);
    const html = await res.text();
    expect(html).toContain('<div id="root"></div>');
    expect(html).toMatch(/<script src="\/_expo\/static\/js\/web\/[^"]+\.js" defer><\/script>/);
  });

  it("serves the page at each of its addresses, so a reload shows the same screen", async () => {
    const page = await (await SELF.fetch("https://app.arakun.dev/")).text();
    for (const path of ["/settings", "/s/abc", "/s/abc?sheet=changes", "/computers", "/pair"]) {
      const res = await SELF.fetch(`https://app.arakun.dev${path}`);
      expect(res.status, path).toBe(200);
      expect(res.headers.get("Content-Type"), path).toMatch(/^text\/html/);
      expect(res.headers.get("Content-Security-Policy"), path).toContain("script-src 'self'");
      expect(await res.text(), path).toBe(page);
    }
    // Not one of its addresses: no page.
    for (const path of ["/_admin/labels", "/pc", "/nope"]) expect((await SELF.fetch(`https://app.arakun.dev${path}`)).status, path).toBe(404);
  });

  it("serves the page with a policy that keeps it to its own host", async () => {
    const res = await SELF.fetch("https://app.arakun.dev/");
    const csp = res.headers.get("Content-Security-Policy") ?? "";
    for (const part of [
      "default-src 'self'",
      "script-src 'self'",
      "connect-src 'self' wss://app.arakun.dev",
      "img-src 'self' data: blob: https:",
      "style-src 'self' 'unsafe-inline'",
      "frame-ancestors 'none'",
      "base-uri 'none'",
      "form-action 'self' https://github.com",
    ]) {
      expect(csp, part).toContain(part);
    }
    expect(csp).not.toContain("unsafe-eval");
    expect(res.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(res.headers.get("Referrer-Policy")).toBe("no-referrer");
    // Its script and service worker too.
    for (const path of [await pageScript(), "/sw.js"]) {
      const file = await SELF.fetch(`https://app.arakun.dev${path}`);
      expect(file.headers.get("Content-Security-Policy"), path).toBe(csp);
    }
  });

  it("serves the page's script on the account host", async () => {
    let code = "";
    for (const path of await pageScripts()) {
      const res = await SELF.fetch(`https://app.arakun.dev${path}`);
      expect(res.status, path).toBe(200);
      expect(res.headers.get("Content-Type"), path).toMatch(/javascript/);
      expect(res.headers.get("Cache-Control"), path).not.toBe("no-store");
      code += await res.text();
    }
    // The bundle carries the protocol (mobile/src/lib/relay.js) and sets it up as RELAY.
    expect(code).toContain("RELAY");
    // A missing file of the build is not the page.
    const gone = await SELF.fetch("https://app.arakun.dev/_expo/static/js/web/gone.js");
    expect(gone.status).toBe(404);
  });

  it("keeps unknown API paths JSON", async () => {
    for (const path of ["/machines/nope/x", "/auth/nope", "/me/x", "/sessions/x", "/notices/x", "/admin/nope", "/teams/x/y/z", "/_relay"]) {
      const res = await SELF.fetch(`https://app.arakun.dev${path}`);
      // The operator's routes ask for the admin secret before anything else.
      expect(res.status, path).toBe(path.startsWith("/admin/") ? 401 : 404);
      expect(res.headers.get("Content-Type"), path).toMatch(/^application\/json/);
      expect(res.headers.get("Cache-Control"), path).toBe("no-store");
    }
  });

  it("answers a page that is not there with the assets' 404, not the API's", async () => {
    const res = await SELF.fetch("https://app.arakun.dev/nope.txt");
    expect(res.status).toBe(404);
    expect(res.headers.get("Content-Type") ?? "").not.toMatch(/^application\/json/);
  });

  it("does not serve the page for a request that changes something", async () => {
    const res = await SELF.fetch("https://app.arakun.dev/", { method: "POST" });
    expect(res.status).toBe(404);
    expect(res.headers.get("Content-Type")).toMatch(/^application\/json/);
  });
});

describe("the account host", () => {
  const HOSTS = "app.arakun.ai,app.arakun.dev";
  const withHosts = (url: string, init?: RequestInit) => worker.fetch(new Request(url, init), { ...env, ACCOUNT_HOSTS: HOSTS }, createExecutionContext());

  it("is any host that is not a label while ACCOUNT_HOSTS is unset", async () => {
    for (const host of ["app.arakun.dev", "other.arakun.dev", "arakun-cloud.someone.workers.dev"]) {
      const res = await SELF.fetch(`https://${host}/healthz`);
      expect(res.status, host).toBe(200);
    }
  });

  it("is each host in ACCOUNT_HOSTS once it is set, and an old label host still says update", async () => {
    for (const host of ["app.arakun.dev", "app.arakun.ai"]) {
      expect((await withHosts(`https://${host}/healthz`)).status, host).toBe(200);
    }
    expect((await withHosts("https://app.arakun.ai/")).status).toBe(200);
    for (const host of ["other.arakun.dev", "other.arakun.ai", "app.arakun.ai.example.com", "arakun.ai"]) {
      for (const path of ["/healthz", "/", "/me", "/auth/github/start", "/machines"]) {
        const res = await withHosts(`https://${host}${path}`);
        expect(res.status, host + path).toBe(404);
        expect(res.headers.get("Content-Type"), host + path).toMatch(/^application\/json/);
      }
    }
    expect((await withHosts(`https://${LABEL}.arakun.dev/_relay`)).status).toBe(410);
  });

  it("takes the list with spaces and capitals", async () => {
    const res = await worker.fetch(new Request("https://app.arakun.ai/healthz"), { ...env, ACCOUNT_HOSTS: " App.Arakun.dev , APP.arakun.ai " }, createExecutionContext());
    expect(res.status).toBe(200);
  });

  it("sends the page and the start of a web sign-in from a former host to the first one", async () => {
    for (const path of ["/", "/frame.html", "/assets/app.js", "/sw.js", "/nope.txt", "/?pair=abc", "/auth/github/start", "/auth/github/start?next=%2F"]) {
      const res = await withHosts(`https://app.arakun.dev${path}`, { redirect: "manual" });
      expect(res.status, path).toBe(301);
      expect(res.headers.get("Location"), path).toBe(`https://app.arakun.ai${path}`);
    }
    const head = await withHosts("https://app.arakun.dev/", { method: "HEAD", redirect: "manual" });
    expect(head.status).toBe(301);
    // On the first host itself, the page and the sign-in answer.
    expect((await withHosts("https://app.arakun.ai/", { redirect: "manual" })).status).toBe(200);
    expect((await withHosts("https://app.arakun.ai/auth/github/start", { redirect: "manual" })).status).not.toBe(301);
  });

  it("keeps the API, the sockets and every POST on a former host", async () => {
    const dev = (path: string, init?: RequestInit) => withHosts(`https://app.arakun.dev${path}`, { redirect: "manual", ...init });
    expect((await dev("/healthz")).status).toBe(200);
    for (const path of ["/me", "/sessions", "/machines", "/auth/config", "/auth/github/callback?code=x&state=y", "/admin/nope"]) {
      expect((await dev(path)).status, path).not.toBe(301);
    }
    const socket = await dev("/machines/abcdefghij234567/ws?page=0a1b2c3d", { headers: { Upgrade: "websocket" } });
    expect(socket.status).not.toBe(301);
    for (const path of ["/", "/auth/github", "/auth/github/start", "/auth/logout"]) {
      const res = await dev(path, { method: "POST" });
      expect(res.status, path).not.toBe(301);
      expect(res.headers.get("Content-Type"), path).toMatch(/^application\/json/);
    }
  });

  it("lets the page on the first host connect to its own host only", async () => {
    const csp = (await withHosts("https://app.arakun.ai/")).headers.get("Content-Security-Policy") ?? "";
    expect(csp).toContain("connect-src 'self' wss://app.arakun.ai");
  });

  it("takes a cookie request from the page on the same host, on either name", async () => {
    const cookieFrom = (host: string, origin: string) =>
      withHosts(`https://${host}/me/sign-in/github`, { method: "DELETE", headers: { Cookie: "__Host-arakun_session=x", Origin: origin } });
    for (const host of ["app.arakun.dev", "app.arakun.ai"]) {
      const res = await cookieFrom(host, `https://${host}`);
      expect(res.status, host).toBe(401);
    }
    // A cookie is per host, so the other name is another origin.
    const cross = await cookieFrom("app.arakun.ai", "https://app.arakun.dev");
    expect(cross.status).toBe(403);
    expect(await cross.json()).toEqual({ error: "the request comes from another origin" });
  });
});
