// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
import { describe, expect, it } from "vitest";
import { type ApplyContext, applyEdits, applyOp, MemoryStore, newId } from "../src/model";
import { OpError, parseOp } from "../src/ops";

function setup() {
  const s = new MemoryStore();
  s.putPage({ id: "p1", name: "Page 1", position: 0 });
  let seq = 0;
  let ids = 0;
  const run = (raw: unknown, ctx: Partial<ApplyContext> = {}) =>
    applyOp(s, parseOp(raw), {
      seq: ++seq,
      client: "c1",
      account: "a",
      now: 1000 + seq,
      newId: () => `id${++ids}`,
      ...ctx,
    });
  return { s, run };
}

function code(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof OpError) return e.code;
    throw e;
  }
  return "ok";
}

describe("applyEdits", () => {
  it("applies edits in order, each to the previous result", () => {
    expect(
      applyEdits("<b>a</b>", [
        { find: "a", replace: "bb" },
        { find: "bb", replace: "c" },
      ]),
    ).toBe("<b>c</b>");
  });
  it("refuses a find that is missing or repeated, naming the edit", () => {
    expect(() => applyEdits("aa", [{ find: "a", replace: "x" }])).toThrow(/edit 0.*more than once/);
    let err: unknown;
    try {
      applyEdits("abc", [
        { find: "a", replace: "x" },
        { find: "zz", replace: "y" },
      ]);
    } catch (e) {
      err = e;
    }
    expect(err).toBeInstanceOf(OpError);
    expect((err as OpError).code).toBe("no_match");
    expect((err as OpError).data.edit).toBe(1);
  });

  it("refuses an edit that grows the source past the limit, even if a later one shrinks it", () => {
    const big = "y".repeat(1_500_001);
    expect(() =>
      applyEdits("<p>x</p>", [
        { find: "x", replace: big },
        { find: big, replace: "z" },
      ]),
    ).toThrow(/edit 0/);
  });
});

describe("applyOp", () => {
  it("creates frames with ids, the first page and rising z, and returns the normalized op", () => {
    const { s, run } = setup();
    const a = run({ op: "create_frame", name: "A", w: 100, h: 50, html: "<p>a</p>" });
    const b = run({ op: "create_frame", name: "B", x: 10, y: 20, w: 100, h: 50 });
    expect(a.op).toMatchObject({ id: "id1", page: "p1", z: 0, x: 0, y: 0 });
    expect(b.op).toMatchObject({ id: "id2", page: "p1", z: 1 });
    expect(s.frame("id1")).toMatchObject({
      kind: "html",
      source: "<p>a</p>",
      rev: 1,
      revClient: "c1",
    });
    expect(code(() => run({ op: "create_frame", id: "id1", name: "dup", w: 1, h: 1 }))).toBe(
      "exists",
    );
  });

  it("moves, resizes, renames, locks, reorders z and deletes", () => {
    const { s, run } = setup();
    run({ op: "create_frame", id: "f", name: "F", w: 10, h: 10 });
    run({ op: "create_page", id: "p2", name: "Two" });
    run({ op: "move", frame: "f", x: 5, y: 6 });
    run({ op: "resize", frame: "f", w: 7, h: 8 });
    run({ op: "set_name", frame: "f", name: "G" });
    run({ op: "lock", frame: "f", locked: true });
    run({ op: "set_z", frame: "f", z: 9 });
    run({ op: "set_page", frame: "f", page: "p2" });
    expect(s.frame("f")).toMatchObject({
      x: 5,
      y: 6,
      w: 7,
      h: 8,
      name: "G",
      locked: true,
      z: 9,
      page: "p2",
      rev: 1,
    });
    expect(code(() => run({ op: "set_page", frame: "f", page: "nope" }))).toBe("not_found");
    run({ op: "delete", frame: "f" });
    expect(s.frame("f")).toBeNull();
    expect(code(() => run({ op: "move", frame: "f", x: 0, y: 0 }))).toBe("not_found");
  });

  it("keeps pages ordered through create, reorder and delete", () => {
    const { s, run } = setup();
    run({ op: "create_page", id: "p2", name: "Two" });
    run({ op: "create_page", id: "p0", name: "Zero", index: 0 });
    expect(s.pages().map((p) => p.id)).toEqual(["p0", "p1", "p2"]);
    run({ op: "reorder_pages", order: ["p2", "p0", "p1"] });
    expect(s.pages().map((p) => p.id)).toEqual(["p2", "p0", "p1"]);
    expect(code(() => run({ op: "reorder_pages", order: ["p2", "p0"] }))).toBe("invalid");
    run({ op: "rename_page", page: "p0", name: "Cero" });
    run({ op: "create_frame", id: "f", page: "p0", name: "F", w: 1, h: 1 });
    expect(code(() => run({ op: "delete_page", page: "p0" }))).toBe("invalid");
    run({ op: "delete_page", page: "p2" });
    expect(s.pages().map((p) => [p.id, p.position])).toEqual([
      ["p0", 0],
      ["p1", 1],
    ]);
  });

  it("patch_html conflicts only with someone else's change after the base", () => {
    const { s, run } = setup();
    run({ op: "create_frame", id: "f", name: "F", w: 1, h: 1, html: "<p>hello</p>" }); // seq 1, c1
    // Another client edits at seq 2.
    run({ op: "set_html", frame: "f", html: "<p>hello world</p>" }, { client: "c2" });
    // c1 still thinks the frame is at seq 1: refused, with the current HTML.
    try {
      run(
        { op: "patch_html", frame: "f", edits: [{ find: "hello", replace: "bye" }] },
        { base: 1 },
      );
      expect.unreachable();
    } catch (e) {
      expect((e as OpError).code).toBe("conflict");
      expect((e as OpError).data).toMatchObject({ frame: "f", rev: 2, html: "<p>hello world</p>" });
    }
    // c2's own follow-up on the same old base is its own history: no conflict.
    run(
      { op: "patch_html", frame: "f", edits: [{ find: "world", replace: "there" }] },
      { base: 1, client: "c2" },
    );
    // A sender without a client id cannot claim a change as its own.
    run({ op: "set_html", frame: "f", html: "<p>hello there</p>" }, { client: null });
    expect(
      code(() =>
        run(
          { op: "patch_html", frame: "f", edits: [{ find: "hello", replace: "yo" }] },
          { base: 1, client: null },
        ),
      ),
    ).toBe("conflict");
    // Earlier ops in the same batch are its own, with or without a client id.
    run(
      { op: "patch_html", frame: "f", edits: [{ find: "hello", replace: "hello" }] },
      { base: 1, client: null, batch: 5 },
    );
    // With a fresh base it applies.
    run({ op: "patch_html", frame: "f", edits: [{ find: "hello", replace: "bye" }] }, { base: 9 });
    expect(s.frame("f")?.source).toBe("<p>bye there</p>");
    // Without a base (an agent that just read the frame) only the finds have to match.
    run(
      { op: "patch_html", frame: "f", edits: [{ find: "bye", replace: "hi" }] },
      { client: "c3" },
    );
    expect(s.frame("f")?.source).toBe("<p>hi there</p>");
  });

  it("only touches source on the right kind of frame", () => {
    const { s, run } = setup();
    run({ op: "create_scene_frame", id: "sc", name: "Iso", w: 400, h: 300, scene: "let a = 1;" });
    run({ op: "set_scene", frame: "sc", scene: "let a = 2;" });
    expect(s.frame("sc")).toMatchObject({ kind: "scene", source: "let a = 2;" });
    expect(code(() => run({ op: "set_html", frame: "sc", html: "<p/>" }))).toBe("wrong_kind");
    run({ op: "create_frame", id: "h", name: "H", w: 1, h: 1 });
    expect(code(() => run({ op: "set_scene", frame: "h", scene: "" }))).toBe("wrong_kind");
  });

  it("upserts components by name and inserts instances into a frame", () => {
    const { s, run } = setup();
    const c = run({
      op: "upsert_component",
      name: "Badge",
      source: "<span>{{label}}</span>",
      signature: "Badge(label)",
    });
    run({ op: "upsert_component", name: "Badge", description: "a pill" });
    expect(s.component("Badge")).toMatchObject({
      id: c.id,
      source: "<span>{{label}}</span>",
      description: "a pill",
    });
    run({ op: "create_frame", id: "f", name: "F", w: 1, h: 1, html: "<body><main></main></body>" });
    const i = run({
      op: "insert_instance",
      component: "Badge",
      frame: "f",
      props: { label: "<New>" },
      before: "</main>",
    });
    expect(i.op).toMatchObject({ component: c.id, id: i.id });
    expect(s.frame("f")?.source).toBe(
      `<body><main><div data-component="Badge" data-instance="${i.id}"><span>&lt;New&gt;</span></div></main></body>`,
    );
    expect(s.component("Badge")?.instances).toBe(1);
    run({ op: "delete_component", component: "Badge" });
    expect(s.component("Badge")).toBeNull();
    expect(s.instances.size).toBe(0);
  });

  it("keeps component names unique and instance ids unique and escaped", () => {
    const { s, run } = setup();
    const c = run({ op: "upsert_component", name: "Badge", source: "<b>{{label}}</b>" });
    // A new id with a taken name would replace Badge under its instances.
    expect(code(() => run({ op: "upsert_component", id: "other", name: "Badge" }))).toBe("exists");
    expect(s.component("Badge")?.id).toBe(c.id);

    run({ op: "create_frame", id: "f", name: "F", w: 1, h: 1, html: "<body></body>" });
    run({ op: "insert_instance", id: 'a"><script>x</script>', component: "Badge", frame: "f" });
    expect(s.frame("f")?.source).toContain(
      'data-instance="a&quot;&gt;&lt;script&gt;x&lt;/script&gt;"',
    );
    expect(s.frame("f")?.source).not.toContain("<script>");
    run({ op: "insert_instance", id: "i1", component: "Badge", frame: "f" });
    expect(
      code(() => run({ op: "insert_instance", id: "i1", component: "Badge", frame: "f" })),
    ).toBe("exists");
    expect(s.component("Badge")?.instances).toBe(2);
  });

  it("counts a deleted frame's instances off their components", () => {
    const { s, run } = setup();
    run({ op: "upsert_component", name: "Badge", source: "<b>b</b>" });
    run({ op: "create_frame", id: "f", name: "F", w: 1, h: 1 });
    run({ op: "create_frame", id: "g", name: "G", w: 1, h: 1 });
    run({ op: "insert_instance", component: "Badge", frame: "f" });
    run({ op: "insert_instance", component: "Badge", frame: "f" });
    run({ op: "insert_instance", component: "Badge", frame: "g" });
    expect(s.component("Badge")?.instances).toBe(3);
    run({ op: "delete", frame: "f" });
    expect(s.component("Badge")?.instances).toBe(1);
    expect(s.instances.size).toBe(1);
  });

  it("merges, replaces and removes tokens, keeping their order", () => {
    const { s, run } = setup();
    run({
      op: "set_tokens",
      tokens: [
        { name: "--a", type: "color", value: "#000", themes: { light: "#fff" } },
        { name: "--b", type: "color", value: "#111" },
      ],
      themes: ["light"],
    });
    run({
      op: "set_tokens",
      tokens: [
        { name: "--a", type: "color", value: "#222" },
        { name: "--c", type: "size", value: "4px" },
      ],
    });
    expect(s.tokens().map((t) => [t.name, t.value, t.position])).toEqual([
      ["--a", "#222", 0],
      ["--b", "#111", 1],
      ["--c", "4px", 2],
    ]);
    expect(s.tokens()[0]?.themes).toEqual({ light: "#fff" });
    run({ op: "set_tokens", remove: ["--b"] });
    expect(s.tokens().map((t) => t.name)).toEqual(["--a", "--c"]);
    run({
      op: "set_tokens",
      tokens: [{ name: "--z", type: "color", value: "red" }],
      replace: true,
    });
    expect(s.tokens().map((t) => t.name)).toEqual(["--z"]);
    expect(s.themes()).toEqual(["light"]);
  });

  it("saves guidelines and decisions", () => {
    const { s, run } = setup();
    run({ op: "set_guideline", name: "spacing", title: "Spacing", body: "8px grid" });
    run({ op: "set_guideline", name: "spacing", summary: "grid" });
    expect(s.guideline("spacing")).toMatchObject({
      title: "Spacing",
      body: "8px grid",
      summary: "grid",
    });
    run({ op: "set_guideline", name: "spacing", delete: true });
    expect(s.guideline("spacing")).toBeNull();
    const d = run({ op: "save_decision", title: "Use Geist", body: "Because." });
    expect(s.decisions.get(d.id as string)).toMatchObject({ title: "Use Geist", createdBy: "a" });
    expect(code(() => run({ op: "save_decision", title: "x", body: "y", frame: "nope" }))).toBe(
      "not_found",
    );
  });

  it("refuses malformed ops and oversized sources", () => {
    const { run } = setup();
    expect(code(() => run({ op: "teleport", frame: "f" }))).toBe("invalid");
    expect(code(() => run({ op: "create_frame", name: "F", w: -1, h: 1 }))).toBe("invalid");
    expect(code(() => run({ op: "patch_html", frame: "f", edits: [] }))).toBe("invalid");
    expect(
      code(() => run({ op: "create_frame", name: "F", w: 1, h: 1, html: "x".repeat(1_500_001) })),
    ).toBe("too_large");
    // Text that is never stored whole still has to fit: patches, props, guideline bodies.
    const half = "x".repeat(800_000);
    expect(
      code(() => run({ op: "patch_html", frame: "f", edits: [{ find: half, replace: half }] })),
    ).toBe("invalid");
    const props = Object.fromEntries(Array.from({ length: 101 }, (_, i) => [`p${i}`, "v"]));
    expect(code(() => run({ op: "insert_instance", component: "B", frame: "f", props }))).toBe(
      "invalid",
    );
    expect(
      code(() =>
        run({
          op: "insert_instance",
          component: "B",
          frame: "f",
          props: { a: "x".repeat(100_001) },
        }),
      ),
    ).toBe("invalid");
    expect(code(() => run({ op: "set_guideline", name: "g", body: "x".repeat(200_001) }))).toBe(
      "invalid",
    );
  });

  it("replaying normalized ops gives the same state", () => {
    const { s, run } = setup();
    const log = [
      run({ op: "create_frame", name: "A", w: 100, h: 50, html: "<p>a</p>" }),
      run({ op: "create_page", name: "Two" }),
      run({ op: "upsert_component", name: "C", source: "<i></i>" }),
      run({ op: "patch_html", frame: "id1", edits: [{ find: "a", replace: "b" }] }),
    ].map((a, i) => ({ seq: i + 1, op: a.op }));
    const copy = new MemoryStore();
    copy.putPage({ id: "p1", name: "Page 1", position: 0 });
    for (const n of log)
      applyOp(copy, n.op, { seq: n.seq, client: "c1", account: "a", now: 1000 + n.seq });
    expect([...copy.frames.values()]).toEqual([...s.frames.values()]);
    expect(copy.pages()).toEqual(s.pages());
    expect([...copy.components.values()]).toEqual([...s.components.values()]);
  });
});

describe("newId", () => {
  it("is 10 characters of the alphabet, and uses all of it", () => {
    const seen = new Set<string>();
    for (let i = 0; i < 1000; i++) {
      const id = newId();
      expect(id).toMatch(/^[0-9A-Za-z]{10}$/);
      for (const c of id) seen.add(c);
    }
    expect(seen.size).toBe(62);
  });
});
