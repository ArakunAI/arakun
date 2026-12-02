// SPDX-License-Identifier: AGPL-3.0-only
// The graph a diagram draws, whichever way it came in: Mermaid text or
// plain data. `normalize` checks it and fills in what was left out, and
// reports what it had to drop instead of throwing.

import { cleanLabel } from "./parse.js";

export const SHAPES = [
  "rect",
  "round",
  "stadium",
  "database",
  "circle",
  "diamond",
  "hexagon",
  "parallelogram",
  "parallelogram-alt",
  "trapezoid",
  "trapezoid-alt",
  "flag",
  "subroutine",
];
const STYLES = ["solid", "dashed", "thick"];
const ENDS = ["none", "arrow", "circle", "cross"];
const DIRECTIONS = { TD: "TB", TB: "TB", BT: "BT", LR: "LR", RL: "RL" };

const text = (v) => (v === null || v === undefined ? "" : cleanLabel(String(v)));
const list = (v) => (Array.isArray(v) ? v : []);

/**
 * @param {object} raw `{ direction, nodes, edges, groups, steps }`
 * @returns {{ graph: object, errors: string[] }}
 */
export function normalize(raw) {
  const errors = [];
  if (!raw || typeof raw !== "object") return { graph: empty(), errors: ["a diagram is Mermaid text or { nodes, edges }"] };
  const direction = DIRECTIONS[String(raw.direction ?? "TB").toUpperCase()];
  if (!direction) errors.push(`no direction "${raw.direction}": TD, TB, BT, LR, RL`);

  const groups = new Map();
  for (const g of list(raw.groups)) {
    const id = String(g?.id ?? "");
    if (!id || groups.has(id)) {
      errors.push(id ? `there are two groups "${id}"` : "a group has no id");
      continue;
    }
    groups.set(id, { id, label: text(g.label ?? id), parent: g.parent == null ? null : String(g.parent) });
  }
  for (const g of groups.values()) {
    if (g.parent !== null && !groups.has(g.parent)) {
      errors.push(`group "${g.id}" is in "${g.parent}", which is not a group`);
      g.parent = null;
    }
    // A group inside itself, however far up, goes to the top instead.
    const seen = new Set([g.id]);
    for (let p = g.parent; p !== null; p = groups.get(p).parent) {
      if (seen.has(p)) {
        errors.push(`group "${g.id}" is inside itself`);
        g.parent = null;
        break;
      }
      seen.add(p);
    }
  }

  const nodes = new Map();
  const add = (n) => {
    const id = String(n?.id ?? "");
    if (!id) return errors.push("a node has no id");
    if (nodes.has(id)) return errors.push(`there are two nodes "${id}"`);
    let shape = n.shape ?? "rect";
    if (!SHAPES.includes(shape)) {
      errors.push(`node "${id}" has no shape "${shape}": ${SHAPES.join(", ")}`);
      shape = "rect";
    }
    let group = n.group == null ? null : String(n.group);
    if (group !== null && !groups.has(group)) {
      errors.push(`node "${id}" is in "${group}", which is not a group`);
      group = null;
    }
    nodes.set(id, { id, label: text(n.label ?? id) || id, shape, group, accent: Boolean(n.accent), step: n.step ?? null });
  };
  list(raw.nodes).forEach(add);

  const edges = [];
  const ids = new Set();
  for (const e of list(raw.edges)) {
    const from = String(e?.from ?? "");
    const to = String(e?.to ?? "");
    if (!from || !to) {
      errors.push("an edge needs from and to");
      continue;
    }
    // As in Mermaid, an edge may name a node that was never declared.
    for (const id of [from, to]) if (!nodes.has(id)) add({ id });
    let style = e.style ?? "solid";
    if (!STYLES.includes(style)) {
      errors.push(`edge ${from} to ${to} has no style "${style}": ${STYLES.join(", ")}`);
      style = "solid";
    }
    const end = (v, fallback) => (ENDS.includes(v) ? v : fallback);
    let id = e.id == null ? `${from}->${to}` : String(e.id);
    for (let n = 2; ids.has(id); n++) id = `${e.id ?? `${from}->${to}`}#${n}`;
    ids.add(id);
    edges.push({
      id,
      from,
      to,
      label: text(e.label),
      style,
      head: end(e.head, "arrow"),
      tail: end(e.tail, "none"),
      length: Math.min(Math.max(Math.floor(Number(e.length) || 1), 1), 8),
      step: e.step ?? null,
    });
  }

  // Mermaid lets an edge end at a subgraph. Here a frame is not a node.
  for (const id of [...nodes.keys()]) {
    if (!groups.has(id)) continue;
    errors.push(`an edge cannot end at the subgraph "${id}"; link to a node inside it`);
    nodes.delete(id);
    for (let i = edges.length - 1; i >= 0; i--) if (edges[i].from === id || edges[i].to === id) edges.splice(i, 1);
  }

  const graph = { direction: direction ?? "TB", nodes: [...nodes.values()], edges, groups: [...groups.values()], steps: [] };
  graph.steps = steps(raw, graph, errors);
  return { graph, errors };
}

function empty() {
  return { direction: "TB", nodes: [], edges: [], groups: [], steps: [] };
}

/**
 * `[from, to]` around the first arrow (`->`, `-->`, `==>`, `-.->`) in `id`, or
 * null. A scan, not a regex: `/^(.+?)\s*[-=.]+>\s*(.+)$/` backtracks
 * quadratically on a long run of dashes with no `>`.
 */
function arrowEnds(id) {
  for (let k = id.indexOf(">"); k >= 0; k = id.indexOf(">", k + 1)) {
    // The regex's first group is never empty, so the arrow starts at 1 at the earliest.
    let start = k;
    while (start > 1 && "-=.".includes(id[start - 1])) start--;
    if (start === k) continue;
    const from = id.slice(0, start).trimEnd();
    const to = id.slice(k + 1).trimStart();
    // A blank end names no node, so no edge either.
    return from && to ? [id, from, to] : null;
  }
  return null;
}

/**
 * The steps as `{ nodes: Set, edges: Set, caption }`, from a list (ids, or
 * `{ ids, caption }`) and from `step` numbers on nodes and edges.
 */
function steps(raw, graph, errors) {
  const out = [];
  const at = (i) => (out[i] ??= { nodes: new Set(), edges: new Set(), caption: "" });
  const nodeIds = new Set(graph.nodes.map((n) => n.id));
  list(raw.steps).forEach((s, i) => {
    const step = at(i);
    const ids = Array.isArray(s) ? s : list(s?.ids);
    if (!Array.isArray(s) && s?.caption) step.caption = text(s.caption);
    for (const item of ids) {
      const id = String(item);
      if (nodeIds.has(id)) {
        step.nodes.add(id);
        continue;
      }
      // "a->b" and "a-->b" both name every edge from a to b.
      const m = arrowEnds(id);
      const hit = graph.edges.filter((e) => e.id === id || (m && e.from === m[1] && e.to === m[2]));
      if (hit.length) hit.forEach((e) => step.edges.add(e.id));
      else errors.push(`step ${i + 1} names "${id}", which is not a node or an edge`);
    }
  });
  const numbered = (item, set) => {
    for (const n of [].concat(item.step ?? [])) {
      const i = Math.floor(Number(n));
      if (i >= 1 && i <= 99) at(i - 1)[set].add(item.id);
      else errors.push(`"${item.id}" has step ${n}; steps are numbered from 1`);
    }
  };
  graph.nodes.forEach((n) => numbered(n, "nodes"));
  graph.edges.forEach((e) => numbered(e, "edges"));
  for (let i = 0; i < out.length; i++) at(i);
  return out;
}
