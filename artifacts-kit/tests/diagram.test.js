// SPDX-License-Identifier: AGPL-3.0-only
// Diagrams without a browser: the Mermaid reader, the graph check and the
// layout's promises (nothing overlaps, the flow runs one way, frames hold
// exactly their nodes), on written graphs and on generated ones.

import assert from "node:assert/strict";
import { test } from "node:test";

import { normalize } from "../src/diagram/graph.js";
import { flattenSegs, layout, tangent } from "../src/diagram/layout.js";
import { cleanLabel, parseMermaid } from "../src/diagram/parse.js";
import { outline, reach, sizeFor } from "../src/diagram/shapes.js";
import { estimate, plain, setText, sizeGraph } from "../src/diagram/text.js";

const read = (text) => {
  const { graph, errors } = parseMermaid(text);
  return { ...graph, errors };
};
const node = (g, id) => g.nodes.find((n) => n.id === id);
const edge = (g, from, to) => g.edges.find((e) => e.from === from && e.to === to);

/** Mermaid text or a graph, laid out with estimated text sizes. */
function lay(source) {
  const raw = typeof source === "string" ? parseMermaid(source).graph : source;
  const { graph, errors } = normalize(raw);
  sizeGraph(graph, estimate);
  return { graph, errors, laid: layout(graph) };
}

// ---- the reader --------------------------------------------------------------------------

test("the header gives the direction", () => {
  assert.equal(read("flowchart LR\n a-->b").direction, "LR");
  assert.equal(read("graph TD\n a-->b").direction, "TB");
  assert.equal(read("flowchart TB\n a-->b").direction, "TB");
  assert.equal(read("flowchart BT\n a-->b").direction, "BT");
  assert.equal(read("flowchart RL;a-->b").direction, "RL");
  assert.equal(read("flowchart\n a-->b").direction, "TB");
});

test("every node shape", () => {
  const g = read(`flowchart TD
    a[Rect]
    b(Round)
    c([Stadium])
    d[(Database)]
    e((Circle))
    f{Diamond}
    g{{Hexagon}}
    h[/Parallelogram/]
    i>Flag]
    j[[Subroutine]]
    k[\\Other way\\]
    l[/Trapezoid\\]
    m[\\Upside down/]
    n(((Twice)))
    o`);
  assert.deepEqual(g.errors, []);
  assert.deepEqual(
    g.nodes.map((n) => [n.id, n.shape, n.label]),
    [
      ["a", "rect", "Rect"],
      ["b", "round", "Round"],
      ["c", "stadium", "Stadium"],
      ["d", "database", "Database"],
      ["e", "circle", "Circle"],
      ["f", "diamond", "Diamond"],
      ["g", "hexagon", "Hexagon"],
      ["h", "parallelogram", "Parallelogram"],
      ["i", "flag", "Flag"],
      ["j", "subroutine", "Subroutine"],
      ["k", "parallelogram-alt", "Other way"],
      ["l", "trapezoid", "Trapezoid"],
      ["m", "trapezoid-alt", "Upside down"],
      ["n", "circle", "Twice"],
      ["o", "rect", "o"],
    ],
  );
});

test("every kind of edge", () => {
  const g = read(`flowchart TD
    a --> b
    a --- c
    a -.-> d
    a ==> e
    a --o f
    a --x g
    a <--> h
    a -.- i
    a === j
    a o--o k
    a x--x l
    a <-.-> m`);
  assert.deepEqual(g.errors, []);
  const got = Object.fromEntries(g.edges.map((e) => [e.to, [e.style, e.tail, e.head]]));
  assert.deepEqual(got, {
    b: ["solid", "none", "arrow"],
    c: ["solid", "none", "none"],
    d: ["dashed", "none", "arrow"],
    e: ["thick", "none", "arrow"],
    f: ["solid", "none", "circle"],
    g: ["solid", "none", "cross"],
    h: ["solid", "arrow", "arrow"],
    i: ["dashed", "none", "none"],
    j: ["thick", "none", "none"],
    k: ["solid", "circle", "circle"],
    l: ["solid", "cross", "cross"],
    m: ["dashed", "arrow", "arrow"],
  });
});

test("edge labels, both ways of writing them", () => {
  const g = read(`flowchart TD
    a -->|pipe label| b
    a -- text label --> c
    a -. dotted label .-> d
    a == thick label ==> e
    a -- "quoted, with: punctuation" --> f
    a -->|"quoted | pipe"| g
    a -- open ended --- h`);
  assert.deepEqual(g.errors, []);
  assert.deepEqual(
    g.edges.map((e) => [e.to, e.label, e.style, e.head]),
    [
      ["b", "pipe label", "solid", "arrow"],
      ["c", "text label", "solid", "arrow"],
      ["d", "dotted label", "dashed", "arrow"],
      ["e", "thick label", "thick", "arrow"],
      ["f", "quoted, with: punctuation", "solid", "arrow"],
      ["g", "quoted | pipe", "solid", "arrow"],
      ["h", "open ended", "solid", "none"],
    ],
  );
});

test("a longer link asks for more ranks", () => {
  const g = read("flowchart TD\n a --> b\n a ---> c\n a ----> d\n a ---- e\n a -..-> f\n a ===> g\n a -- far ---> h");
  assert.deepEqual(
    g.edges.map((e) => e.length),
    [1, 2, 3, 2, 2, 2, 2],
  );
});

test("chains and ampersands", () => {
  const g = read("flowchart LR\n a --> b --> c\n d & e --> f & g\n h --> i & j --> k");
  assert.deepEqual(g.errors, []);
  assert.deepEqual(
    g.edges.map((e) => `${e.from}>${e.to}`),
    ["a>b", "b>c", "d>f", "d>g", "e>f", "e>g", "h>i", "h>j", "i>k", "j>k"],
  );
});

test("labels keep punctuation, unicode and line breaks", () => {
  const g = read(`flowchart TD
    a["Has (parens), [brackets] & {braces}; and a semicolon"]
    b["naïve café — 日本語 ✓"]
    c["one<br/>two<br>three"]
    d["say #quot;hi#quot; &amp; #35;1"]
    e["**Bold** then plain"]
    f[plain with spaces]`);
  assert.deepEqual(g.errors, []);
  assert.equal(node(g, "a").label, "Has (parens), [brackets] & {braces}; and a semicolon");
  assert.equal(node(g, "b").label, "naïve café — 日本語 ✓");
  assert.equal(node(g, "c").label, "one\ntwo\nthree");
  assert.equal(node(g, "d").label, 'say "hi" & #1');
  assert.equal(node(g, "e").label, "**Bold** then plain");
  assert.equal(node(g, "f").label, "plain with spaces");
  assert.equal(cleanLabel('"`markdown string`"'), "markdown string");
});

test("subgraphs nest, and the innermost one that names a node owns it", () => {
  const g = read(`flowchart TD
    out --> a
    subgraph one [First group]
      a --> b
      subgraph two
        c
      end
      subgraph "Quoted title"
        d
      end
    end
    b --> c`);
  assert.deepEqual(g.errors, []);
  assert.deepEqual(g.groups, [
    { id: "one", label: "First group", parent: null },
    { id: "two", label: "two", parent: "one" },
    { id: "subgraph-1", label: "Quoted title", parent: "one" },
  ]);
  assert.equal(node(g, "out").group, null);
  assert.equal(node(g, "a").group, "one");
  assert.equal(node(g, "b").group, "one");
  assert.equal(node(g, "c").group, "two");
  assert.equal(node(g, "d").group, "subgraph-1");
});

test("comments and styling lines are read and dropped, except the accent class", () => {
  const g = read(`flowchart TD
    %% a comment
    %%{init: {"theme": "dark"}}%%
    a --> b:::accent
    c:::other --> d
    classDef accent fill:#f96,stroke:#333
    classDef other fill:#fff
    class c,d accent
    style a fill:#bbf
    linkStyle 0 stroke:#f00
    click a "https://example.com" "tip"
    click b call alert()
    subgraph s
      direction LR
      e
    end`);
  assert.deepEqual(g.errors, []);
  assert.deepEqual(
    g.nodes.map((n) => [n.id, n.accent]),
    [["a", false], ["b", true], ["c", true], ["d", true], ["e", false]],
  );
  assert.equal(g.direction, "TB");
  // Nothing of a click survives: no link, no handler, no extra node.
  assert.ok(!JSON.stringify(g).includes("example.com"));
  assert.ok(!JSON.stringify(g).includes("alert"));
});

test("front matter is skipped", () => {
  const g = read("---\ntitle: A title\n---\nflowchart LR\n a --> b");
  assert.deepEqual(g.errors, []);
  assert.equal(g.direction, "LR");
  assert.equal(g.nodes.length, 2);
});

test("a line that cannot be read is named and skipped", () => {
  const g = read(`flowchart TD
    a --> b
    b --> c[unclosed
    c -->> d
    e --> f
    g -- no end
    subgraph open
      h`);
  assert.deepEqual(
    g.errors.map((e) => e.line),
    [3, 4, 6, 7],
  );
  assert.match(g.errors[0].message, /"\[" is not closed/);
  assert.match(g.errors[1].message, /expected a node id/);
  assert.match(g.errors[2].message, /needs text and an end/);
  assert.match(g.errors[3].message, /subgraph "open" is not closed/);
  // The good lines are all there, and half a bad line left nothing behind.
  assert.deepEqual(g.edges.map((e) => e.id), ["a->b", "e->f"]);
  assert.ok(!node(g, "c"));
});

test("other errors: no header, another diagram kind, a stray end", () => {
  assert.match(read("a --> b").errors[0].message, /should start with "flowchart TD"/);
  assert.equal(read("a --> b").edges.length, 1);
  assert.match(read("sequenceDiagram\n A->>B: hi").errors[0].message, /only Mermaid flowcharts/);
  assert.match(read("flowchart TD\n end").errors[0].message, /"end" without a subgraph/);
  assert.match(read("flowchart XY\n a-->b").errors[0].message, /no direction "XY"/);
  assert.equal(read("flowchart TD\n a-->b\n a-->b").edges[1].id, "a->b#2");
});

test("steps and captions come from comment lines", () => {
  const g = read(`flowchart LR
    a --> b --> c
    %% step 1: a, a-->b
    %% caption 1: The first step.
    %% step 2: b, b --> c, c
    %% step 1: b`);
  assert.deepEqual(g.errors, []);
  assert.deepEqual(g.steps, [
    { ids: ["a", "a->b", "b"], caption: "The first step." },
    { ids: ["b", "b->c", "c"], caption: "" },
  ]);
  const { graph, errors } = normalize(g);
  assert.deepEqual(errors, []);
  assert.deepEqual([...graph.steps[0].nodes], ["a", "b"]);
  assert.deepEqual([...graph.steps[0].edges], ["a->b"]);
  assert.equal(graph.steps[0].caption, "The first step.");
});

// ---- the graph check -----------------------------------------------------------------------

test("a graph as data is filled in and checked", () => {
  const { graph, errors } = normalize({
    direction: "LR",
    nodes: [{ id: "a", label: "A", shape: "database", accent: true, step: 1 }, { id: "b", group: "g" }, { id: "a" }, { id: "c", shape: "star", group: "nope" }],
    edges: [{ from: "a", to: "b", label: "x", style: "dashed", step: [1, 2] }, { from: "a", to: "b" }, { from: "b", to: "new" }, { from: "a" }, { from: "a", to: "c", style: "wavy" }],
    groups: [{ id: "g", label: "Group" }, { id: "h", parent: "missing" }, { id: "g" }],
    steps: [["a", "a->b"], { ids: ["b", "ghost"], caption: "Second" }],
  });
  assert.equal(graph.direction, "LR");
  assert.deepEqual(graph.nodes.map((n) => [n.id, n.shape, n.group]), [["a", "database", null], ["b", "rect", "g"], ["c", "rect", null], ["new", "rect", null]]);
  assert.deepEqual(graph.edges.map((e) => e.id), ["a->b", "a->b#2", "b->new", "a->c"]);
  assert.equal(graph.edges[0].head, "arrow");
  assert.equal(errors.length, 8, errors.join("\n"));
  // Steps: the list, plus the numbers on nodes and edges.
  assert.deepEqual([...graph.steps[0].nodes], ["a"]);
  assert.deepEqual([...graph.steps[0].edges].sort(), ["a->b", "a->b#2"]);
  assert.deepEqual([...graph.steps[1].edges], ["a->b"]);
  assert.equal(graph.steps[1].caption, "Second");
});

test("a step names an edge with any arrow, and a long one stays fast", () => {
  const { graph, errors } = normalize({
    nodes: [{ id: "a" }, { id: "b" }],
    edges: [{ from: "a", to: "b" }],
    steps: [["a -.-> b"], ["a==>b"], ["a" + "--".repeat(50000)]],
  });
  assert.deepEqual([...graph.steps[0].edges], ["a->b"]);
  assert.deepEqual([...graph.steps[1].edges], ["a->b"]);
  assert.equal(graph.steps[2].edges.size, 0);
  assert.equal(errors.length, 1, errors.join("\n"));
});

test("an edge to a subgraph is refused with a reason", () => {
  const { graph, errors } = normalize(read("flowchart TD\n a --> g\n subgraph g\n b\n end"));
  assert.match(errors[0], /cannot end at the subgraph "g"/);
  assert.deepEqual(graph.nodes.map((n) => n.id), ["a", "b"]);
  assert.equal(graph.edges.length, 0);
});

test("a group inside itself goes to the top", () => {
  const { graph, errors } = normalize({ nodes: [{ id: "a", group: "x" }], groups: [{ id: "x", parent: "y" }, { id: "y", parent: "x" }] });
  assert.equal(errors.length, 1);
  assert.ok(graph.groups.some((g) => g.parent === null));
  assert.doesNotThrow(() => layout(sizeGraph(graph, estimate)));
});

// ---- text and shapes ---------------------------------------------------------------------------

test("labels wrap between words and keep bold runs", () => {
  const set = setText("**Bold** words that go on for long enough to wrap twice or so", { size: 13, line: 18 }, 120, estimate);
  assert.ok(set.lines.length >= 3);
  assert.ok(set.w <= 120 + 1);
  assert.equal(set.h, set.lines.length * 18);
  assert.deepEqual(set.lines[0][0], { text: "Bold", bold: true, w: estimate("Bold", { size: 13 }) });
  assert.equal(setText("a\nb", { size: 13, line: 18 }, 120, estimate).lines.length, 2);
  assert.equal(plain("**Bold** and\nplain"), "Bold and plain");
});

test("every shape has an outline, a size and an edge to meet", () => {
  for (const shape of ["rect", "round", "stadium", "database", "circle", "diamond", "hexagon", "parallelogram", "parallelogram-alt", "trapezoid", "trapezoid-alt", "flag", "subroutine"]) {
    const { w, h } = sizeFor(shape, 80, 18);
    assert.ok(w >= 80 && h >= 18, shape);
    assert.match(outline(shape, w, h).d, /^M[-\d. ]+/, shape);
    for (const axis of ["x", "y"]) {
      const far = reach(shape, w, h, axis, 0, 1);
      assert.ok(far > 0 && far <= (axis === "x" ? w : h) / 2 + 1e-9, `${shape} ${axis}`);
    }
  }
  // A diamond's side is nearer the center away from its point.
  assert.ok(reach("diamond", 100, 60, "y", 20) < reach("diamond", 100, 60, "y", 0));
});

// ---- the layout's promises ------------------------------------------------------------------------

const box = (n) => [n.x - n.w / 2, n.y - n.h / 2, n.x + n.w / 2, n.y + n.h / 2];
const frame = (g) => [g.x, g.y, g.x + g.w, g.y + g.h];
const overlap = (a, b, gap = 0) => a[0] < b[2] + gap && b[0] < a[2] + gap && a[1] < b[3] + gap && b[1] < a[3] + gap;
const inside = (a, b) => a[0] >= b[0] - 1e-6 && a[1] >= b[1] - 1e-6 && a[2] <= b[2] + 1e-6 && a[3] <= b[3] + 1e-6;

/** Fails when the layout breaks a promise. `where` names the graph. */
function check({ graph, laid }, where = "") {
  const at = new Map(laid.nodes.map((n) => [n.id, n]));
  assert.equal(laid.nodes.length, graph.nodes.length, `${where}: every node is placed`);
  assert.equal(laid.edges.length, graph.edges.length, `${where}: every edge is routed`);
  const all = [laid.width, laid.height];
  for (const n of laid.nodes) all.push(n.x, n.y);
  for (const g of laid.groups) all.push(g.x, g.y, g.w, g.h);
  for (const e of laid.edges) for (const [, ...v] of e.segs) all.push(...v);
  assert.ok(all.every(Number.isFinite), `${where}: every coordinate is a number`);

  // Nothing leaves the drawing.
  const bounds = [-1e-6, -1e-6, laid.width + 1e-6, laid.height + 1e-6];
  for (const n of laid.nodes) assert.ok(inside(box(n), bounds), `${where}: ${n.id} is inside the drawing`);
  for (const g of laid.groups) assert.ok(inside(frame(g), bounds), `${where}: frame ${g.id} is inside the drawing`);

  // No two nodes overlap, with some air between them.
  for (let i = 0; i < laid.nodes.length; i++) {
    for (let j = i + 1; j < laid.nodes.length; j++) {
      const [a, b] = [laid.nodes[i], laid.nodes[j]];
      assert.ok(!overlap(box(a), box(b), 8), `${where}: ${a.id} and ${b.id} overlap`);
    }
  }

  // Edge labels sit clear of every node, and of each other.
  const labels = laid.edges.filter((e) => e.label).map((e) => ({ id: e.id, box: box(e.label) }));
  for (const l of labels) {
    for (const n of laid.nodes) assert.ok(!overlap(l.box, box(n)), `${where}: the label of ${l.id} is on ${n.id}`);
  }
  for (let i = 0; i < labels.length; i++) {
    for (let j = i + 1; j < labels.length; j++) assert.ok(!overlap(labels[i].box, labels[j].box), `${where}: labels of ${labels[i].id} and ${labels[j].id} overlap`);
  }

  // Edges run with the flow, except those turned to break a cycle.
  const along = { TB: (n) => n.y, BT: (n) => -n.y, LR: (n) => n.x, RL: (n) => -n.x }[laid.direction];
  for (const e of laid.edges) {
    if (e.from === e.to) continue;
    const [a, b] = [at.get(e.from), at.get(e.to)];
    if (e.reversed) assert.ok(along(a) > along(b), `${where}: ${e.id} was turned, so it runs against the flow`);
    else assert.ok(along(a) < along(b), `${where}: ${e.id} runs with the flow`);
    // And each starts and ends on its own nodes.
    const pts = flattenSegs(e.segs, 4);
    const first = [e.segs[0][1], e.segs[0][2]];
    const last = pts[pts.length - 1];
    const near = (p, n) => p[0] >= n.x - n.w / 2 - 1 && p[0] <= n.x + n.w / 2 + 1 && p[1] >= n.y - n.h / 2 - 1 && p[1] <= n.y + n.h / 2 + 1;
    assert.ok(near(first, a), `${where}: ${e.id} starts at ${e.from}`);
    assert.ok(near(last, b), `${where}: ${e.id} ends at ${e.to}`);
  }

  // A frame holds its nodes and frames, and nothing else.
  const groups = new Map(graph.groups.map((g) => [g.id, g]));
  const within = (id, group) => {
    for (let p = id; p !== null; p = groups.get(p).parent) if (p === group) return true;
    return false;
  };
  for (const g of laid.groups) {
    for (const n of graph.nodes) {
      const member = n.group !== null && within(n.group, g.id);
      const b = box(at.get(n.id));
      if (member) assert.ok(inside(b, frame(g)), `${where}: ${n.id} is inside its frame ${g.id}`);
      else assert.ok(!overlap(b, frame(g)), `${where}: ${n.id} is not in frame ${g.id} but touches it`);
    }
    for (const h of laid.groups) {
      if (h.id === g.id) continue;
      if (within(h.id, g.id)) assert.ok(inside(frame(h), frame(g)), `${where}: frame ${h.id} is inside ${g.id}`);
      else if (!within(g.id, h.id)) assert.ok(!overlap(frame(g), frame(h)), `${where}: frames ${g.id} and ${h.id} overlap`);
    }
  }
}

/** How many edge segments pass through a node that is not theirs. */
function throughNodes(laid) {
  let hits = 0;
  for (const e of laid.edges) {
    const pts = flattenSegs(e.segs, 16);
    pts.unshift([e.segs[0][1], e.segs[0][2]]);
    for (const n of laid.nodes) {
      if (n.id === e.from || n.id === e.to) continue;
      const b = box(n);
      if (pts.some((p) => p[0] > b[0] + 1 && p[0] < b[2] - 1 && p[1] > b[1] + 1 && p[1] < b[3] - 1)) hits++;
    }
  }
  return hits;
}

const PIPELINE = "flowchart LR\n a[Fetch] --> b[Parse] --> c[Validate] --> d[Transform] --> e[Load]";
const TREE = `flowchart TD
  root --> a & b & c
  a --> a1 & a2
  b --> b1 & b2 & b3
  c --> c1`;
const SERVICES = `flowchart TD
  user((User)) --> web[Web]
  web --> api[API]
  subgraph core [Core]
    api --> auth[Auth] & orders[Orders] & catalog[Catalog]
    subgraph data [Data]
      users[(Users)]
      orderdb[(Orders)]
      products[(Products)]
    end
    auth --> users
    orders --> orderdb
    catalog --> products
    orders --> queue[/Events/]
    subgraph workers [Workers]
      billing[Billing]
      mailer[Mailer]
    end
    queue --> billing & mailer
  end
  billing --> bank>Bank]
  mailer --> smtp>Mail]
  billing -. receipt .-> mailer`;
const RETRY = `flowchart TD
  start --> fetch --> run --> ok{OK?}
  ok -->|yes| done
  ok -->|no| retry
  retry --> fetch
  run --> run
  retry -->|again| retry
  a --> b
  b --> a
  a --> b`;

test("a pipeline is one straight line", () => {
  const { graph, laid } = lay(PIPELINE);
  check({ graph, laid }, "pipeline");
  const ys = laid.nodes.map((n) => n.y);
  assert.ok(Math.max(...ys) - Math.min(...ys) < 1e-6, "all on one line");
  const xs = laid.nodes.map((n) => n.x);
  assert.deepEqual([...xs].sort((a, b) => a - b), xs, "in the order written");
  for (const e of laid.edges) assert.ok(e.segs.every((s) => s[0] !== "C"), "edges are straight");
});

test("a tree keeps parents over their children", () => {
  const { graph, laid } = lay(TREE);
  check({ graph, laid }, "tree");
  const at = new Map(laid.nodes.map((n) => [n.id, n]));
  for (const [p, kids] of [["root", ["a", "b", "c"]], ["a", ["a1", "a2"]], ["b", ["b1", "b2", "b3"]]]) {
    const xs = kids.map((k) => at.get(k).x);
    assert.ok(at.get(p).x >= Math.min(...xs) - 1 && at.get(p).x <= Math.max(...xs) + 1, `${p} is over its children`);
  }
  assert.equal(at.get("c").x, at.get("c1").x, "an only child is straight below");
  assert.equal(throughNodes(laid), 0);
});

test("a service map: frames hold exactly their nodes", () => {
  const { graph, errors, laid } = lay(SERVICES);
  assert.deepEqual(errors, []);
  check({ graph, laid }, "services");
  assert.equal(laid.groups.length, 3);
  assert.equal(throughNodes(laid), 0);
  // What only receives from inside a frame stands past it.
  const core = laid.groups.find((g) => g.id === "core");
  const at = new Map(laid.nodes.map((n) => [n.id, n]));
  assert.ok(at.get("bank").y > core.y + core.h);
  assert.ok(at.get("user").y < core.y);
});

test("a retry loop: the back edge is turned, the rest runs down", () => {
  const { graph, laid } = lay(RETRY);
  check({ graph, laid }, "retry");
  const turned = laid.edges.filter((e) => e.reversed).map((e) => e.id);
  assert.deepEqual(turned, ["retry->fetch", "b->a"]);
  assert.equal(laid.edges.filter((e) => e.loop).length, 2);
  // The loop's arrow still points at the node it is written to reach.
  const back = laid.edges.find((e) => e.id === "retry->fetch");
  const pts = flattenSegs(back.segs, 4);
  const fetch = laid.nodes.find((n) => n.id === "fetch");
  assert.ok(Math.abs(pts[pts.length - 1][1] - (fetch.y + fetch.h / 2)) < 1.5, "it arrives under fetch");
  assert.ok(tangent(back.segs, true)[1] < 0, "pointing up");
  // The three edges between a and b do not lie on each other.
  const lanes = laid.edges.filter((e) => ["a", "b"].includes(e.from) && e.from !== e.to && ["a", "b"].includes(e.to)).map((e) => e.segs[0][1]);
  assert.equal(new Set(lanes.map((x) => Math.round(x))).size, 3);
});

test("the four directions are the same drawing, turned", () => {
  const body = "\n a --> b --> c\n a --> d\n subgraph g [G]\n b\n d\n end";
  const sizes = {};
  for (const dir of ["TB", "BT", "LR", "RL"]) {
    const { graph, laid } = lay(`flowchart ${dir}${body}`);
    check({ graph, laid }, dir);
    sizes[dir] = [laid.width, laid.height];
  }
  assert.deepEqual(sizes.TB, sizes.BT);
  assert.deepEqual(sizes.LR, sizes.RL);
});

test("a longer link puts more ranks between its nodes", () => {
  const { laid } = lay("flowchart TD\n a --> b\n a ---> c\n a ----> d");
  const y = Object.fromEntries(laid.nodes.map((n) => [n.id, n.y]));
  assert.ok(y.b < y.c && y.c < y.d);
  assert.ok(Math.abs(y.c - y.a - 2 * (y.b - y.a)) < 1e-6);
});

test("an edge label has a place of its own on its edge", () => {
  const { graph, laid } = lay("flowchart TD\n a -->|first label| b\n a -->|second label| c\n a --> d");
  check({ graph, laid }, "labels");
  for (const e of laid.edges.filter((e) => e.label)) {
    const pts = flattenSegs(e.segs, 16);
    assert.ok(pts.some((p) => Math.abs(p[0] - e.label.x) < 1 && Math.abs(p[1] - e.label.y) < e.label.h), `${e.id} passes through its label`);
  }
});

test("parts that are not connected are packed, not stacked in one row", () => {
  const { graph, laid } = lay("flowchart TD\n" + Array.from({ length: 12 }, (_, i) => ` p${i} --> q${i}`).join("\n"));
  check({ graph, laid }, "parts");
  assert.ok(laid.width / laid.height < 4, `${laid.width} by ${laid.height}`);
  const empty = lay({ nodes: [], edges: [] });
  assert.deepEqual([empty.laid.width, empty.laid.height], [0, 0]);
});

test("an empty frame and a lone node still draw", () => {
  const { graph, laid } = lay("flowchart TD\n subgraph empty [Nothing here]\n end\n alone");
  check({ graph, laid }, "empty");
  assert.equal(laid.groups.length, 1);
  assert.ok(laid.groups[0].w >= graph.groups[0].titleW);
});

test("the same graph gives the same layout", () => {
  for (const text of [SERVICES, RETRY, TREE]) {
    assert.deepEqual(JSON.parse(JSON.stringify(lay(text).laid)), JSON.parse(JSON.stringify(lay(text).laid)));
  }
});

// ---- generated graphs --------------------------------------------------------------------------------

/** A small seeded generator: the same graphs on every run. */
function random(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 0x100000000;
  };
}

function randomGraph(seed, { cycles = false, groups = false } = {}) {
  const rand = random(seed);
  const n = 5 + Math.floor(rand() * 56);
  const shapes = ["rect", "round", "stadium", "database", "circle", "diamond", "hexagon", "flag"];
  const nodes = Array.from({ length: n }, (_, i) => ({
    id: `n${i}`,
    label: "word ".repeat(1 + Math.floor(rand() * 4)).trim() + ` ${i}`,
    shape: shapes[Math.floor(rand() * shapes.length)],
  }));
  const edges = [];
  for (let i = 1; i < n; i++) {
    // Mostly a tree, with some extra edges forward and, if asked, back.
    if (rand() < 0.92) edges.push({ from: `n${Math.floor(rand() * i)}`, to: `n${i}` });
    if (rand() < 0.3) edges.push({ from: `n${Math.floor(rand() * i)}`, to: `n${i}`, label: rand() < 0.4 ? "label" : "", style: rand() < 0.3 ? "dashed" : "solid" });
    if (cycles && rand() < 0.12) edges.push({ from: `n${i}`, to: `n${Math.floor(rand() * (i + 1))}`, label: rand() < 0.3 ? "back" : "" });
  }
  const out = { direction: ["TB", "LR", "BT", "RL"][Math.floor(rand() * 4)], nodes, edges, groups: [] };
  if (groups) {
    const count = 1 + Math.floor(rand() * 5);
    for (let g = 0; g < count; g++) {
      out.groups.push({ id: `g${g}`, label: `Group ${g}`, parent: g > 0 && rand() < 0.4 ? `g${Math.floor(rand() * g)}` : null });
    }
    for (const node of nodes) if (rand() < 0.6) node.group = `g${Math.floor(rand() * count)}`;
  }
  return out;
}

test("random graphs of 5 to 60 nodes keep every promise, and finish fast", () => {
  let slowest = 0;
  for (let seed = 1; seed <= 60; seed++) {
    const raw = randomGraph(seed);
    const started = performance.now();
    const got = lay(raw);
    slowest = Math.max(slowest, performance.now() - started);
    assert.deepEqual(got.errors, []);
    check(got, `seed ${seed}`);
    assert.ok(!got.laid.edges.some((e) => e.reversed), `seed ${seed}: nothing to turn in a graph without cycles`);
  }
  assert.ok(slowest < 1500, `the slowest took ${slowest.toFixed(0)} ms`);
});

test("random graphs with cycles, self-loops and nested frames keep every promise", () => {
  let slowest = 0;
  for (let seed = 101; seed <= 180; seed++) {
    const raw = randomGraph(seed, { cycles: true, groups: seed % 2 === 0 });
    const started = performance.now();
    const got = lay(raw);
    slowest = Math.max(slowest, performance.now() - started);
    check(got, `seed ${seed}`);
  }
  assert.ok(slowest < 1500, `the slowest took ${slowest.toFixed(0)} ms`);
});

test("random graphs lay out the same way twice", () => {
  for (const seed of [3, 104, 150]) {
    const once = JSON.stringify(lay(randomGraph(seed, { cycles: true, groups: true })).laid);
    assert.equal(JSON.stringify(lay(randomGraph(seed, { cycles: true, groups: true })).laid), once);
  }
});

test("edges of random graphs stay out of nodes that are not theirs", () => {
  let [hits, edges] = [0, 0];
  for (let seed = 1; seed <= 40; seed++) {
    const { laid } = lay(randomGraph(seed, { cycles: seed % 2 === 0, groups: seed % 3 === 0 }));
    hits += throughNodes(laid);
    edges += laid.edges.length;
  }
  assert.equal(hits, 0, `${hits} of ${edges} edges pass through a node`);
});
