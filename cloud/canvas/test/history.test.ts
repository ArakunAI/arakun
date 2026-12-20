// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { env } from "cloudflare:workers";
import { describe, expect, it } from "vitest";
import { api, apiJson, newCanvas, ops } from "./helpers";

async function shareWithViewer(canvas: string) {
  await env.DB.prepare(
    "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
  ).run();
  const r = await api(`/canvases/${canvas}/access`, {
    method: "PUT",
    body: JSON.stringify({ account: 777, role: "viewer" }),
  });
  expect(r.status).toBe(201);
}

const snapshot = (canvas: string, label?: string) =>
  apiJson(`/canvases/${canvas}/versions`, {
    method: "POST",
    ...(label ? { body: JSON.stringify({ label }) } : {}),
  });

describe("GET /canvases/:id/versions", () => {
  it("lists the canvas's versions newest first, for anyone with a role on it", async () => {
    const c = await newCanvas("Versions");
    await ops(c.id, [{ op: "create_frame", id: "v1", name: "F", w: 1, h: 1, html: "<p>1</p>" }]);
    const first = await snapshot(c.id, "before the agent");
    await ops(c.id, [{ op: "set_html", frame: "v1", html: "<p>2</p>" }]);
    const second = await snapshot(c.id);

    const r = await apiJson(`/canvases/${c.id}/versions`);
    expect(r.status).toBe(200);
    expect(r.body.versions).toEqual([
      {
        id: second.body.id,
        seq: 2,
        label: null,
        bytes: second.body.bytes,
        createdAt: expect.any(Number),
        createdBy: "1001",
      },
      {
        id: first.body.id,
        seq: 1,
        label: "before the agent",
        bytes: first.body.bytes,
        createdAt: expect.any(Number),
        createdBy: "1001",
      },
    ]);

    // No role on the canvas: it does not exist for them. A viewer reads the list.
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    expect((await api(`/canvases/${c.id}/versions`, { token: "viewer-token" })).status).toBe(404);
    expect((await api(`/canvases/${c.id}/versions`, { token: null })).status).toBe(401);
    await shareWithViewer(c.id);
    const seen = await apiJson(`/canvases/${c.id}/versions`, { token: "viewer-token" });
    expect(seen.status).toBe(200);
    expect(seen.body.versions).toHaveLength(2);
  });

  it("leaves out the versions of a deleted canvas whose id was taken again", async () => {
    const c = await newCanvas("Reused");
    await env.DB.prepare(
      "INSERT INTO versions (id, canvas_id, seq, label, r2_key, bytes, created_at, created_by) VALUES ('oldver', ?, 0, 'deleted', 'versions/x', 1, 0, '4242')",
    )
      .bind(c.id)
      .run();
    const r = await apiJson(`/canvases/${c.id}/versions`);
    expect(r.body.versions).toEqual([]);
    await ops(c.id, [{ op: "create_frame", id: "rf", name: "F", w: 1, h: 1, html: "<p>new</p>" }]);
    // The old snapshot is not a starting point either.
    expect((await apiJson(`/frames/rf?canvas=${c.id}&at=1`)).body.source).toBe("<p>new</p>");
  });
});

describe("GET /frames/:id?at=SEQ", () => {
  it("rebuilds a frame from the op log when there is no version", async () => {
    const c = await newCanvas("No versions");
    await ops(c.id, [{ op: "create_frame", id: "h1", name: "F", w: 10, h: 10, html: "<p>a</p>" }]);
    await ops(c.id, [{ op: "set_html", frame: "h1", html: "<p>b</p>" }]);
    await ops(c.id, [{ op: "patch_html", frame: "h1", edits: [{ find: "b", replace: "c" }] }]);

    for (const [at, html] of [
      [1, "<p>a</p>"],
      [2, "<p>b</p>"],
      [3, "<p>c</p>"],
    ] as const) {
      const r = await apiJson(`/frames/h1?canvas=${c.id}&at=${at}`);
      expect(r.status).toBe(200);
      expect(r.body).toMatchObject({ canvas: c.id, id: "h1", source: html, rev: at, at });
      expect(r.body.version).toBeNull();
    }
    const raw = await api(`/frames/h1?canvas=${c.id}&at=1&raw=1`);
    expect(raw.headers.get("x-canvas-rev")).toBe("1");
    expect(await raw.text()).toBe("<p>a</p>");

    // Before it was made, after the canvas's seq, and not a seq.
    const before = await apiJson(`/frames/h1?canvas=${c.id}&at=0`);
    expect(before.status).toBe(404);
    expect(before.body.error.code).toBe("not_found");
    const future = await apiJson(`/frames/h1?canvas=${c.id}&at=4`);
    expect(future.status).toBe(400);
    expect(future.body.error.code).toBe("future");
    for (const bad of ["-1", "x", "1.5", ""])
      expect((await api(`/frames/h1?canvas=${c.id}&at=${bad}`)).status).toBe(400);
  });

  it("replays page changes from the canvas's first page, and finds deleted frames with ?canvas=", async () => {
    const c = await newCanvas("Pages");
    const first = c.pages[0]?.id as string;
    await ops(c.id, [
      { op: "create_frame", id: "pg", name: "F", x: 5, y: 6, w: 10, h: 10, html: "<p>p</p>" },
      { op: "create_page", id: "second", name: "Two" },
      { op: "set_page", frame: "pg", page: "second" },
      { op: "delete_page", page: first },
      { op: "move", frame: "pg", x: 50, y: 60 },
    ]);
    expect((await apiJson(`/frames/pg?canvas=${c.id}&at=1`)).body).toMatchObject({
      page: first,
      x: 5,
      y: 6,
    });
    expect((await apiJson(`/frames/pg?canvas=${c.id}&at=4`)).body).toMatchObject({
      page: "second",
      x: 5,
    });

    await ops(c.id, [{ op: "delete", frame: "pg" }]);
    // Gone from the index, so the lookup needs the canvas.
    const lost = await apiJson(`/frames/pg?at=5`);
    expect(lost.status).toBe(404);
    expect(lost.body.error.message).toContain("?canvas=");
    const found = await apiJson(`/frames/pg?canvas=${c.id}&at=5`);
    expect(found.body).toMatchObject({ source: "<p>p</p>", x: 50, y: 60 });
    expect((await api(`/frames/pg?canvas=${c.id}&at=6`)).status).toBe(404);
  });

  it("starts from the latest version at or before the seq once the log has been trimmed", async () => {
    const c = await newCanvas("Trimmed");
    await ops(c.id, [{ op: "create_frame", id: "t1", name: "F", w: 10, h: 10, html: "<p>v1</p>" }]);
    const v = await snapshot(c.id, "kept");
    expect(v.body.seq).toBe(1);
    await ops(c.id, [{ op: "set_html", frame: "t1", html: "<p>v2</p>" }]);
    // 1200 more ops: the log keeps the last 1000, so seq 2 is gone from it.
    for (let i = 0; i < 2; i++)
      await ops(
        c.id,
        Array.from({ length: 600 }, (_, n) => ({ op: "move", frame: "t1", x: n, y: i })),
      );

    const atVersion = await apiJson(`/frames/t1?canvas=${c.id}&at=1`);
    expect(atVersion.body).toMatchObject({ source: "<p>v1</p>", version: v.body.id, at: 1 });
    // Seq 2 lies between the version and the first kept op.
    const gone = await apiJson(`/frames/t1?canvas=${c.id}&at=2`);
    expect(gone.status).toBe(410);
    expect(gone.body.error.code).toBe("history_gone");

    // A newer version makes the recent past readable again.
    const later = await snapshot(c.id);
    await ops(c.id, [{ op: "set_html", frame: "t1", html: "<p>v3</p>" }]);
    const r = await apiJson(`/frames/t1?canvas=${c.id}&at=${later.body.seq}`);
    expect(r.body).toMatchObject({ source: "<p>v2</p>", version: later.body.id, x: 599, y: 1 });
    expect((await apiJson(`/frames/t1?canvas=${c.id}&at=${later.body.seq + 1}`)).body.source).toBe(
      "<p>v3</p>",
    );
  });

  it("cannot rebuild across an import that replaced the canvas, until a version follows it", async () => {
    const id = "histImport1";
    const bundle = {
      id,
      name: "Imported",
      pages: [{ id: "ip", name: "P" }],
      frames: [{ id: "if", page: "ip", name: "F", x: 0, y: 0, w: 10, h: 10, source: "<p>i</p>" }],
    };
    expect(
      (await api("/import", { method: "POST", body: JSON.stringify({ bundle }) })).status,
    ).toBe(201);
    await ops(id, [{ op: "set_html", frame: "if", html: "<p>j</p>" }]);
    expect((await apiJson(`/frames/if?canvas=${id}&at=1`)).status).toBe(410);

    const v = await snapshot(id);
    await ops(id, [{ op: "set_html", frame: "if", html: "<p>k</p>" }]);
    expect((await apiJson(`/frames/if?canvas=${id}&at=${v.body.seq}`)).body.source).toBe(
      "<p>j</p>",
    );
  });

  it("answers only callers with a role on the canvas", async () => {
    const c = await newCanvas("Private history");
    await ops(c.id, [{ op: "create_frame", id: "ph", name: "F", w: 1, h: 1, html: "<p>x</p>" }]);
    await ops(c.id, [{ op: "set_html", frame: "ph", html: "<p>y</p>" }]);
    await env.DB.prepare(
      "INSERT OR IGNORE INTO allowlist (account_id, created_at) VALUES ('777', 0)",
    ).run();
    expect((await api(`/frames/ph?canvas=${c.id}&at=1`, { token: "viewer-token" })).status).toBe(
      404,
    );
    expect((await api(`/frames/ph?at=1`, { token: "viewer-token" })).status).toBe(404);
    expect((await api(`/frames/ph?canvas=${c.id}&at=1`, { token: null })).status).toBe(401);
    await shareWithViewer(c.id);
    const r = await apiJson(`/frames/ph?canvas=${c.id}&at=1`, { token: "viewer-token" });
    expect(r.status).toBe(200);
    expect(r.body.source).toBe("<p>x</p>");
  });

  it("matches the real frame after components are inserted and changed, from a version or none", async () => {
    const c = await newCanvas("Components history");
    await ops(c.id, [
      { op: "create_frame", id: "cf", name: "F", w: 10, h: 10, html: "<body><p>x</p></body>" },
      { op: "upsert_component", id: "cmp", name: "Card", source: "<b>{{title}}</b>" },
    ]);
    const v = await snapshot(c.id);
    const seen: { seq: number; body: Record<string, unknown> }[] = [];
    const record = async () => {
      const now = await apiJson(`/frames/cf?canvas=${c.id}`);
      const { body } = await apiJson(`/canvases/${c.id}`);
      seen.push({ seq: body.seq, body: now.body });
    };
    await ops(c.id, [
      { op: "insert_instance", component: "Card", frame: "cf", id: "i1", props: { title: "A" } },
    ]);
    await record();
    await ops(c.id, [{ op: "upsert_component", name: "Card", source: "<i>{{title}}</i>" }]);
    await ops(c.id, [
      {
        op: "insert_instance",
        component: "cmp",
        frame: "cf",
        before: "<p>",
        props: { title: "B" },
      },
    ]);
    await record();
    await ops(c.id, [{ op: "set_html", frame: "cf", html: "<p>later</p>" }]);

    for (const { seq, body } of seen) {
      const r = await apiJson(`/frames/cf?canvas=${c.id}&at=${seq}`);
      expect(r.body).toEqual({ ...body, at: seq, version: v.body.id });
    }
    // The same without the version: from the empty canvas.
    await env.DB.prepare("DELETE FROM versions WHERE id = ?").bind(v.body.id).run();
    for (const { seq, body } of seen) {
      const r = await apiJson(`/frames/cf?canvas=${c.id}&at=${seq}`);
      expect(r.body).toEqual({ ...body, at: seq, version: null });
    }
  });

  it("answers 410 when a version's snapshot is missing from R2", async () => {
    const c = await newCanvas("Missing snapshot");
    await ops(c.id, [{ op: "create_frame", id: "ms", name: "F", w: 1, h: 1, html: "<p>1</p>" }]);
    const v = await snapshot(c.id);
    await ops(c.id, [{ op: "set_html", frame: "ms", html: "<p>2</p>" }]);
    const row = await env.DB.prepare("SELECT r2_key FROM versions WHERE id = ?")
      .bind(v.body.id)
      .first<{ r2_key: string }>();
    await env.ASSETS.delete(row?.r2_key as string);
    const r = await apiJson(`/frames/ms?canvas=${c.id}&at=1`);
    expect(r.status).toBe(410);
    expect(r.body.error).toMatchObject({ code: "history_gone" });
    expect(r.body.error.message).toContain("missing its snapshot");
  });

  it("refuses a snapshot from another life of the canvas id, or from before generations", async () => {
    const c = await newCanvas("Generations");
    await ops(c.id, [{ op: "create_frame", id: "gn", name: "F", w: 1, h: 1, html: "<p>mine</p>" }]);
    await ops(c.id, [{ op: "set_html", frame: "gn", html: "<p>now</p>" }]);
    const plant = async (vid: string, generation?: string) => {
      const state = {
        format: "lienzo-canvas/1",
        id: c.id,
        seq: 1,
        ...(generation ? { generation } : {}),
        pages: c.pages.map((p, position) => ({ ...p, position })),
        frames: [
          {
            ...{ id: "gn", page: c.pages[0]?.id, name: "F", kind: "html", x: 0, y: 0, w: 1, h: 1 },
            ...{ z: 0, locked: false, source: "<p>someone else's</p>", rev: 1, revClient: null },
            ...{ updatedAt: 0, updatedBy: "4242" },
          },
        ],
        components: [],
        instances: [],
        tokens: [],
        themes: [],
        guidelines: [],
        decisions: [],
      };
      const gz = await new Response(
        new Blob([JSON.stringify(state)]).stream().pipeThrough(new CompressionStream("gzip")),
      ).arrayBuffer();
      const key = `versions/${c.id}/1-${vid}.json.gz`;
      await env.ASSETS.put(key, gz);
      // Recorded after the canvas was made, as a same-millisecond reuse would be.
      await env.DB.prepare(
        "INSERT INTO versions (id, canvas_id, seq, label, r2_key, bytes, created_at, created_by) VALUES (?, ?, 1, 'deleted', ?, ?, ?, '4242')",
      )
        .bind(vid, c.id, key, gz.byteLength, Date.now() + 1000)
        .run();
    };
    await plant("foreignGen", "not-this-one");
    const foreign = await apiJson(`/frames/gn?canvas=${c.id}&at=1`);
    expect(foreign.status).toBe(410);
    expect(foreign.body.error.message).toContain("current life");

    await env.DB.prepare("DELETE FROM versions WHERE id = 'foreignGen'").run();
    await plant("legacyGen");
    expect((await apiJson(`/frames/gn?canvas=${c.id}&at=1`)).status).toBe(410);

    // This canvas's own version is used.
    await env.DB.prepare("DELETE FROM versions WHERE id = 'legacyGen'").run();
    const own = await snapshot(c.id);
    await ops(c.id, [{ op: "set_html", frame: "gn", html: "<p>after</p>" }]);
    const r = await apiJson(`/frames/gn?canvas=${c.id}&at=${own.body.seq}`);
    expect(r.body).toMatchObject({ source: "<p>now</p>", version: own.body.id });
  });

  it("refuses to rebuild from a version over the size limit", async () => {
    const c = await newCanvas("Too big");
    await ops(c.id, [{ op: "create_frame", id: "tb", name: "F", w: 1, h: 1, html: "<p>1</p>" }]);
    const v = await snapshot(c.id);
    await ops(c.id, [{ op: "set_html", frame: "tb", html: "<p>2</p>" }]);
    await env.DB.prepare("UPDATE versions SET bytes = ? WHERE id = ?")
      .bind(3 * 1024 * 1024, v.body.id)
      .run();
    const r = await apiJson(`/frames/tb?canvas=${c.id}&at=1`);
    expect(r.status).toBe(413);
    expect(r.body.error.code).toBe("too_large");
    // The current seq needs no version.
    expect((await apiJson(`/frames/tb?canvas=${c.id}&at=2`)).body.source).toBe("<p>2</p>");
  });
});

describe("snapshots during a delete", () => {
  it("refuses a snapshot once the canvas is being deleted", async () => {
    const c = await newCanvas("Deleting");
    const stub = env.CANVAS.getByName(c.id);
    expect(await stub.snapshot()).not.toBeNull();
    expect((await api(`/canvases/${c.id}`, { method: "DELETE" })).status).toBe(200);
    expect(await stub.snapshot()).toBeNull();
    expect(await stub.snapshot({ freeze: true })).toBeNull();
  });
});
