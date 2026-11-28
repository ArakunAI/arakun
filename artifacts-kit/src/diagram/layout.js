// SPDX-License-Identifier: AGPL-3.0-only
// Where a diagram's nodes, edges and group frames go. A layered layout:
// break the cycles, give every node a rank, order each rank to cross few
// edges, place the nodes so edges run straight, then route the edges.
// Numbers in, numbers out: no DOM, and the same graph gives the same
// layout every time.
//
// Inside, positions are (r, o): `r` along the flow, `o` across it. Only
// the last step turns them into x and y for the direction asked for.
//
// Ranks are doubled: nodes stand on even ranks, and the odd ranks between
// hold only edge labels. A label then has a place of its own in the
// order, so it never lands on a node, and a rank without labels costs
// nothing.

import { reach } from "./shapes.js";

export const SPACING = {
  /** Between two nodes in a rank, and between two edges passing through one. */
  nodeSep: 28,
  edgeSep: 16,
  /** Between two ranks of nodes. */
  rankSep: 56,
  /** Inside a group frame, and the band its title takes. */
  groupPad: 16,
  groupTitle: 30,
  groupSep: 20,
  /** Around an edge label, on the edge. */
  labelPad: 5,
  /** How far a self-loop reaches out of its node. */
  loop: 26,
  /** Between edges that join the same two nodes. */
  parallel: 14,
  componentSep: 44,
};

/**
 * @param {{ direction: string, nodes: object[], edges: object[], groups: object[] }} graph
 *   nodes carry `w` and `h`; edges `labelW` and `labelH` (0 without a
 *   label); groups `titleW`
 * @returns {{ width: number, height: number, direction: string, nodes: object[], edges: object[], groups: object[] }}
 */
export function layout(graph, options = {}) {
  const cfg = { ...SPACING, ...(options.spacing ?? {}) };
  const dir = graph.direction ?? "TB";
  const horizontal = dir === "LR" || dir === "RL";
  const flipped = dir === "BT" || dir === "RL";
  const groups = new Map(graph.groups.map((g) => [g.id, g]));
  const topOf = (id) => {
    while (groups.get(id).parent !== null) id = groups.get(id).parent;
    return id;
  };

  // A frame with nothing in it still shows: an unseen node holds its place.
  const nodes = graph.nodes.map((n) => ({ ...n }));
  const filled = new Set();
  for (const n of nodes) for (let g = n.group; g !== null; g = groups.get(g).parent) filled.add(g);
  for (const g of graph.groups) {
    if (!filled.has(g.id)) {
      nodes.push({ id: `\u0000${g.id}`, group: g.id, w: 24, h: 12, shape: "rect", hidden: true });
      for (let p = g.id; p !== null; p = groups.get(p).parent) filled.add(p);
    }
  }

  // What is not connected is laid out apart and packed afterwards.
  const parent = new Map();
  const find = (a) => {
    while (parent.has(a) && parent.get(a) !== a) a = parent.get(a);
    return a;
  };
  const union = (a, b) => {
    for (const k of [a, b]) if (!parent.has(k)) parent.set(k, k);
    [a, b] = [find(a), find(b)];
    if (a !== b) parent.set(b, a);
  };
  for (const n of nodes) {
    union(`n${n.id}`, `n${n.id}`);
    if (n.group !== null) union(`n${n.id}`, `g${topOf(n.group)}`);
  }
  for (const e of graph.edges) union(`n${e.from}`, `n${e.to}`);
  const parts = new Map();
  for (const n of nodes) {
    const key = find(`n${n.id}`);
    if (!parts.has(key)) parts.set(key, { nodes: [], edges: [], groups: [] });
    parts.get(key).nodes.push(n);
  }
  for (const e of graph.edges) parts.get(find(`n${e.from}`)).edges.push(e);
  for (const g of graph.groups) parts.get(find(`g${topOf(g.id)}`))?.groups.push(g);

  const done = [...parts.values()].map((p) => layoutPart(p, { cfg, horizontal, flipped }));
  const placed = pack(done, horizontal, cfg.componentSep);

  const out = { width: placed.width, height: placed.height, direction: dir, nodes: [], edges: [], groups: [] };
  for (const part of done) {
    const [dx, dy] = [part.dx, part.dy];
    for (const n of part.nodes) if (!n.hidden) out.nodes.push({ ...n, x: n.x + dx, y: n.y + dy });
    for (const g of part.groups) out.groups.push({ ...g, x: g.x + dx, y: g.y + dy });
    for (const e of part.edges) {
      out.edges.push({
        ...e,
        segs: e.segs.map(([c, ...v]) => [c, ...v.map((p, i) => p + (i % 2 ? dy : dx))]),
        label: e.label ? { ...e.label, x: e.label.x + dx, y: e.label.y + dy } : null,
      });
    }
  }
  // Input order, so the drawing's DOM is stable under edits to the layout.
  const at = new Map(graph.nodes.map((n, i) => [n.id, i]));
  out.nodes.sort((a, b) => at.get(a.id) - at.get(b.id));
  return out;
}

/** Shelves: parts side by side across the flow, a new shelf when one is full. */
function pack(parts, horizontal, sep) {
  if (!parts.length) return { width: 0, height: 0 };
  const across = (p) => (horizontal ? p.height : p.width);
  const along = (p) => (horizontal ? p.width : p.height);
  const area = parts.reduce((s, p) => s + (p.width + sep) * (p.height + sep), 0);
  const want = horizontal ? Math.sqrt(area / 1.6) : Math.sqrt(area * 1.6);
  const limit = Math.max(want, ...parts.map(across));
  let [shelf, at, thick, total] = [0, 0, 0, 0];
  for (const p of parts) {
    if (at > 0 && at + across(p) > limit + 1e-6) {
      shelf += thick + sep;
      [at, thick] = [0, 0];
    }
    [p.dx, p.dy] = horizontal ? [shelf, at] : [at, shelf];
    at += across(p) + sep;
    thick = Math.max(thick, along(p));
    total = Math.max(total, at - sep);
  }
  const far = shelf + thick;
  return horizontal ? { width: far, height: total } : { width: total, height: far };
}

// ---- one connected part --------------------------------------------------------------

function layoutPart(part, { cfg, horizontal, flipped }) {
  const groups = new Map(part.groups.map((g) => [g.id, { ...g, kids: [] }]));
  for (const g of groups.values()) {
    g.path = [];
    for (let p = g.id; p !== null; p = groups.get(p).parent) g.path.unshift(p);
    if (g.parent !== null) groups.get(g.parent).kids.push(g);
  }
  const pathOf = (id) => (id === null ? [] : groups.get(id).path);

  // Leaves: everything that takes a place in a rank.
  const leaves = [];
  const leaf = (o) => {
    const l = { index: leaves.length, up: [], down: [], lo: 0, hi: 0, ra: 0, rank: 0, pos: 0, ...o };
    leaves.push(l);
    return l;
  };
  const byId = new Map();
  for (const n of part.nodes) {
    const across = horizontal ? n.h : n.w;
    byId.set(n.id, leaf({ kind: "node", node: n, path: pathOf(n.group), lo: across / 2, hi: across / 2, ra: horizontal ? n.w : n.h }));
  }

  // Self-loops take no part in the layering: they widen their node.
  const loops = new Map();
  const edges = [];
  for (const e of part.edges) {
    if (e.from === e.to) {
      const l = byId.get(e.from);
      const list = loops.get(e.from) ?? [];
      const labelAcross = e.labelW ? (horizontal ? e.labelH : e.labelW) + 6 : 0;
      list.push(e);
      loops.set(e.from, list);
      l.hi = Math.max(l.hi, (horizontal ? l.node.h : l.node.w) / 2 + cfg.loop + (list.length - 1) * 8 + labelAcross);
    } else {
      edges.push({ edge: e, u: byId.get(e.from), v: byId.get(e.to), len: 2 * (e.length ?? 1), reversed: false });
    }
  }

  breakCycles(leaves, edges);
  rank(leaves, edges, groups);
  const nodeCount = leaves.length;
  spans(leaves, groups);
  const within = (id, r) => groups.get(id).minRank <= r && r <= groups.get(id).maxRank;
  /** As much of a node's frames as reach rank `r`. */
  const reaching = (path, r) => {
    let k = 0;
    while (k < path.length && within(path[k], r)) k++;
    return path.slice(0, k);
  };

  // A label makes its rank thicker for everyone, so labels share ranks
  // where they can: an edge with a choice takes a rank that has one.
  const labelRanks = new Set();
  const labelled = (e) => e.edge.labelW > 0;
  for (const e of edges) if (labelled(e) && e.v.rank - e.u.rank === 2) labelRanks.add(e.u.rank + 1);
  for (const e of edges) {
    if (!labelled(e)) continue;
    const mid = (e.u.rank + e.v.rank) / 2;
    const odd = [];
    for (let r = e.u.rank + 1; r < e.v.rank; r += 2) odd.push(r);
    odd.sort((a, b) => Math.abs(a - mid) - Math.abs(b - mid) || a - b);
    e.labelRank = odd.find((r) => labelRanks.has(r)) ?? odd[0];
    labelRanks.add(e.labelRank);
  }

  // Dummies carry an edge through the ranks it passes; one holds the label.
  for (const e of edges) {
    e.chain = [e.u];
    for (let r = e.u.rank + 1; r < e.v.rank; r++) {
      const isLabel = r === e.labelRank;
      const half = isLabel ? (horizontal ? e.edge.labelH : e.edge.labelW) / 2 + cfg.labelPad : 0;
      // While an edge passes the ranks of a frame one of its ends is in,
      // it runs inside that frame, and leaves through its near side.
      const [a, b] = [reaching(e.u.path, r), reaching(e.v.path, r)];
      const path = a.length !== b.length ? (a.length > b.length ? a : b) : r - e.u.rank <= e.v.rank - r ? a : b;
      const d = leaf({
        kind: isLabel ? "label" : "dummy",
        rank: r,
        path,
        lo: half,
        hi: half,
        ra: isLabel ? (horizontal ? e.edge.labelW : e.edge.labelH) + 2 * cfg.labelPad : 0,
        edge: e,
      });
      e.chain.push(d);
    }
    e.chain.push(e.v);
    for (let i = 1; i < e.chain.length; i++) {
      e.chain[i - 1].down.push(e.chain[i]);
      e.chain[i].up.push(e.chain[i - 1]);
    }
  }

  // Each group spans the ranks of its nodes, and needs a place in every
  // one of them: without one, an outsider could settle inside its frame.
  const maxRank = Math.max(0, ...leaves.map((l) => l.rank));
  const present = new Set();
  for (const l of leaves) for (const id of l.path) present.add(`${id}\u0000${l.rank}`);
  for (const g of [...groups.values()].sort((a, b) => b.path.length - a.path.length)) {
    for (let r = g.minRank; r <= g.maxRank; r++) {
      if (present.has(`${g.id}\u0000${r}`)) continue;
      leaf({ kind: "hold", rank: r, path: g.path, group: g.id });
      for (const id of g.path) present.add(`${id}\u0000${r}`);
    }
  }

  const ranks = order(leaves, maxRank);
  const coords = place(leaves, ranks, groups, { cfg, horizontal });
  const bands = spread(leaves, ranks, groups, { cfg, horizontal, flipped });

  // ---- back to x and y ----
  const xy = (r, o) => {
    const rr = flipped ? -r : r;
    return horizontal ? [rr, o] : [o, rr];
  };
  const boxes = [];
  const outNodes = [];
  for (let i = 0; i < nodeCount; i++) {
    const l = leaves[i];
    l.r = bands.center[l.rank];
    l.o = coords.x[l.index];
    const [x, y] = xy(l.r, l.o);
    outNodes.push({ id: l.node.id, x, y, w: l.node.w, h: l.node.h, rank: l.rank / 2, order: l.pos, hidden: l.node.hidden });
    boxes.push([x - l.node.w / 2, y - l.node.h / 2, x + l.node.w / 2, y + l.node.h / 2]);
  }
  for (let i = nodeCount; i < leaves.length; i++) {
    leaves[i].r = bands.center[leaves[i].rank];
    leaves[i].o = coords.x[leaves[i].index];
  }

  const outGroups = [];
  for (const g of [...groups.values()].sort((a, b) => b.path.length - a.path.length)) {
    let [lo, hi] = [Infinity, -Infinity];
    for (const l of leaves) {
      if (l.kind === "hold" || l.path[g.path.length - 1] !== g.id || l.path.length !== g.path.length) continue;
      // An edge that runs inside the frame keeps a little air from its side.
      const pad = l.kind === "node" ? 0 : 6;
      lo = Math.min(lo, l.o - l.lo - pad);
      hi = Math.max(hi, l.o + l.hi + pad);
    }
    for (const k of g.kids) {
      lo = Math.min(lo, k.box.o0);
      hi = Math.max(hi, k.box.o1);
    }
    lo = Math.max(lo - coords.padStart(g), coords.x[coords.L(g)]);
    hi = Math.min(hi + cfg.groupPad, coords.x[coords.R(g)]);
    // Wide enough for its title, without leaving the room it was given.
    const lack = coords.minSize(g) - (hi - lo);
    if (lack > 0) {
      const right = Math.min(lack, Math.max(coords.x[coords.R(g)] - hi, 0));
      hi += right;
      lo -= lack - right;
    }
    g.box = { o0: lo, o1: hi, r0: bands.start[g.minRank] - g.startInset, r1: bands.end[g.maxRank] + g.endInset };
    const [x0, y0] = xy(g.box.r0, g.box.o0);
    const [x1, y1] = xy(g.box.r1, g.box.o1);
    const box = [Math.min(x0, x1), Math.min(y0, y1), Math.max(x0, x1), Math.max(y0, y1)];
    boxes.push(box);
    outGroups.push({ id: g.id, label: g.label, parent: g.parent, x: box[0], y: box[1], w: box[2] - box[0], h: box[3] - box[1], depth: g.path.length - 1 });
  }
  outGroups.reverse();

  const outEdges = [];
  const ports = portsOf(edges, { cfg, horizontal });
  for (const e of edges) {
    const routed = route(e, ports.get(e), bands, { horizontal, flipped });
    let segs = routed.segs.map(([c, ...v]) => {
      const out = [c];
      for (let i = 0; i < v.length; i += 2) out.push(...xy(v[i], v[i + 1]));
      return out;
    });
    if (e.reversed) segs = reverseSegs(segs);
    let label = null;
    if (routed.label) {
      const [x, y] = xy(routed.label.r, routed.label.o);
      label = { x, y, w: e.edge.labelW, h: e.edge.labelH };
      boxes.push([x - label.w / 2, y - label.h / 2, x + label.w / 2, y + label.h / 2]);
    }
    outEdges.push({ id: e.edge.id, from: e.edge.from, to: e.edge.to, segs, label, reversed: e.reversed });
  }
  for (const [id, list] of loops) {
    const l = byId.get(id);
    list.forEach((edge, i) => {
      const half = (horizontal ? l.node.h : l.node.w) / 2;
      const out = cfg.loop + i * 8;
      const spread = 10 + i * 3;
      // Out of the node's far side across the flow, and back into it.
      const side = (dr) => l.o + reach(l.node.shape, l.node.w, l.node.h, horizontal ? "y" : "x", dr, 1);
      const far = l.o + half + out / 0.75;
      const pts = [[l.r - spread, side(spread)], [l.r - spread * 1.9, far], [l.r + spread * 1.9, far], [l.r + spread, side(spread)]];
      const p = pts.map(([r, o]) => xy(r, o));
      const segs = [["M", ...p[0]], ["C", ...p[1], ...p[2], ...p[3]]];
      let label = null;
      if (edge.labelW) {
        const across = horizontal ? edge.labelH : edge.labelW;
        const [x, y] = xy(l.r, l.o + half + out + 5 + across / 2);
        label = { x, y, w: edge.labelW, h: edge.labelH };
        boxes.push([x - label.w / 2, y - label.h / 2, x + label.w / 2, y + label.h / 2]);
      }
      const [fx, fy] = xy(l.r, l.o + half + out);
      boxes.push([fx - 1, fy - 1, fx + 1, fy + 1]);
      outEdges.push({ id: edge.id, from: edge.from, to: edge.to, segs, label, reversed: false, loop: true });
    });
  }
  for (const e of outEdges) {
    for (const [, ...v] of e.segs) for (let i = 0; i < v.length; i += 2) boxes.push([v[i] - 1, v[i + 1] - 1, v[i] + 1, v[i + 1] + 1]);
  }

  // Everything starts at (0, 0).
  const minX = Math.min(...boxes.map((b) => b[0]));
  const minY = Math.min(...boxes.map((b) => b[1]));
  const width = Math.max(...boxes.map((b) => b[2])) - minX;
  const height = Math.max(...boxes.map((b) => b[3])) - minY;
  for (const n of outNodes) [n.x, n.y] = [n.x - minX, n.y - minY];
  for (const g of outGroups) [g.x, g.y] = [g.x - minX, g.y - minY];
  for (const e of outEdges) {
    e.segs = e.segs.map(([c, ...v]) => [c, ...v.map((p, i) => p - (i % 2 ? minY : minX))]);
    if (e.label) [e.label.x, e.label.y] = [e.label.x - minX, e.label.y - minY];
  }
  // Edges in the order they were written.
  const at = new Map(part.edges.map((e, i) => [e.id, i]));
  outEdges.sort((a, b) => at.get(a.id) - at.get(b.id));
  return { nodes: outNodes, edges: outEdges, groups: outGroups, width, height, dx: 0, dy: 0 };
}

/** The ranks each frame's nodes stand on, first to last. */
function spans(leaves, groups) {
  for (const g of groups.values()) [g.minRank, g.maxRank] = [Infinity, -Infinity];
  for (const l of leaves) {
    if (l.kind !== "node") continue;
    for (const id of l.path) {
      const g = groups.get(id);
      g.minRank = Math.min(g.minRank, l.rank);
      g.maxRank = Math.max(g.maxRank, l.rank);
    }
  }
}

/** The outermost frame that holds `a` and not `b`. */
function frameApart(a, b, groups) {
  let d = 0;
  while (d < a.path.length && d < b.path.length && a.path[d] === b.path[d]) d++;
  return d < a.path.length ? groups.get(a.path[d]) : null;
}

// ---- cycles and ranks ------------------------------------------------------------------

/** Turns around every edge that closes a cycle, found depth-first in the order written. */
function breakCycles(leaves, edges) {
  const out = new Map(leaves.map((l) => [l, []]));
  for (const e of edges) out.get(e.u).push(e);
  const state = new Map();
  for (const start of leaves) {
    if (state.has(start)) continue;
    // An explicit stack: a long chain must not overflow the call stack.
    const stack = [[start, 0]];
    state.set(start, 1);
    while (stack.length) {
      const top = stack[stack.length - 1];
      const list = out.get(top[0]);
      if (top[1] >= list.length) {
        state.set(top[0], 2);
        stack.pop();
        continue;
      }
      const e = list[top[1]++];
      const s = state.get(e.v);
      if (s === 1) e.reversed = true;
      else if (!s) {
        state.set(e.v, 1);
        stack.push([e.v, 0]);
      }
    }
  }
  for (const e of edges) if (e.reversed) [e.u, e.v] = [e.v, e.u];
}

/** Longest path from the sources, then each node pulled toward the side it has more edges on. */
function rank(leaves, edges, groups) {
  const ins = new Map(leaves.map((l) => [l, []]));
  const outs = new Map(leaves.map((l) => [l, []]));
  for (const e of edges) {
    outs.get(e.u).push(e);
    ins.get(e.v).push(e);
  }
  const left = new Map(leaves.map((l) => [l, ins.get(l).length]));
  const queue = leaves.filter((l) => left.get(l) === 0);
  const topo = [];
  for (let i = 0; i < queue.length; i++) {
    const l = queue[i];
    topo.push(l);
    for (const e of outs.get(l)) {
      e.v.rank = Math.max(e.v.rank, l.rank + e.len);
      left.set(e.v, left.get(e.v) - 1);
      if (left.get(e.v) === 0) queue.push(e.v);
    }
  }
  for (let round = 0; round < 12; round++) {
    let moved = false;
    for (let i = topo.length - 1; i >= 0; i--) {
      const l = topo[i];
      const [a, b] = [ins.get(l), outs.get(l)];
      if (b.length > a.length) {
        // More edges leave than arrive: as late as they allow.
        const to = Math.min(...b.map((e) => e.v.rank - e.len));
        if (to > l.rank) [l.rank, moved] = [to, true];
      }
    }
    for (const l of topo) {
      const [a, b] = [ins.get(l), outs.get(l)];
      if (a.length > b.length && a.length) {
        const to = Math.max(...a.map((e) => e.u.rank + e.len));
        if (to < l.rank) [l.rank, moved] = [to, true];
      }
    }
    if (!moved) break;
  }
  // A node at the end of the flow whose edges come out of a frame stands
  // past that frame, so they leave through its far side, not across it.
  // The same for a node at the start whose edges go into one.
  for (let round = 0; round < 2 && groups.size; round++) {
    spans(leaves, groups);
    for (const l of leaves) {
      const [a, b] = [ins.get(l), outs.get(l)];
      if (a.length && !b.length) {
        const to = Math.max(...a.map((e) => (frameApart(e.u, l, groups)?.maxRank ?? e.u.rank) + e.len));
        l.rank = Math.max(l.rank, to);
      } else if (b.length && !a.length) {
        const to = Math.min(...b.map((e) => (frameApart(e.v, l, groups)?.minRank ?? e.v.rank) - e.len));
        l.rank = Math.min(l.rank, to);
      }
    }
  }
  const min = Math.min(...leaves.map((l) => l.rank));
  for (const l of leaves) l.rank -= min;
}

// ---- the order within each rank -----------------------------------------------------------

function order(leaves, maxRank) {
  const ranks = Array.from({ length: maxRank + 1 }, () => []);
  // A first order by walking the edges from the nodes in the order written.
  const seen = new Set();
  const visit = (start) => {
    const stack = [start];
    while (stack.length) {
      const l = stack.pop();
      if (seen.has(l)) continue;
      seen.add(l);
      ranks[l.rank].push(l);
      for (let i = l.down.length - 1; i >= 0; i--) stack.push(l.down[i]);
    }
  };
  for (const l of leaves) if (!l.up.length) visit(l);
  for (const l of leaves) visit(l);

  const index = (r) => ranks[r].forEach((l, i) => (l.pos = i));
  const groupAt = (r) => {
    const at = new Map();
    for (const l of ranks[r]) for (const id of l.path) if (!at.has(id)) at.set(id, l.pos);
    return at;
  };
  /** Mean position of a leaf's neighbors in rank `ref`; a hold follows its group. */
  const keyOf = (l, ref, side) => {
    let list = l[side];
    if (l.kind === "hold") list = ranks[ref]?.filter((o) => o.path[l.path.length - 1] === l.group) ?? [];
    if (!list.length) return undefined;
    return list.reduce((s, o) => s + o.pos, 0) / list.length;
  };

  /** Sorts rank `r` by `key`, keeping every group's leaves together, and groups in the order they have in rank `ref`. */
  const arrange = (r, key, ref) => {
    const refAt = ref === null ? new Map() : groupAt(ref);
    const level = (items, depth) => {
      const entries = [];
      const byGroup = new Map();
      items.forEach((l, i) => {
        const id = l.path[depth];
        if (id === undefined) entries.push({ first: i, leaves: [l], group: null });
        else if (byGroup.has(id)) byGroup.get(id).leaves.push(l);
        else {
          const entry = { first: i, leaves: [l], group: id };
          byGroup.set(id, entry);
          entries.push(entry);
        }
      });
      for (const e of entries) {
        if (e.group !== null) e.leaves = level(e.leaves, depth + 1);
        const keys = e.leaves.map((l) => key.get(l)).filter((k) => k !== undefined);
        e.key = keys.length ? keys.reduce((s, k) => s + k, 0) / keys.length : undefined;
      }
      // Those without a key keep their slot; the rest sort among theirs.
      const refill = (pick, compare) => {
        const slots = [];
        entries.forEach((e, i) => pick(e) && slots.push(i));
        const sorted = slots.map((i) => entries[i]).sort(compare);
        slots.forEach((slot, i) => (entries[slot] = sorted[i]));
      };
      refill((e) => e.key !== undefined, (a, b) => a.key - b.key || a.first - b.first);
      refill((e) => e.group !== null && refAt.has(e.group), (a, b) => refAt.get(a.group) - refAt.get(b.group));
      return entries.flatMap((e) => e.leaves);
    };
    ranks[r] = level(ranks[r], 0);
    index(r);
  };

  const crossings = () => {
    let total = 0;
    for (let r = 0; r < maxRank; r++) total += crossingsBetween(ranks[r]);
    return total;
  };

  for (let r = 0; r <= maxRank; r++) {
    index(r);
    arrange(r, new Map(), r > 0 ? r - 1 : null);
  }
  const sweep = (down) => {
    for (let i = 1; i <= maxRank; i++) {
      const r = down ? i : maxRank - i;
      const ref = down ? r - 1 : r + 1;
      const key = new Map();
      for (const l of ranks[r]) key.set(l, keyOf(l, ref, down ? "up" : "down"));
      arrange(r, key, ref);
    }
  };
  sweep(true);
  let best = { n: crossings(), ranks: ranks.map((row) => [...row]) };
  for (let i = 0, stale = 0; i < 24 && stale < 4 && best.n > 0; i++) {
    sweep(i % 2 === 1);
    const n = crossings();
    if (n < best.n) {
      best = { n, ranks: ranks.map((row) => [...row]) };
      stale = 0;
    } else stale++;
  }
  best.ranks.forEach((row, r) => {
    ranks[r] = row;
    index(r);
  });

  // Swap neighbors that sit in the same frame while that removes crossings.
  for (let pass = 0, improved = true; improved && pass < 8 && best.n > 0; pass++) {
    improved = false;
    for (let r = 0; r <= maxRank; r++) {
      const row = ranks[r];
      for (let i = 0; i + 1 < row.length; i++) {
        const [a, b] = [row[i], row[i + 1]];
        if (a.path.length !== b.path.length || a.path[a.path.length - 1] !== b.path[b.path.length - 1]) continue;
        if (crossingsOf(b, a) < crossingsOf(a, b)) {
          [row[i], row[i + 1], a.pos, b.pos] = [b, a, i + 1, i];
          improved = true;
        }
      }
    }
  }
  return ranks;
}

/** Edge crossings between a rank and the one below it. */
function crossingsBetween(row) {
  const ends = [];
  let size = 0;
  for (const l of row) {
    const down = l.down.map((d) => d.pos).sort((a, b) => a - b);
    for (const p of down) {
      ends.push(p);
      size = Math.max(size, p + 1);
    }
  }
  // Inversions in the lower ends, counted with a Fenwick tree.
  const tree = new Array(size + 1).fill(0);
  let n = 0;
  for (let i = ends.length - 1; i >= 0; i--) {
    for (let k = ends[i]; k > 0; k -= k & -k) n += tree[k];
    for (let k = ends[i] + 1; k <= size; k += k & -k) tree[k]++;
  }
  return n;
}

/** Crossings among the edges of two leaves of one rank, with `a` before `b`. */
function crossingsOf(a, b) {
  let n = 0;
  for (const side of ["up", "down"]) {
    for (const x of a[side]) for (const y of b[side]) if (x.pos > y.pos) n++;
  }
  return n;
}

// ---- positions across the flow ----------------------------------------------------------------

/**
 * Brandes and Köpf's placement, under one more rule: frames. Leaves and
 * the two sides of every frame are the vertices of a constraint graph
 * ("b is at least d after a"). Leaves joined by an edge are aligned into
 * blocks when that breaks no constraint, the blocks are packed four ways
 * (from above or below, to the start or the end) and each vertex takes
 * the middle of its four places.
 */
function place(leaves, ranks, groups, { cfg, horizontal }) {
  const n = leaves.length;
  const list = [...groups.values()];
  list.forEach((g, i) => (g.vertex = n + 2 * i));
  const L = (g) => g.vertex;
  const R = (g) => g.vertex + 1;
  const total = n + 2 * list.length;
  // Across a left-to-right flow the title sits at the start of this axis.
  const padStart = (g) => (horizontal && g.label ? cfg.groupTitle : cfg.groupPad);
  const minSize = (g) => (horizontal ? 0 : (g.titleW ?? 0) + 2 * cfg.groupPad);

  const out = Array.from({ length: total }, () => []);
  const key = new Map();
  const need = (a, b, d) => {
    const k = a * total + b;
    const had = key.get(k);
    if (had) had.d = Math.max(had.d, d);
    else {
      const c = { a, b, d };
      key.set(k, c);
      out[a].push(c);
    }
  };
  for (const g of list) {
    need(L(g), R(g), Math.max(minSize(g), padStart(g) + cfg.groupPad));
    if (g.parent !== null) {
      const p = groups.get(g.parent);
      need(L(p), L(g), padStart(p));
      need(R(g), R(p), cfg.groupPad);
    }
  }
  for (const l of leaves) {
    if (!l.path.length) continue;
    const g = groups.get(l.path[l.path.length - 1]);
    need(L(g), l.index, padStart(g) + l.lo);
    need(l.index, R(g), l.hi + cfg.groupPad);
  }
  const sep = (a, b) => {
    if (a.kind === "node" && b.kind === "node") return cfg.nodeSep;
    if (a.kind === "hold" || b.kind === "hold") return 4;
    if (a.kind === "node" || b.kind === "node") return (cfg.nodeSep + cfg.edgeSep) / 2;
    return cfg.edgeSep;
  };
  for (const row of ranks) {
    for (let i = 0; i + 1 < row.length; i++) {
      const [p, q] = [row[i], row[i + 1]];
      let d = 0;
      while (d < p.path.length && d < q.path.length && p.path[d] === q.path[d]) d++;
      const a = d < p.path.length ? groups.get(p.path[d]) : null;
      const b = d < q.path.length ? groups.get(q.path[d]) : null;
      if (!a && !b) need(p.index, q.index, p.hi + sep(p, q) + q.lo);
      else need(a ? R(a) : p.index, b ? L(b) : q.index, (a ? 0 : p.hi) + cfg.groupSep + (b ? 0 : q.lo));
    }
  }

  const inner = (a, b) => a.kind !== "node" && b.kind !== "node" && a.kind !== "hold" && b.kind !== "hold";
  const innerAt = ranks.map((row) => {
    const segs = [];
    for (const l of row) for (const d of l.down) if (inner(l, d)) segs.push([l.pos, d.pos]);
    return segs;
  });

  /** How many ranks the edge between two neighbors crosses: short edges are the main flow. */
  const reachOf = (a, b) => {
    const e = a.edge ?? b.edge;
    return e ? e.v.rank - e.u.rank : 0;
  };
  const one = (down, start) => {
    // Union-find over the vertices; a block is a set.
    const root = Array.from({ length: total }, (_, i) => i);
    const members = Array.from({ length: total }, (_, i) => [i]);
    const find = (v) => {
      // Halving the path as it is walked keeps long blocks cheap to look up.
      while (root[v] !== v) v = root[v] = root[root[v]];
      return v;
    };
    /** Whether block `to` must come after block `from`. */
    const seen = new Int32Array(total);
    let search = 0;
    const after = (from, to) => {
      search++;
      seen[from] = search;
      const stack = [from];
      while (stack.length) {
        for (const v of members[stack.pop()]) {
          for (const c of out[v]) {
            const b = find(c.b);
            if (b === to) return true;
            if (seen[b] !== search) {
              seen[b] = search;
              stack.push(b);
            }
          }
        }
      }
      return false;
    };
    const taken = new Set();
    for (let i = 1; i < ranks.length; i++) {
      const r = down ? i : ranks.length - 1 - i;
      const row = start ? ranks[r] : [...ranks[r]].reverse();
      const segs = innerAt[down ? r - 1 : r];
      let last = start ? -Infinity : Infinity;
      for (const v of row) {
        const near = [...new Set(down ? v.up : v.down)].sort((a, b) => a.pos - b.pos);
        if (!near.length) continue;
        const mid = (near.length - 1) / 2;
        let picks = start ? [Math.floor(mid), Math.ceil(mid)] : [Math.ceil(mid), Math.floor(mid)];
        picks = [...new Set(picks)].map((m) => near[m]).sort((a, b) => reachOf(a, v) - reachOf(b, v));
        for (const u of picks) {
          if (taken.has(u) || (start ? u.pos <= last : u.pos >= last)) continue;
          // A long edge does not take the place in line of a shorter one:
          // the short edges are the main flow, and that stays straight.
          const mine = reachOf(u, v);
          if ((down ? u.down : u.up).some((w) => reachOf(u, w) < mine)) continue;
          // An edge of one rank gives way to a long edge it would cross.
          const [above, below] = down ? [u, v] : [v, u];
          if (!inner(u, v) && segs.some(([a, b]) => (a - above.pos) * (b - below.pos) < 0)) continue;
          const [bu, bv] = [find(u.index), find(v.index)];
          // Without frames the rules above already keep blocks in order,
          // and the search for a broken constraint is the slow part.
          if (bu === bv || (list.length && (after(bu, bv) || after(bv, bu)))) continue;
          root[bv] = bu;
          members[bu].push(...members[bv]);
          taken.add(u);
          last = u.pos;
          break;
        }
      }
    }
    // Pack the blocks: each as near the start (or the end) as the constraints allow.
    const blocks = [...new Set(root.map((_, i) => find(i)))];
    const edgesOf = new Map(blocks.map((b) => [b, []]));
    const waits = new Map(blocks.map((b) => [b, 0]));
    for (const cs of out) {
      for (const c of cs) {
        const [a, b] = [find(c.a), find(c.b)];
        if (a === b) continue;
        edgesOf.get(start ? a : b).push({ to: start ? b : a, d: c.d });
        waits.set(start ? b : a, waits.get(start ? b : a) + 1);
      }
    }
    const x = new Map(blocks.map((b) => [b, 0]));
    const queue = blocks.filter((b) => waits.get(b) === 0);
    for (let i = 0; i < queue.length; i++) {
      const b = queue[i];
      for (const e of edgesOf.get(b)) {
        x.set(e.to, start ? Math.max(x.get(e.to), x.get(b) + e.d) : Math.min(x.get(e.to), x.get(b) - e.d));
        waits.set(e.to, waits.get(e.to) - 1);
        if (waits.get(e.to) === 0) queue.push(e.to);
      }
    }
    return Array.from({ length: total }, (_, i) => x.get(find(i)));
  };

  const four = [one(true, true), one(true, false), one(false, true), one(false, false)];
  const span = (xs) => {
    let [lo, hi] = [Infinity, -Infinity];
    for (const l of leaves) {
      lo = Math.min(lo, xs[l.index] - l.lo);
      hi = Math.max(hi, xs[l.index] + l.hi);
    }
    return [lo, hi];
  };
  const spans = four.map(span);
  let narrow = 0;
  spans.forEach((s, i) => {
    if (s[1] - s[0] < spans[narrow][1] - spans[narrow][0] - 1e-9) narrow = i;
  });
  four.forEach((xs, i) => {
    // Layouts packed to the start share their start, the others their end.
    const shift = i % 2 === 0 ? spans[narrow][0] - spans[i][0] : spans[narrow][1] - spans[i][1];
    for (let v = 0; v < total; v++) xs[v] += shift;
  });
  const x = Array.from({ length: total }, (_, v) => {
    const s = four.map((xs) => xs[v]).sort((a, b) => a - b);
    return (s[1] + s[2]) / 2;
  });

  const into = Array.from({ length: total }, () => []);
  for (const cs of out) for (const c of cs) into[c.b].push(c);

  // The middle of four places is safe, not tight: a run of leaves that
  // came out straight may sit far from what it connects to. A run joined
  // to the rest on one side only (the end of a branch, a long edge on its
  // way out) moves, as one piece, toward that side as far as it may go.
  // A run held from both sides is already where the four places agreed.
  const run = Array.from({ length: n }, (_, i) => i);
  const top = (v) => {
    while (run[v] !== v) v = run[v];
    return v;
  };
  for (const l of leaves) {
    for (const d of l.down) if (Math.abs(x[d.index] - x[l.index]) < 0.5) run[top(d.index)] = top(l.index);
  }
  const runs = new Map();
  for (const l of leaves) {
    const t = top(l.index);
    if (!runs.has(t)) runs.set(t, []);
    runs.get(t).push(l);
  }
  const deepFirst = [...list].sort((a, b) => b.path.length - a.path.length);
  for (let sweep = 0; sweep < 4; sweep++) {
    // Frames first close in on what they hold, innermost first, so what
    // stands beside a frame can come nearer.
    for (const g of deepFirst) {
      const lo = Math.min(...out[L(g)].filter((c) => c.b !== R(g)).map((c) => x[c.b] - c.d));
      const hi = Math.max(...into[R(g)].filter((c) => c.a !== L(g)).map((c) => x[c.a] + c.d));
      if (!Number.isFinite(lo) || !Number.isFinite(hi)) continue;
      // A frame its title keeps wide gives up no more than it has to.
      const least = out[L(g)].find((c) => c.b === R(g)).d;
      x[R(g)] = Math.min(Math.max(hi, lo + least), x[R(g)]);
      x[L(g)] = Math.min(lo, x[R(g)] - least);
    }
    const order = sweep % 2 ? [...runs.values()].reverse() : [...runs.values()];
    for (const members of order) {
      const t = top(members[0].index);
      let [sum, count, lo, hi] = [0, 0, -Infinity, Infinity];
      const sides = new Set();
      for (const l of members) {
        for (const side of ["up", "down"]) {
          for (const o of l[side]) {
            if (top(o.index) === t) continue;
            sum += x[o.index] - x[l.index];
            count++;
            sides.add(side);
          }
        }
        for (const c of into[l.index]) if (c.a >= n || top(c.a) !== t) lo = Math.max(lo, x[c.a] + c.d - x[l.index]);
        for (const c of out[l.index]) if (c.b >= n || top(c.b) !== t) hi = Math.min(hi, x[c.b] - c.d - x[l.index]);
      }
      if (sides.size !== 1) continue;
      const shift = Math.min(Math.max(sum / count, Math.min(lo, 0)), Math.max(hi, 0));
      if (Math.abs(shift) < 0.5) continue;
      for (const l of members) x[l.index] += shift;
    }
  }

  // And a leaf a few pixels off straight goes onto its neighbor when
  // nothing is in the way.
  const fits = (v, at) => out[v].every((c) => x[c.b] >= at + c.d - 1e-6) && into[v].every((c) => at >= x[c.a] + c.d - 1e-6);
  for (let pass = 0; pass < 2; pass++) {
    for (const l of leaves) {
      const near = [...l.up, ...l.down];
      if (!near.length || near.some((o) => Math.abs(x[o.index] - x[l.index]) < 0.5)) continue;
      near.sort((a, b) => Math.abs(x[a.index] - x[l.index]) - Math.abs(x[b.index] - x[l.index]));
      const to = x[near[0].index];
      if (Math.abs(to - x[l.index]) <= 10 && fits(l.index, to)) x[l.index] = to;
    }
  }
  return { x, L, R, padStart, minSize };
}

// ---- positions along the flow -------------------------------------------------------------------

/** Where each rank's band starts and ends, with room for the frames that begin and end there. */
function spread(leaves, ranks, groups, { cfg, horizontal, flipped }) {
  const thick = ranks.map((row) => Math.max(0, ...row.map((l) => l.ra)));
  const list = [...groups.values()].sort((a, b) => b.path.length - a.path.length);
  // In a top-down flow the title is at the frame's top; bottom-up turns the axis over.
  for (const g of list) {
    const titled = !horizontal && g.label;
    g.ownStart = titled && !flipped ? cfg.groupTitle : cfg.groupPad;
    g.ownEnd = titled && flipped ? cfg.groupTitle : cfg.groupPad;
  }
  let bands;
  for (let round = 0; round < 3; round++) {
    for (const g of list) {
      g.startInset = g.ownStart + Math.max(0, ...g.kids.filter((k) => k.minRank === g.minRank).map((k) => k.startInset));
      g.endInset = g.ownEnd + Math.max(0, ...g.kids.filter((k) => k.maxRank === g.maxRank).map((k) => k.endInset));
    }
    const starts = ranks.map(() => 0);
    const ends = ranks.map(() => 0);
    for (const g of list) {
      starts[g.minRank] = Math.max(starts[g.minRank], g.startInset);
      ends[g.maxRank] = Math.max(ends[g.maxRank], g.endInset);
    }
    bands = { start: [], end: [], center: [] };
    let at = 0;
    ranks.forEach((_, r) => {
      if (r > 0) {
        const frames = ends[r - 1] + starts[r];
        at += Math.max(cfg.rankSep / 2, frames + (ends[r - 1] && starts[r] ? cfg.groupSep : frames ? 12 : 0));
      }
      bands.start[r] = at;
      bands.center[r] = at + thick[r] / 2;
      at += thick[r];
      bands.end[r] = at;
    });
    if (!horizontal) break;
    // A frame along the flow must be as long as its title.
    let grew = false;
    for (const g of list) {
      const length = bands.end[g.maxRank] + g.endInset - (bands.start[g.minRank] - g.startInset);
      const lack = (g.titleW ?? 0) + 2 * cfg.groupPad - length;
      if (lack > 0.5) {
        g.ownStart += lack / 2;
        g.ownEnd += lack / 2;
        grew = true;
      }
    }
    if (!grew) break;
  }
  return bands;
}

// ---- edges ------------------------------------------------------------------------------------------

/**
 * Where each edge leaves and meets its nodes, as an offset from the middle
 * of the side. Most edges use the middle, so a fan opens from one point
 * and a chain is one straight line. Two things move aside: edges that
 * join the same two nodes the same way, and an edge that was turned
 * around to break a cycle, where it would share its point with the flow.
 */
function portsOf(edges, { cfg, horizontal }) {
  const room = (l) => Math.max(reach(l.node.shape, l.node.w, l.node.h, horizontal ? "y" : "x", 0, 1) - 10, 0);
  const sets = new Map();
  const leaving = new Map();
  const arriving = new Map();
  const count = (map, l) => map.set(l, (map.get(l) ?? 0) + 1);
  for (const e of edges) {
    const key = `${e.u.index}:${e.v.index}:${e.reversed}`;
    if (!sets.has(key)) sets.set(key, []);
    sets.get(key).push(e);
    if (!e.reversed) {
      count(leaving, e.u);
      count(arriving, e.v);
    }
  }
  const out = new Map();
  for (const set of sets.values()) {
    set.sort((a, b) => a.chain[1].pos - b.chain[1].pos);
    set.forEach((e, i) => {
      const lane = (i - (set.length - 1) / 2) * cfg.parallel;
      const aside = (l, others, next) => (e.reversed && others.get(l) ? (next.o < l.o ? -1 : 1) * cfg.parallel : 0);
      const clamp = (v, l) => Math.sign(v) * Math.min(Math.abs(v), room(l));
      out.set(e, {
        u: clamp(lane + aside(e.u, leaving, e.chain[1]), e.u),
        v: clamp(lane + aside(e.v, arriving, e.chain[e.chain.length - 2]), e.v),
      });
    });
  }
  return out;
}

/**
 * An edge's path in (r, o): straight through every band it passes, and a
 * curve across each gap between bands.
 */
function route(e, port, bands, { horizontal, flipped }) {
  const axis = horizontal ? "x" : "y";
  const [u, v] = [e.u, e.v];
  // The side of each node the path leaves and arrives by. A flipped
  // direction mirrors the picture, and the node's shape with it.
  const side = flipped ? -1 : 1;
  const from = [u.r + reach(u.node.shape, u.node.w, u.node.h, axis, port.u, side), u.o + port.u];
  const to = [v.r - reach(v.node.shape, v.node.w, v.node.h, axis, port.v, -side), v.o + port.v];
  const segs = [["M", ...from]];
  let at = from;
  const line = (r, o) => {
    if (Math.abs(r - at[0]) < 1e-6 && Math.abs(o - at[1]) < 1e-6) return;
    segs.push(["L", r, o]);
    at = [r, o];
  };
  const curve = (r, o) => {
    if (Math.abs(o - at[1]) < 0.5) return line(r, o);
    const mid = (at[0] + r) / 2;
    segs.push(["C", mid, at[1], mid, o, r, o]);
    at = [r, o];
  };
  let label = null;
  // A short straight piece at each end, so heads sit square on the node.
  const stub = Math.min(8, (bands.start[u.rank + 1] - bands.end[u.rank]) / 2);
  line(Math.max(bands.end[u.rank], from[0]) + stub * 0.5, from[1]);
  for (let i = 1; i < e.chain.length - 1; i++) {
    const d = e.chain[i];
    if (d.kind === "label") label = { r: d.r, o: d.o };
    const [a, b] = [bands.start[d.rank], bands.end[d.rank]];
    // A band of no height is open space: the curve passes it freely.
    if (b - a < 1e-6 && d.kind !== "label") continue;
    curve(a, d.o);
    line(b, d.o);
  }
  curve(Math.min(bands.start[v.rank], to[0]) - stub, to[1]);
  line(to[0], to[1]);
  return { segs, label };
}

/** The same path, walked from its other end. */
function reverseSegs(segs) {
  const pts = [];
  for (const [c, ...v] of segs) pts.push({ c, v });
  const out = [];
  const end = (s) => [s.v[s.v.length - 2], s.v[s.v.length - 1]];
  out.push(["M", ...end(pts[pts.length - 1])]);
  for (let i = pts.length - 1; i > 0; i--) {
    const before = end(pts[i - 1]);
    if (pts[i].c === "C") out.push(["C", pts[i].v[2], pts[i].v[3], pts[i].v[0], pts[i].v[1], ...before]);
    else out.push(["L", ...before]);
  }
  return out;
}

// ---- reading a path ---------------------------------------------------------------------------------

/** A path as points, curves cut into `steps` pieces each. */
export function flattenSegs(segs, steps = 12) {
  const out = [];
  let at = [0, 0];
  for (const [c, ...v] of segs) {
    if (c === "C") {
      for (let i = 1; i <= steps; i++) {
        const t = i / steps;
        const m = 1 - t;
        out.push([
          m * m * m * at[0] + 3 * m * m * t * v[0] + 3 * m * t * t * v[2] + t * t * t * v[4],
          m * m * m * at[1] + 3 * m * m * t * v[1] + 3 * m * t * t * v[3] + t * t * t * v[5],
        ]);
      }
      at = [v[4], v[5]];
    } else {
      out.push([v[0], v[1]]);
      at = [v[0], v[1]];
    }
  }
  return out;
}

/** The direction a path leaves its first point in (`end` false) or arrives at its last (`end` true), as a unit vector. */
export function tangent(segs, end) {
  const pts = [];
  for (const [c, ...v] of segs) {
    if (c === "C") pts.push([v[0], v[1]], [v[2], v[3]], [v[4], v[5]]);
    else pts.push([v[0], v[1]]);
  }
  const pick = end ? pts.slice().reverse() : pts;
  const [a] = pick;
  for (const b of pick.slice(1)) {
    const d = [a[0] - b[0], a[1] - b[1]];
    const len = Math.hypot(d[0], d[1]);
    if (len > 1e-6) return end ? [d[0] / len, d[1] / len] : [-d[0] / len, -d[1] / len];
  }
  return [0, 1];
}
