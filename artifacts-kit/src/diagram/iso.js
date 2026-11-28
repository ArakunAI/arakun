// SPDX-License-Identifier: AGPL-3.0-only
// The isometric rendering: the same layout, handed to the scene module as
// shapes. Nodes stand as low slabs on the plane the flat drawing lies in,
// frames are plates under them and edges are lines on the ground. Nothing
// is laid out again, so the two renderings always agree.

import { cylinder, line, plate, slab, text, top } from "../scene/shapes.js";
import { flattenSegs, tangent } from "./layout.js";
import { plain } from "./text.js";

const HEIGHT = 12;
const TEXT = 10;
const SMALL = 8;

function body(node, p) {
  const [x, y] = [p.x - p.w / 2, p.y - p.h / 2];
  switch (node.shape) {
    case "database":
      return cylinder([p.x, p.y, 0], Math.min(p.w, p.h) / 2, HEIGHT * 1.6);
    case "circle":
      return cylinder([p.x, p.y, 0], p.w / 2, HEIGHT);
    case "stadium":
      return slab([x, y, 0], [p.w, p.h, HEIGHT], Math.min(p.w, p.h) / 2);
    case "round":
      return slab([x, y, 0], [p.w, p.h, HEIGHT], 12);
    case "diamond":
    case "hexagon":
      return slab([x, y, 0], [p.w, p.h, HEIGHT], 3);
    default:
      return slab([x, y, 0], [p.w, p.h, HEIGHT], 6);
  }
}

/**
 * The frame function of the diagram's scene.
 * @param {object} graph the sized graph
 * @param {object} laid its layout
 * @param {{ steps: { nodes: Set<string>, edges: Set<string> }[], flow: boolean }} o
 */
export function isoFrame(graph, laid, { steps, flow }) {
  const nodeOf = new Map(graph.nodes.map((n) => [n.id, n]));
  const edgeOf = new Map(graph.edges.map((e) => [e.id, e]));
  const groupOf = new Map(graph.groups.map((g) => [g.id, g]));
  const paths = laid.edges.map((e) => {
    const src = edgeOf.get(e.id);
    const pts = flattenSegs(e.segs, 10).map(([x, y]) => [x, y, 0]);
    const heads = [];
    for (const [kind, end] of [[src.head, true], [src.tail, false]]) {
      if (kind === "none") continue;
      const dir = tangent(e.segs, end);
      const [dx, dy] = end ? dir : [-dir[0], -dir[1]];
      const tip = end ? pts[pts.length - 1] : pts[0];
      const base = [tip[0] - dx * 8, tip[1] - dy * 8];
      // An open chevron: the scene draws lines, not filled triangles.
      heads.push([[base[0] - dy * 4.5, base[1] + dx * 4.5, 0], tip, [base[0] + dy * 4.5, base[1] - dx * 4.5, 0]]);
    }
    return { id: e.id, src, pts, heads, label: e.label };
  });
  const before = steps.map((_, i) => {
    const past = { nodes: new Set(), edges: new Set() };
    for (let k = 0; k < i; k++) {
      for (const id of steps[k].nodes) past.nodes.add(id);
      for (const id of steps[k].edges) past.edges.add(id);
    }
    return past;
  });
  const m = 28;

  return ({ t, tau }) => {
    const i = steps.length ? Math.min(Math.floor(t * steps.length), steps.length - 1) : null;
    const out = [];
    out.push(plate(top(0), [-m, -m, laid.width + m, laid.height + m], 18).fill("top").ink("mute"));
    for (const g of laid.groups) {
      out.push(plate(top(0), [g.x, g.y, g.x + g.w, g.y + g.h], 10).fill("recess").ink("mute"));
      const title = groupOf.get(g.id).title;
      if (title) out.push(text([g.x + 10, g.y + 10, 0], title, SMALL, 0).ink("mute"));
    }
    for (const e of paths) {
      const lit = i !== null && steps[i].edges.has(e.id);
      const dim = i !== null && !lit && !before[i].edges.has(e.id);
      const look = (s) => s.ink(lit ? "accent" : "edge").alpha(dim ? 0.25 : 1);
      let path = look(line(e.pts));
      if (i === null ? flow : lit) path = path.flow(tau * 1.4);
      else if (e.src.style === "dashed") path = path.dashed();
      out.push(path);
      for (const head of e.heads) out.push(look(line(head)));
      if (e.label && e.src.label) {
        let words = text([e.label.x, e.label.y, 3], plain(e.src.label), SMALL, 0.5).alpha(dim ? 0.3 : 1);
        if (lit) words = words.accent();
        out.push(words);
      }
    }
    for (const p of laid.nodes) {
      const node = nodeOf.get(p.id);
      const lit = i !== null && steps[i].nodes.has(p.id);
      const dim = i !== null && !lit && !before[i].nodes.has(p.id);
      let shape = body(node, p);
      const h = shape.kind === "cylinder" ? shape.g.h : HEIGHT;
      if (lit || node.accent) shape = shape.accent();
      out.push(shape.alpha(dim ? 0.3 : 1));
      const lines = node.text.lines.map((runs) => runs.map((r) => r.text).join(" "));
      lines.forEach((s, k) => {
        const z = h + ((lines.length - 1) / 2 - k) * TEXT * 1.3;
        out.push(text([p.x, p.y, z], s, TEXT, 0.5).alpha(dim ? 0.35 : 1));
      });
    }
    return out;
  };
}
