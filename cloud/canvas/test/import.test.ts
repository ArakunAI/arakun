// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import {
  bundleFromDoop,
  chunkFrames,
  type DoopExport,
  instancesFor,
  rewriteAssets,
} from "../src/doop";
import { api, apiJson, frame } from "./helpers";

const files = import.meta.glob("./fixtures/doop-small/**/*.{json,html,svg}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;
const read = (p: string) => files[`./fixtures/doop-small/${p}`] as string;
const doc = JSON.parse(read("canvas.json")) as DoopExport;

async function upload(name: string, body: string, type: string) {
  const r = await apiJson(`/assets?name=${name}`, {
    method: "POST",
    body,
    headers: { "content-type": type },
  });
  return r.body.path as string;
}

async function bundle() {
  const assets = new Map([
    [
      "0a1b2c3d4e5f6071.svg",
      await upload("0a1b2c3d4e5f6071.svg", read("assets/0a1b2c3d4e5f6071.svg"), "image/svg+xml"),
    ],
    ["9f8e7d6c5b4a3921.png", await upload("9f8e7d6c5b4a3921.png", "not really a png", "image/png")],
  ]);
  return { ...bundleFromDoop(doc, read, assets), assets };
}

describe("rewriteAssets", () => {
  it("leaves a period after the file name alone", () => {
    const stats = { rewritten: 0, missing: [] as string[] };
    const paths = new Map([["0a1b2c3d4e5f6071.svg", "/assets/abc.svg"]]);
    expect(rewriteAssets("See ../assets/0a1b2c3d4e5f6071.svg.", paths, stats)).toBe(
      "See /assets/abc.svg.",
    );
    expect(stats).toEqual({ rewritten: 1, missing: [] });
  });
});

describe("import", () => {
  it("loads a Doop export: pages, frames, components, tokens, guidelines, assets", async () => {
    const { bundle: b, stats, assets } = await bundle();
    expect(stats).toEqual({ rewritten: 5, missing: ["deadbeefdeadbeef.png"], orphanInstances: 1 });
    expect(b.instances).toEqual([
      {
        id: "frameAAAA1.ab12cd",
        component: "cmpBadge01",
        frame: "frameAAAA1",
        props: { label: "New", icon: assets.get("0a1b2c3d4e5f6071.svg") },
      },
      {
        id: "frameBBBB2.ab12cd",
        component: "cmpBadge01",
        frame: "frameBBBB2",
        props: { label: "Off", tone: "bad" },
      },
    ]);
    const r = await apiJson("/import", { method: "POST", body: JSON.stringify({ bundle: b }) });
    expect(r.status).toBe(201);
    expect(r.body).toMatchObject({
      canvas: "fixSmall01",
      pages: 2,
      frames: 3,
      components: 2,
      tokens: 3,
      themes: 2,
      guidelines: 1,
      decisions: 0,
      instances: 2,
    });

    const state = (await apiJson("/canvases/fixSmall01")).body;
    expect(state.name).toBe("Small fixture");
    expect(state.webFonts).toEqual(["Geist"]);
    expect(state.pages.map((p: { name: string }) => p.name)).toEqual(["Page 1", "Components"]);
    expect(state.frames.find((f: { id: string }) => f.id === "frameBBBB2")).toMatchObject({
      page: "fixSmall01:page1",
      x: 1540,
      w: 1440,
      h: 900,
      z: 1,
      updatedAt: Date.parse("2026-11-19T10:00:00.000Z"),
    });
    expect(state.components.find((c: { name: string }) => c.name === "Badge")).toMatchObject({
      id: "cmpBadge01",
      instances: 3,
      frame: "frameCCCC3",
    });
    // The main frame get_component names wins over the frame found by its markup.
    expect(state.components.find((c: { name: string }) => c.name === "Card")).toMatchObject({
      frame: "frameBBBB2",
    });
    expect(state.tokens[0]).toEqual({
      name: "--color-ground",
      type: "color",
      value: "#0b0b0b",
      themes: { light: "#f7f7f7", night: "#10121c" },
      description: "The window.",
    });
    expect(state.themes).toEqual(["light", "night"]);
    expect(state.guidelines).toEqual([
      { name: "spacing", title: "Spacing", summary: "8 px grid", bytes: expect.any(Number) },
    ]);

    const home = await frame("frameAAAA1", "fixSmall01");
    expect(home.source).not.toContain("../assets/");
    expect(home.source).toContain(`url(${assets.get("0a1b2c3d4e5f6071.svg")})`);
    expect(home.source).toContain(`src="${assets.get("9f8e7d6c5b4a3921.png")}"`);
    // The rewritten path serves the uploaded file.
    const svg = await api(assets.get("0a1b2c3d4e5f6071.svg") as string, { token: null });
    expect(await svg.text()).toBe(read("assets/0a1b2c3d4e5f6071.svg"));

    // The D1 index was written before the import answered.
    const idx = await env.DB.prepare(
      "SELECT frame_count, page_count, source FROM canvases WHERE id = 'fixSmall01'",
    ).first();
    expect(idx).toEqual({
      frame_count: 3,
      page_count: 2,
      source: "https://doop.example/c/fixSmall01",
    });
    const comps = await env.DB.prepare(
      "SELECT name, instances, code FROM components WHERE canvas_id = 'fixSmall01' ORDER BY name",
    ).all();
    expect(comps.results[0]).toMatchObject({ name: "Badge", instances: 3 });
    expect(JSON.parse(comps.results[0]?.code as string)).toMatchObject({ path: "src/ui.rs" });
    expect(JSON.parse(comps.results[1]?.code as string)).toEqual({
      doop: { props: [], slots: [{ name: "body" }], rev: 2 },
    });
    const inst = await env.DB.prepare(
      "SELECT id, component_id, frame_id, props FROM component_instances WHERE canvas_id = 'fixSmall01' ORDER BY id",
    ).all();
    expect(inst.results.map((r) => r.id)).toEqual(["frameAAAA1.ab12cd", "frameBBBB2.ab12cd"]);
    expect(JSON.parse(inst.results[1]?.props as string)).toEqual({ label: "Off", tone: "bad" });
  });

  it("refuses to overwrite without replace, and replaces in parts", async () => {
    const { bundle: b } = await bundle();
    const body = { ...b, id: "fixParts01" };
    expect(
      (await api("/import", { method: "POST", body: JSON.stringify({ bundle: body }) })).status,
    ).toBe(201);
    expect(
      (await api("/import", { method: "POST", body: JSON.stringify({ bundle: body }) })).status,
    ).toBe(409);

    // Connected clients are told to refetch.
    const res = await api("/canvases/fixParts01/ws", { headers: { Upgrade: "websocket" } });
    const ws = res.webSocket as WebSocket;
    const reset = new Promise<{ seq: number }>((resolve) =>
      ws.addEventListener("message", (e) => {
        const m = JSON.parse(e.data as string);
        if (m.t === "reset") resolve(m);
      }),
    );
    ws.accept();

    const [first, ...rest] = chunkFrames(body.frames, 1);
    expect(rest).toHaveLength(2);
    const r1 = await apiJson("/import", {
      method: "POST",
      body: JSON.stringify({
        bundle: { ...body, frames: first, instances: instancesFor(body.instances, first ?? []) },
        replace: true,
      }),
    });
    expect(r1.status).toBe(200);
    expect(r1.body.frames).toBe(1);
    expect((await reset).seq).toBeGreaterThan(0);
    let last = r1.body;
    for (const part of rest)
      last = (
        await apiJson("/import", {
          method: "POST",
          body: JSON.stringify({
            append: "fixParts01",
            bundle: { frames: part, instances: instancesFor(body.instances, part) },
          }),
        })
      ).body;
    expect(last).toMatchObject({ frames: 3, pages: 2, components: 2, instances: 2 });

    // An instance whose frame is not loaded yet is refused, with nothing applied.
    const early = await apiJson("/import", {
      method: "POST",
      body: JSON.stringify({ bundle: { ...body, frames: first }, replace: true }),
    });
    expect(early.status).toBe(422);
    expect(early.body.error.message).toContain("frame frameBBBB2 not found");

    const bad = await apiJson("/import", {
      method: "POST",
      body: JSON.stringify({
        append: "fixParts01",
        bundle: { frames: [{ ...first?.[0], id: "x", page: "nope" }] },
      }),
    });
    expect(bad.status).toBe(422);
    ws.close();
  });

  it("only lets the owner replace, and others cannot append", async () => {
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    const { bundle: b } = await bundle();
    const body = { ...b, id: "fixOwner01" };
    await api("/import", { method: "POST", body: JSON.stringify({ bundle: body }) });
    const replace = await api("/import", {
      method: "POST",
      token: "viewer-token",
      body: JSON.stringify({ bundle: body, replace: true }),
    });
    expect(replace.status).toBe(403);
    const append = await api("/import", {
      method: "POST",
      token: "viewer-token",
      body: JSON.stringify({ append: "fixOwner01", bundle: { frames: [] } }),
    });
    expect(append.status).toBe(404);
  });
});
