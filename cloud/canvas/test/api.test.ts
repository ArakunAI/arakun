// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { runDurableObjectAlarm } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { api, apiJson, frame, newCanvas, ops } from "./helpers";

describe("auth and permissions", () => {
  it("needs a valid session from an allowlisted account", async () => {
    expect((await api("/canvases", { token: null })).status).toBe(401);
    expect((await api("/canvases", { token: "made-up" })).status).toBe(401);
    expect((await api("/canvases", { token: "stranger-token" })).status).toBe(403);
    expect((await api("/canvases")).status).toBe(200);
  });

  it("lets in an account with the canvas flag, without an allowlist row", async () => {
    expect((await api("/canvases", { token: "flagged-token" })).status).toBe(200);
    const c = await newCanvas("Flagged", "flagged-token");
    expect((await api(`/canvases/${c.id}`, { token: "flagged-token" })).status).toBe(200);
    expect((await api(`/canvases/${c.id}`, { token: "stranger-token" })).status).toBe(403);
  });

  it("hides canvases from allowlisted accounts without a role, and keeps viewers read-only", async () => {
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    const c = await newCanvas("Private");
    // On the allowlist but no permission on this canvas: it does not exist for them.
    expect((await api(`/canvases/${c.id}`, { token: "viewer-token" })).status).toBe(404);
    const list = await apiJson("/canvases", { token: "viewer-token" });
    expect(list.body.canvases.some((x: { id: string }) => x.id === c.id)).toBe(false);

    await env.DB.prepare(
      "INSERT INTO permissions (canvas_id, account_id, role, created_at) VALUES (?, '777', 'viewer', 0)",
    )
      .bind(c.id)
      .run();
    expect((await api(`/canvases/${c.id}`, { token: "viewer-token" })).status).toBe(200);
    const write = await ops(c.id, [{ op: "create_page", name: "x" }], {}, "viewer-token");
    expect(write.status).toBe(403);
  });

  it("gives a role it does not know no access at all", async () => {
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    const c = await newCanvas("Typo");
    await env.DB.prepare(
      "INSERT INTO permissions (canvas_id, account_id, role, created_at) VALUES (?, '777', 'editr', 0)",
    )
      .bind(c.id)
      .run();
    expect((await api(`/canvases/${c.id}`, { token: "viewer-token" })).status).toBe(404);
    const write = await ops(c.id, [{ op: "create_page", name: "x" }], {}, "viewer-token");
    expect(write.status).toBe(404);
  });

  it("answers unknown routes and bad bodies with compact JSON errors", async () => {
    const r = await api("/nope");
    expect(r.status).toBe(404);
    expect(await r.text()).toBe('{"error":{"code":"not_found","message":"no such route"}}');
    const bad = await api("/canvases", { method: "POST", body: "{" });
    expect(bad.status).toBe(400);
  });
});

describe("canvases and ops", () => {
  it("creates a canvas with one page and lists it", async () => {
    const c = await newCanvas("Mine");
    expect(c.pages).toHaveLength(1);
    expect(c.seq).toBe(0);
    const list = await apiJson("/canvases");
    expect(list.body.canvases.find((x: { id: string }) => x.id === c.id)).toMatchObject({
      name: "Mine",
      pages: 1,
      frames: 0,
      role: "owner",
    });
    // Compact JSON, no pretty-printing.
    expect(await (await api(`/canvases/${c.id}`)).text()).not.toMatch(/\n/);
  });

  it("numbers ops in order across requests and serves them again with since", async () => {
    const c = await newCanvas();
    const a = await ops(c.id, [
      { op: "create_frame", id: "fa", name: "A", w: 100, h: 100, html: "<p>1</p>" },
      { op: "move", frame: "fa", x: 10, y: 20 },
    ]);
    expect(a.status).toBe(200);
    expect(a.body).toEqual({
      seq: 2,
      results: [
        { seq: 1, id: "fa" },
        { seq: 2, id: "fa" },
      ],
    });
    const b = await ops(c.id, [{ op: "set_html", frame: "fa", html: "<p>2</p>" }]);
    expect(b.body.seq).toBe(3);

    const since = await apiJson(`/canvases/${c.id}/ops?since=1`);
    expect(since.body.reset).toBe(false);
    expect(
      since.body.ops.map((o: { seq: number; op: { op: string } }) => [o.seq, o.op.op]),
    ).toEqual([
      [2, "move"],
      [3, "set_html"],
    ]);

    const f = await frame("fa", c.id);
    expect(f).toMatchObject({ source: "<p>2</p>", x: 10, y: 20, rev: 3, canvas: c.id });
    const raw = await api(`/frames/fa?canvas=${c.id}&raw=1`);
    expect(raw.headers.get("content-type")).toContain("text/html");
    expect(await raw.text()).toBe("<p>2</p>");
  });

  it("applies a batch atomically: one bad op and nothing changes", async () => {
    const c = await newCanvas();
    await ops(c.id, [{ op: "create_frame", id: "f1", name: "F", w: 10, h: 10, html: "<b>x</b>" }]);
    const r = await ops(c.id, [
      { op: "move", frame: "f1", x: 99, y: 99 },
      { op: "create_frame", id: "f2", name: "G", w: 10, h: 10 },
      {
        op: "patch_html",
        frame: "f1",
        edits: [
          { find: "x", replace: "y" },
          { find: "missing", replace: "z" },
        ],
      },
    ]);
    expect(r.status).toBe(422);
    expect(r.body.error).toMatchObject({ code: "no_match", index: 2, edit: 1 });
    const state = await apiJson(`/canvases/${c.id}`);
    expect(state.body.seq).toBe(1);
    expect(state.body.frames.map((f: { id: string }) => f.id)).toEqual(["f1"]);
    expect(await frame("f1", c.id)).toMatchObject({ x: 0, y: 0, source: "<b>x</b>" });
    // An invalid op anywhere in the batch is caught before anything runs.
    const v = await ops(c.id, [
      { op: "move", frame: "f1", x: 1, y: 1 },
      { op: "move", frame: "f1" },
    ]);
    expect(v.status).toBe(422);
    expect(v.body.error).toMatchObject({ code: "invalid", index: 1 });
  });

  it("rejects a stale patch_html with the current HTML, and the retry lands", async () => {
    const c = await newCanvas();
    await ops(
      c.id,
      [{ op: "create_frame", id: "f", name: "F", w: 10, h: 10, html: "<h1>Title</h1><p>Body</p>" }],
      {
        client: "app",
      },
    );
    // The CLI rewrites the frame (seq 2).
    await ops(
      c.id,
      [{ op: "patch_html", frame: "f", edits: [{ find: "Body", replace: "Text" }] }],
      { client: "cli", base: 1 },
    );
    // The app still had seq 1.
    const stale = await ops(
      c.id,
      [{ op: "patch_html", frame: "f", edits: [{ find: "Title", replace: "Heading" }] }],
      {
        client: "app",
        base: 1,
      },
    );
    expect(stale.status).toBe(409);
    expect(stale.body.error).toMatchObject({
      code: "conflict",
      frame: "f",
      rev: 2,
      html: "<h1>Title</h1><p>Text</p>",
    });
    const retry = await ops(
      c.id,
      [{ op: "patch_html", frame: "f", edits: [{ find: "Title", replace: "Heading" }] }],
      {
        client: "app",
        base: stale.body.error.rev,
      },
    );
    expect(retry.status).toBe(200);
    expect((await frame("f", c.id)).source).toBe("<h1>Heading</h1><p>Text</p>");
  });

  it("writes the index back to D1 after the alarm", async () => {
    const c = await newCanvas("Indexed");
    await ops(c.id, [
      { op: "create_page", id: "pg2", name: "Second" },
      {
        op: "create_frame",
        id: "ix1",
        page: "pg2",
        name: "One",
        x: 1,
        y: 2,
        w: 300,
        h: 200,
        html: "<p>12345</p>",
      },
      { op: "upsert_component", id: "cmp", name: "Card", source: "<div></div>" },
      {
        op: "set_tokens",
        tokens: [{ name: "--x", type: "color", value: "#fff", themes: { dark: "#000" } }],
        themes: ["dark"],
      },
      { op: "set_guideline", name: "g", title: "G", body: "rules" },
      { op: "save_decision", id: "d1", title: "T", body: "B", frame: "ix1" },
    ]);
    const stub = env.CANVAS.getByName(c.id);
    expect(await runDurableObjectAlarm(stub)).toBe(true);

    const row = await env.DB.prepare("SELECT * FROM frames WHERE canvas_id = ? AND id = 'ix1'")
      .bind(c.id)
      .first();
    expect(row).toMatchObject({
      page_id: "pg2",
      name: "One",
      kind: "html",
      x: 1,
      y: 2,
      w: 300,
      h: 200,
      bytes: 12,
    });
    const canvas = await env.DB.prepare("SELECT * FROM canvases WHERE id = ?").bind(c.id).first();
    expect(canvas).toMatchObject({ seq: 6, page_count: 2, frame_count: 1, bytes: 12 });
    const count = async (t: string) =>
      (
        await env.DB.prepare(`SELECT COUNT(*) AS n FROM ${t} WHERE canvas_id = ?`)
          .bind(c.id)
          .first<{ n: number }>()
      )?.n;
    expect(await count("components")).toBe(1);
    expect(await count("tokens")).toBe(1);
    expect(await count("token_themes")).toBe(1);
    expect(await count("guidelines")).toBe(1);
    expect(await count("decisions")).toBe(1);

    // Found through the index without ?canvas=.
    expect((await frame("ix1")).canvas).toBe(c.id);

    await ops(c.id, [{ op: "delete", frame: "ix1" }]);
    await runDurableObjectAlarm(stub);
    expect(await count("frames")).toBe(0);
    expect((await api("/frames/ix1")).status).toBe(404);
  });

  it("snapshots a canvas to R2 and records the version", async () => {
    const c = await newCanvas();
    await ops(c.id, [{ op: "create_frame", id: "vf", name: "F", w: 1, h: 1, html: "<p>v</p>" }]);
    const v = await apiJson(`/canvases/${c.id}/versions`, {
      method: "POST",
      body: JSON.stringify({ label: "before" }),
    });
    expect(v.status).toBe(201);
    expect(v.body.seq).toBe(1);
    const row = await env.DB.prepare("SELECT * FROM versions WHERE id = ?")
      .bind(v.body.id)
      .first<{ r2_key: string; label: string }>();
    expect(row?.label).toBe("before");
    const obj = await env.ASSETS.get(row?.r2_key as string);
    const text = await new Response(obj?.body?.pipeThrough(new DecompressionStream("gzip"))).text();
    expect(JSON.parse(text)).toMatchObject({ format: "lienzo-canvas/1", id: c.id, seq: 1 });

    // No body is an unlabelled snapshot; a body that is not one is refused.
    const bare = await apiJson(`/canvases/${c.id}/versions`, { method: "POST" });
    expect(bare.status).toBe(201);
    for (const body of ["{", '{"label": 7}', '"x"', "null"])
      expect((await api(`/canvases/${c.id}/versions`, { method: "POST", body })).status).toBe(400);
  });
});

describe("reads for clients and deletes", () => {
  it("reads several frames' sources at once and skips unknown ids", async () => {
    const c = await newCanvas("Batch");
    await ops(c.id, [
      { op: "create_frame", id: "fa", name: "A", w: 10, h: 10, html: "<p>a</p>" },
      { op: "create_frame", id: "fb", name: "B", w: 10, h: 10, html: "<p>b</p>" },
    ]);
    const r = await apiJson(`/canvases/${c.id}/frames?ids=fb,nope,fa`);
    expect(r.status).toBe(200);
    expect(r.body.frames.map((f: { id: string }) => f.id)).toEqual(["fb", "fa"]);
    expect(r.body.frames[0]).toMatchObject({ kind: "html", source: "<p>b</p>" });
    expect((await api(`/canvases/${c.id}/frames`)).status).toBe(400);
    const many = Array.from({ length: 101 }, (_, i) => `f${i}`).join(",");
    expect((await api(`/canvases/${c.id}/frames?ids=${many}`)).status).toBe(400);
  });

  it("answers a component by id or name with its source, description and usage", async () => {
    const c = await newCanvas("Comps");
    const r = await ops(c.id, [
      {
        op: "upsert_component",
        name: "Big Card",
        source: "<div>{{title}}</div>",
        description: "A card",
        usage: "Big Card(title)",
      },
    ]);
    const id = r.body.results[0].id;
    const byName = await apiJson(`/canvases/${c.id}/components/${encodeURIComponent("Big Card")}`);
    expect(byName.status).toBe(200);
    expect(byName.body).toMatchObject({
      id,
      name: "Big Card",
      source: "<div>{{title}}</div>",
      description: "A card",
      usage: "Big Card(title)",
    });
    expect((await apiJson(`/canvases/${c.id}/components/${id}`)).body.name).toBe("Big Card");
    expect((await api(`/canvases/${c.id}/components/nope`)).status).toBe(404);
  });

  it("answers the guidelines and decisions with their text", async () => {
    const c = await newCanvas("Brief");
    await ops(c.id, [
      { op: "create_frame", id: "fb", name: "Hero", w: 10, h: 10, html: "<p>" },
      {
        op: "set_guideline",
        name: "brand",
        title: "Brand",
        summary: "Amber",
        body: "Amber marks actions.",
      },
      { op: "set_guideline", name: "voice", body: "Plain." },
      { op: "save_decision", id: "d1", title: "One CTA", body: "Two competed.", frame: "fb" },
    ]);
    const r = await apiJson(`/canvases/${c.id}/brief`);
    expect(r.status).toBe(200);
    expect(r.body.guidelines).toMatchObject([
      { name: "brand", title: "Brand", summary: "Amber", body: "Amber marks actions." },
      { name: "voice", title: "voice", summary: null, body: "Plain." },
    ]);
    expect(r.body.decisions).toMatchObject([
      { id: "d1", title: "One CTA", body: "Two competed.", frame: "fb" },
    ]);
    expect(typeof r.body.decisions[0].createdAt).toBe("number");
    expect((await api(`/canvases/nope/brief`)).status).toBe(404);
    // Another allowlisted account without a role on it: as if it did not exist.
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    expect((await api(`/canvases/${c.id}/brief`, { token: "viewer-token" })).status).toBe(404);
  });

  it("deletes a canvas for its owner only, keeping a last snapshot", async () => {
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    const c = await newCanvas("Doomed");
    await ops(c.id, [{ op: "create_frame", id: "fx", name: "X", w: 10, h: 10, html: "<p>" }]);
    await env.DB.prepare(
      "INSERT INTO permissions (canvas_id, account_id, role, created_at) VALUES (?, '777', 'editor', 0)",
    )
      .bind(c.id)
      .run();
    expect(
      (await api(`/canvases/${c.id}`, { method: "DELETE", token: "viewer-token" })).status,
    ).toBe(403);
    const r = await apiJson(`/canvases/${c.id}`, { method: "DELETE" });
    expect(r.status).toBe(200);
    expect(r.body.deleted).toBe(c.id);
    expect((await env.ASSETS.head(r.body.snapshot.key)) !== null).toBe(true);
    expect((await api(`/canvases/${c.id}`)).status).toBe(404);
    expect((await api(`/frames/fx?canvas=${c.id}`)).status).toBe(404);
    const list = await apiJson("/canvases");
    expect(list.body.canvases.some((x: { id: string }) => x.id === c.id)).toBe(false);
    const left = await env.DB.prepare("SELECT COUNT(*) AS n FROM permissions WHERE canvas_id = ?")
      .bind(c.id)
      .first<{ n: number }>();
    expect(left?.n).toBe(0);
    // The id is free again and starts empty.
    const again = await apiJson("/canvases", {
      method: "POST",
      body: JSON.stringify({ name: "Again", id: c.id }),
    });
    expect(again.status).toBe(201);
    expect(again.body.frames).toEqual([]);
  });

  it("keeps every edit it accepts during a delete in the last snapshot", async () => {
    const c = await newCanvas("Racing");
    await ops(c.id, [{ op: "create_frame", id: "r0", name: "R", w: 1, h: 1 }]);
    const stub = env.CANVAS.getByName(c.id);
    const del = api(`/canvases/${c.id}`, { method: "DELETE" });
    const late = stub.submit({
      ops: [{ op: "create_frame", id: "r1", name: "Late", w: 1, h: 1 }],
      account: "1001",
    });
    const [res, sub] = await Promise.all([del, late]);
    const body = (await res.json()) as { snapshot: { seq: number } };
    expect(res.status).toBe(200);
    // Either the edit came before the snapshot and is in it, or it was refused.
    if (sub.ok) expect(sub.seq).toBeLessThanOrEqual(body.snapshot.seq);
    else expect(sub.error.code).toBe("gone");
    // Once deleted, the canvas takes no edits until it is made again.
    const after = await stub.submit({
      ops: [{ op: "create_page", name: "x" }],
      account: "1001",
    });
    expect(after).toMatchObject({ ok: false, error: { code: "gone" } });
  });

  it("asks which canvas when a frame id is in more than one", async () => {
    const a = await newCanvas("A");
    const b = await newCanvas("B");
    for (const c of [a, b])
      await ops(c.id, [{ op: "create_frame", id: "twin", name: "T", w: 1, h: 1, html: c.id }]);
    for (const c of [a, b]) await env.CANVAS.getByName(c.id).flush();
    const r = await apiJson("/frames/twin");
    expect(r.status).toBe(409);
    expect(r.body.error.code).toBe("ambiguous");
    expect([...r.body.error.canvases].sort()).toEqual([a.id, b.id].sort());
    expect((await frame("twin", b.id)).source).toBe(b.id);
  });

  it("deletes an asset only for its uploader and only when nothing uses it", async () => {
    const up = await apiJson("/assets?name=x.txt", {
      method: "POST",
      body: "an asset to delete",
      headers: { "content-type": "image/png" },
    });
    const hash = up.body.hash as string;
    const c = await newCanvas("Uses it");
    await ops(c.id, [
      {
        op: "create_frame",
        id: "fi",
        name: "I",
        w: 10,
        h: 10,
        html: `<img src="${up.body.path}">`,
      },
    ]);
    expect(
      (await api(`/assets/${hash}`, { method: "DELETE", token: "stranger-token" })).status,
    ).toBe(403);
    const used = await apiJson(`/assets/${hash}`, { method: "DELETE" });
    expect(used.status).toBe(409);
    expect(used.body.error.code).toBe("in_use");
    expect(used.body.error.canvases).toEqual([{ id: c.id, name: "Uses it", references: 1 }]);
    await ops(c.id, [{ op: "delete", frame: "fi" }]);
    const gone = await apiJson(`/assets/${hash}.png`, { method: "DELETE" });
    expect(gone.status).toBe(200);
    expect((await api(up.body.path, { token: null })).status).toBe(404);
    expect((await api(`/assets/${hash}`, { method: "DELETE" })).status).toBe(404);
  });
  it("names only the caller's canvases in the in_use answer and counts the rest", async () => {
    const up = await apiJson("/assets", {
      method: "POST",
      body: "an asset two canvases use",
      headers: { "content-type": "image/png" },
    });
    const html = `<img src="${up.body.path}">`;
    const mine = await newCanvas("Mine");
    const theirs = await newCanvas("Private to someone else", "flagged-token");
    const frameOp = [{ op: "create_frame", id: "fx", name: "X", w: 10, h: 10, html }];
    await ops(mine.id, frameOp);
    await ops(theirs.id, frameOp, {}, "flagged-token");
    const r = await apiJson(`/assets/${up.body.hash}`, { method: "DELETE" });
    expect(r.status).toBe(409);
    expect(r.body.error.canvases).toEqual([{ id: mine.id, name: "Mine", references: 1 }]);
    expect(r.body.error.others).toBe(1);
    expect(JSON.stringify(r.body)).not.toContain(theirs.id);
    expect(JSON.stringify(r.body)).not.toContain("Private to someone else");
  });
});

describe("sharing a canvas", () => {
  const allow = (id: string) =>
    env.DB.prepare("INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES (?, 0)")
      .bind(id)
      .run();
  const put = (id: string, body: unknown, token = "owner-token") =>
    apiJson(`/canvases/${id}/access`, { method: "PUT", body: JSON.stringify(body), token });
  const page = (id: string) => ops(id, [{ op: "create_page", name: "x" }], {}, "viewer-token");

  it("gives a viewer and an editor their roles, lists them and takes them away", async () => {
    await allow("777");
    const c = await newCanvas("Shared");
    expect((await api(`/canvases/${c.id}`, { token: "viewer-token" })).status).toBe(404);

    const given = await put(c.id, { account: 777, role: "viewer" });
    expect(given.status).toBe(201);
    expect(given.body).toEqual({ account: "777", role: "viewer", previous: null });
    expect((await api(`/canvases/${c.id}`, { token: "viewer-token" })).status).toBe(200);
    expect((await page(c.id)).status).toBe(403);

    // A string id works too, and a second PUT changes the role.
    const up = await put(c.id, { account: "777", role: "editor" });
    expect(up.status).toBe(200);
    expect(up.body.previous).toBe("viewer");
    expect((await page(c.id)).status).toBe(200);

    const list = await apiJson(`/canvases/${c.id}/access`);
    expect(list.status).toBe(200);
    expect(
      list.body.access.map((a: { account: string; role: string }) => [a.account, a.role]).sort(),
    ).toEqual([
      ["1001", "owner"],
      ["777", "editor"],
    ]);
    const mine = await apiJson("/canvases", { token: "viewer-token" });
    expect(mine.body.canvases.find((x: { id: string }) => x.id === c.id).role).toBe("editor");

    const gone = await apiJson(`/canvases/${c.id}/access/777`, { method: "DELETE" });
    expect(gone.status).toBe(200);
    expect(gone.body).toEqual({ removed: "777", role: "editor" });
    expect((await api(`/canvases/${c.id}`, { token: "viewer-token" })).status).toBe(404);
    expect((await api(`/canvases/${c.id}/access/777`, { method: "DELETE" })).status).toBe(404);
  });

  it("is for the owner alone", async () => {
    await allow("777");
    const c = await newCanvas("Owner only");
    await put(c.id, { account: 777, role: "editor" });
    const asEditor = (method: string, path = "") =>
      api(`/canvases/${c.id}/access${path}`, {
        method,
        token: "viewer-token",
        ...(method === "PUT" ? { body: JSON.stringify({ account: 4242, role: "viewer" }) } : {}),
      });
    expect((await asEditor("GET")).status).toBe(403);
    expect((await asEditor("PUT")).status).toBe(403);
    expect((await asEditor("DELETE", "/1001")).status).toBe(403);
    // Without a role the canvas does not exist for the caller.
    expect((await api(`/canvases/${c.id}/access`, { token: "flagged-token" })).status).toBe(404);
  });

  it("says when the account is not let in, and accepts it once it is", async () => {
    const c = await newCanvas("Not let in");
    const r = await put(c.id, { account: 55555, role: "viewer" });
    expect(r.status).toBe(409);
    expect(r.body.error.code).toBe("not_allowed");
    await allow("55555");
    expect((await put(c.id, { account: 55555, role: "viewer" })).status).toBe(201);
  });

  it("refuses bad bodies, owner roles and removing the last owner", async () => {
    await allow("777");
    const c = await newCanvas("Owners");
    expect((await put(c.id, { account: 777, role: "owner" })).status).toBe(400);
    expect((await put(c.id, { account: "dani", role: "viewer" })).status).toBe(400);
    expect((await put(c.id, { account: 1001, role: "viewer" })).status).toBe(409);
    const last = await apiJson(`/canvases/${c.id}/access/1001`, { method: "DELETE" });
    expect(last.status).toBe(409);
    expect(last.body.error.code).toBe("last_owner");
    // With a second owner (set by hand: owners are not made through the API) one may go.
    await env.DB.prepare(
      "INSERT INTO permissions (canvas_id, account_id, role, created_at) VALUES (?, '777', 'owner', 0)",
    )
      .bind(c.id)
      .run();
    expect((await apiJson(`/canvases/${c.id}/access/1001`, { method: "DELETE" })).status).toBe(200);
    expect((await api(`/canvases/${c.id}`)).status).toBe(404);
  });
});
