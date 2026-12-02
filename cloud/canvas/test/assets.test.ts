// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { sha256Hex } from "../src/assets";
import { api, apiJson } from "./helpers";

const svg =
  '<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>';

describe("assets", () => {
  it("uploads in one step and stores the same bytes once", async () => {
    const hash = await sha256Hex(new TextEncoder().encode(svg));
    const first = await apiJson("/assets?name=dot.svg", {
      method: "POST",
      body: svg,
      headers: { "content-type": "image/svg+xml" },
    });
    expect(first.status).toBe(201);
    expect(first.body).toMatchObject({
      hash,
      path: `/assets/${hash}.svg`,
      url: `https://canvas.test/assets/${hash}.svg`,
      type: "image/svg+xml",
      bytes: svg.length,
      deduped: false,
    });
    const again = await apiJson("/assets?name=copy.svg", {
      method: "POST",
      body: svg,
      headers: { "content-type": "image/svg+xml" },
    });
    expect(again.status).toBe(200);
    expect(again.body).toMatchObject({ hash, deduped: true });
    const listed = await env.ASSETS.list({ prefix: `assets/${hash}` });
    expect(listed.objects).toHaveLength(1);
    const rows = await env.DB.prepare("SELECT COUNT(*) AS n FROM assets WHERE hash = ?")
      .bind(hash)
      .first<{ n: number }>();
    expect(rows?.n).toBe(1);
  });

  it("serves an asset without a session, cached forever, with or without its extension", async () => {
    const up = await apiJson("/assets", {
      method: "POST",
      body: "hello font",
      headers: { "content-type": "font/woff2" },
    });
    const res = await api(up.body.path, { token: null });
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toBe("font/woff2");
    expect(res.headers.get("cache-control")).toContain("immutable");
    expect(new TextDecoder().decode(await res.arrayBuffer())).toBe("hello font");
    expect((await api(`/assets/${up.body.hash}`, { token: null })).status).toBe(200);
    const cached = await api(up.body.path, {
      token: null,
      headers: { "if-none-match": `"${up.body.hash}"` },
    });
    expect(cached.status).toBe(304);
    expect((await api(`/assets/${"0".repeat(64)}.png`, { token: null })).status).toBe(404);
    // A cached copy of an asset that is gone is not confirmed.
    const gone = "1".repeat(64);
    const stale = await api(`/assets/${gone}`, {
      token: null,
      headers: { "if-none-match": `"${gone}"` },
    });
    expect(stale.status).toBe(404);
  });

  it("needs a session, a content type and a body to upload", async () => {
    expect(
      (
        await api("/assets", {
          method: "POST",
          body: "x",
          token: null,
          headers: { "content-type": "text/plain" },
        })
      ).status,
    ).toBe(401);
    const noType = await api("/assets", { method: "POST", body: new Uint8Array([1, 2, 3]) });
    expect(noType.status).toBe(400);
    const empty = await api("/assets", {
      method: "POST",
      body: "",
      headers: { "content-type": "image/png" },
    });
    expect(empty.status).toBe(400);
  });
});
