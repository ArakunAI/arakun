// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { exports } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { newCanvas } from "./helpers";

function onOldHost(path: string, init: RequestInit = {}) {
  const headers = new Headers(init.headers);
  headers.set("authorization", "Bearer owner-token");
  return exports.default.fetch(
    new Request(`https://canvas.arakun.dev${path}`, { redirect: "manual", ...init, headers }),
  );
}

describe("canvas.arakun.dev", () => {
  it("sends a page or a link to the same path and query on canvas.arakun.ai", async () => {
    for (const path of ["/", "/c1x9", "/c1x9?page=2"]) {
      for (const method of ["GET", "HEAD"]) {
        const res = await onOldHost(path, { method });
        expect(res.status, `${method} ${path}`).toBe(301);
        expect(res.headers.get("location"), path).toBe(`https://canvas.arakun.ai${path}`);
      }
    }
  });

  it("keeps answering the API and the assets", async () => {
    const c = await newCanvas("Old host");
    expect((await onOldHost("/canvases")).status).toBe(200);
    expect((await onOldHost(`/canvases/${c.id}`)).status).toBe(200);
    const post = await onOldHost("/canvases", {
      method: "POST",
      body: JSON.stringify({ name: "Posted" }),
      headers: { "content-type": "application/json" },
    });
    expect(post.status).toBe(201);
    // A missing asset is a 404 from the asset route, not a redirect.
    expect((await onOldHost(`/assets/${"0".repeat(64)}.png`)).status).toBe(404);
    // The socket route answers too (426 without the upgrade header).
    expect((await onOldHost(`/canvases/${c.id}/ws`)).status).not.toBe(301);
  });

  it("is the only host that redirects", async () => {
    const res = await exports.default.fetch(
      new Request("https://canvas.arakun.ai/c1x9", { redirect: "manual" }),
    );
    expect(res.status).toBe(404);
  });
});
