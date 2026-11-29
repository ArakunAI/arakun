// SPDX-License-Identifier: AGPL-3.0-only
// The flat drawing: a laid-out graph as SVG. Everything is made with
// element APIs and `textContent`; the labels came from text nobody
// checked, so none of it is ever parsed as markup.

import { MONO, SANS } from "../fonts.js";
import { variables } from "../looks.js";
import { mix, parseHex, toHex } from "../palette.js";
import { tangent } from "./layout.js";
import { outline, textOffset } from "./shapes.js";
import { EDGE_FONT, GROUP_FONT, NODE_FONT, plain } from "./text.js";

const NS = "http://www.w3.org/2000/svg";
const HEAD = 9;
let serial = 0;

function el(tag, attrs = {}, ...children) {
  const node = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== null && v !== undefined) node.setAttribute(k, String(v));
  node.append(...children);
  return node;
}

const n = (v) => Math.round(v * 100) / 100;

/**
 * The colors of the drawing. Live, they are the look's CSS variables, so
 * the look switch restyles it; for a file they are written out.
 */
function tones(lookName) {
  if (!lookName) {
    const tint = (share) => `color-mix(in srgb, var(--accent) ${share}%, var(--ground))`;
    return {
      ink: "var(--ink)",
      ground: "var(--ground)",
      accent: "var(--accent)",
      mute: "var(--mute)",
      raised: "var(--raised)",
      faint: "var(--faint)",
      line: "var(--line)",
      edge: "color-mix(in srgb, var(--ink) 72%, var(--ground))",
      tint: tint(16),
      frame: (depth) => `color-mix(in srgb, var(--ink) ${frameShare(depth)}%, var(--ground))`,
    };
  }
  const v = variables(lookName);
  const [ink, ground, accent] = [parseHex(v["--ink"]), parseHex(v["--ground"]), parseHex(v["--accent"])];
  return {
    ink: v["--ink"],
    ground: v["--ground"],
    accent: v["--accent"],
    mute: v["--mute"],
    raised: v["--raised"],
    faint: v["--faint"],
    line: v["--line"],
    edge: toHex(mix(ink, ground, 0.72)),
    tint: toHex(mix(accent, ground, 0.16)),
    frame: (depth) => toHex(mix(ink, ground, frameShare(depth) / 100)),
  };
}

// `geometricPrecision`: without it the browser rounds each glyph's advance
// at the zoomed size, and a label drawn small can outgrow the node that
// was measured for it.
/** How much ink a frame's fill has: a frame inside a frame is a shade deeper. */
function frameShare(depth) {
  return Math.round((1 - 0.972 ** (depth + 1)) * 1000) / 10;
}

function css(t, { animate }) {
  const s = ".arakun-diagram";
  return `
${s}{font-family:${SANS};-webkit-font-smoothing:antialiased;text-rendering:geometricPrecision}
${s} text{font-size:${NODE_FONT.size}px;fill:${t.ink};text-anchor:middle;font-kerning:normal}
${s} .b{font-weight:500}
${s} .ad-shape{fill:${t.raised};stroke:${t.ink};stroke-width:1.25;stroke-linejoin:round}
${s} .ad-detail{fill:none;stroke:${t.ink};stroke-width:1.25}
${s} .ad-accent .ad-shape{fill:${t.tint};stroke:${t.accent}}
${s} .ad-accent .ad-detail{stroke:${t.accent}}
${s} .ad-line{fill:none;stroke:${t.edge};stroke-width:1.25;stroke-linecap:round;stroke-linejoin:round}
${s} .ad-thick .ad-line{stroke-width:2.75}
${s} .ad-dashed .ad-line{stroke-dasharray:1.5 5}
${s} .ad-head{fill:${t.edge};stroke:${t.edge};stroke-width:1.25;stroke-linejoin:round;stroke-linecap:round}
${s} .ad-head.open{fill:${t.ground}}
${s} .ad-edge text{font-size:${EDGE_FONT.size}px;fill:${t.ink}}
${s} .ad-back{fill:${t.ground};stroke:none}
${s} .ad-frame{stroke:${t.faint};stroke-width:1}
${s} .ad-title{font-family:${MONO};font-size:${GROUP_FONT.size}px;letter-spacing:${GROUP_FONT.spacing}px;fill:${t.mute};text-anchor:start;
  paint-order:stroke;stroke:${t.ground};stroke-width:5px;stroke-linejoin:round}
${s} .ad-caption{font-size:13px;fill:${t.ink};text-anchor:start}
${s} .ad-caption.n{font-family:${MONO};font-size:10px;letter-spacing:.8px;fill:${t.mute}}
${s} .is-dim{opacity:.32}
${s} .ad-label.is-dim{opacity:1}
${s} .ad-label.is-dim text{opacity:.32}
${s} .ad-node.is-lit .ad-shape{fill:${t.tint};stroke:${t.accent};stroke-width:1.75}
${s} .ad-node.is-lit .ad-detail{stroke:${t.accent}}
${s} .ad-edge.is-lit .ad-line{stroke:${t.accent};stroke-width:1.75}
${s} .ad-edge.is-lit.ad-thick .ad-line{stroke-width:2.75}
${s} .ad-edge.is-lit .ad-head{fill:${t.accent};stroke:${t.accent}}
${s} .ad-edge.is-lit .ad-head.open{fill:${t.ground}}
${
  animate
    ? `${s} .ad-node,${s} .ad-edge{transition:opacity .2s ease-out}
${s} .ad-shape,${s} .ad-line,${s} .ad-head{transition:stroke .2s ease-out,fill .2s ease-out}
${s} .ad-node{outline:none;cursor:default}
${s} .ad-node:focus-visible .ad-shape{stroke:${t.accent};stroke-width:2.5}
${s} .is-flow .ad-line{stroke-dasharray:5 6;animation:arakun-diagram-flow .66s linear infinite}
${s} .is-flow.ad-thick .ad-line{stroke-dasharray:7 7;animation-duration:.84s}
${s}.is-paused .ad-line{animation-play-state:paused}
@keyframes arakun-diagram-flow{to{stroke-dashoffset:-11}}
@keyframes arakun-diagram-flow-thick{to{stroke-dashoffset:-14}}
${s} .is-flow.ad-thick .ad-line{animation-name:arakun-diagram-flow-thick}
@media (prefers-reduced-motion:reduce){
${s} .ad-node,${s} .ad-edge,${s} .ad-shape,${s} .ad-line,${s} .ad-head{transition:none}
${s} .is-flow .ad-line{animation:none;stroke-dasharray:none}
${s} .is-flow.ad-dashed .ad-line{stroke-dasharray:1.5 5}
}`
    : ""
}`;
}

/** Lines of runs as one `<text>` centered on (x, y). */
function textBlock(set, font, x, y) {
  const text = el("text");
  const first = y - (set.lines.length * font.line) / 2 + font.line / 2 + font.size * 0.36;
  set.lines.forEach((runs, i) => {
    const line = el("tspan", { x: n(x), y: n(first + i * font.line) });
    if (runs.length === 1 && !runs[0].bold) line.textContent = runs[0].text;
    else {
      runs.forEach((r, k) => {
        const span = el("tspan", r.bold ? { class: "b" } : {});
        span.textContent = (k ? " " : "") + r.text;
        line.append(span);
      });
    }
    text.append(line);
  });
  return text;
}

function pathData(segs) {
  return segs.map(([c, ...v]) => c + v.map(n).join(" ")).join("");
}

/** The mark at one end of an edge, and how much of the line it takes. */
function endMark(kind, tip, dir) {
  const [dx, dy] = dir;
  const [px, py] = [-dy, dx];
  if (kind === "arrow") {
    const base = [tip[0] - dx * HEAD, tip[1] - dy * HEAD];
    const d = `M${n(tip[0])} ${n(tip[1])}L${n(base[0] + px * 4)} ${n(base[1] + py * 4)}L${n(base[0] - px * 4)} ${n(base[1] - py * 4)}Z`;
    return { node: el("path", { class: "ad-head", d }), cut: HEAD - 1 };
  }
  if (kind === "circle") {
    const r = 3.5;
    return { node: el("circle", { class: "ad-head open", cx: n(tip[0] - dx * r), cy: n(tip[1] - dy * r), r }), cut: r * 2 };
  }
  if (kind === "cross") {
    const c = [tip[0] - dx * 5, tip[1] - dy * 5];
    const arm = (sx, sy) =>
      `M${n(c[0] - (dx * sx + px * sy) * 4)} ${n(c[1] - (dy * sx + py * sy) * 4)}L${n(c[0] + (dx * sx + px * sy) * 4)} ${n(c[1] + (dy * sx + py * sy) * 4)}`;
    return { node: el("path", { class: "ad-head", d: arm(1, 1) + arm(1, -1) }), cut: 0 };
  }
  return null;
}

/** Moves an end of the path back by `cut`, so the line stops under its mark. */
function trim(segs, end, cut, dir) {
  if (!cut) return;
  const s = end ? segs[segs.length - 1] : segs[0];
  const k = end ? -cut : cut;
  s[s.length - 2] += dir[0] * k;
  s[s.length - 1] += dir[1] * k;
}

/**
 * Builds the drawing.
 * @param {object} graph the sized graph (`sizeGraph`)
 * @param {object} laid its layout
 * @param {object} o
 * @param {string|null} [o.look] a look's name to write the colors out (a file); `null` follows the page
 * @param {string} [o.title]
 * @param {string} [o.description]
 * @returns {{ svg: SVGSVGElement, view: SVGGElement, nodes: Map<string, SVGGElement>, edges: Map<string, SVGGElement>, style: SVGStyleElement }}
 */
export function buildSvg(graph, laid, { look = null, title = "", description = "" } = {}) {
  const id = `arakun-diagram-${++serial}`;
  const svg = el("svg", { class: "arakun-diagram", role: "group", "aria-labelledby": `${id}-t`, xmlns: NS });
  const t = el("title", { id: `${id}-t` });
  t.textContent = title || "Diagram";
  svg.append(t);
  if (description) {
    const d = el("desc", { id: `${id}-d` });
    d.textContent = description;
    svg.setAttribute("aria-describedby", `${id}-d`);
    svg.append(d);
  }
  const style = el("style");
  const tone = tones(look);
  style.textContent = css(tone, { animate: !look });
  svg.append(style);
  const view = el("g", { class: "ad-view" });
  svg.append(view);

  const nodeOf = new Map(graph.nodes.map((v) => [v.id, v]));
  const edgeOf = new Map(graph.edges.map((v) => [v.id, v]));
  const groupOf = new Map(graph.groups.map((v) => [v.id, v]));

  const frames = el("g", { class: "ad-groups" });
  // Titles go over the edges, each with a rim in the page's color: an
  // edge that enters a frame by its corner passes behind the words.
  const titles = el("g", { class: "ad-titles", "aria-hidden": "true" });
  for (const g of laid.groups) {
    const src = groupOf.get(g.id);
    const frame = el("g", { class: "ad-group", role: "img", "aria-label": `Group: ${plain(src.label) || g.id}` });
    const fill = tone.frame(g.depth);
    frame.append(el("rect", { class: "ad-frame", x: n(g.x), y: n(g.y), width: n(g.w), height: n(g.h), rx: 10, style: `fill:${fill}` }));
    if (src.title) {
      // The rim is the frame's own shade, so only a crossing edge shows it.
      const text = el("text", { class: "ad-title", x: n(g.x + 14), y: n(g.y + 19), style: `stroke:${fill}` });
      text.textContent = src.title;
      titles.append(text);
    }
    frames.append(frame);
  }

  /** The fill behind a label: the shade of the innermost frame it sits in. */
  const under = (p) => {
    let depth = -1;
    for (const g of laid.groups) {
      if (g.depth > depth && p.x > g.x && p.x < g.x + g.w && p.y > g.y && p.y < g.y + g.h) depth = g.depth;
    }
    return depth < 0 ? null : `fill:${tone.frame(depth)}`;
  };
  const edges = new Map();
  const lines = el("g", { class: "ad-edges" });
  const labels = el("g", { class: "ad-labels" });
  for (const e of laid.edges) {
    const src = edgeOf.get(e.id);
    const name =
      `Edge: ${plain(nodeOf.get(src.from).label)} to ${plain(nodeOf.get(src.to).label)}` +
      (src.label ? `, label: ${plain(src.label)}` : "");
    const g = el("g", { class: `ad-edge ad-${src.style}`, role: "img", "aria-label": name });
    const segs = e.segs.map((s) => [...s]);
    const marks = [];
    for (const [kind, end] of [[src.head, true], [src.tail, false]]) {
      const dir = tangent(e.segs, end);
      const last = end ? e.segs[e.segs.length - 1] : e.segs[0];
      const tip = [last[last.length - 2], last[last.length - 1]];
      const mark = endMark(kind, tip, end ? dir : [-dir[0], -dir[1]]);
      if (!mark) continue;
      trim(segs, end, mark.cut, dir);
      marks.push(mark.node);
    }
    g.append(el("path", { class: "ad-line", d: pathData(segs) }), ...marks);
    lines.append(g);
    edges.set(e.id, g);
    if (e.label && src.text) {
      // The label is the edge's too: it lights and dims with it. It is
      // drawn after every line, so no other edge runs over the words.
      const lg = el("g", { class: `ad-edge ad-label`, "aria-hidden": "true" });
      lg.append(
        el("rect", { class: "ad-back", x: n(e.label.x - e.label.w / 2), y: n(e.label.y - e.label.h / 2), width: n(e.label.w), height: n(e.label.h), rx: 3, style: under(e.label) }),
        textBlock(src.text, EDGE_FONT, e.label.x, e.label.y),
      );
      labels.append(lg);
      g.label = lg;
    }
  }

  // Reading order: rank by rank along the flow, then across it.
  const horizontal = laid.direction === "LR" || laid.direction === "RL";
  const sign = laid.direction === "BT" || laid.direction === "RL" ? -1 : 1;
  const ordered = [...laid.nodes].sort((a, b) =>
    horizontal ? sign * (a.x - b.x) || a.y - b.y : sign * (a.y - b.y) || a.x - b.x,
  );
  const nodes = new Map();
  const boxes = el("g", { class: "ad-nodes" });
  for (const p of ordered) {
    const src = nodeOf.get(p.id);
    const g = el("g", {
      class: `ad-node${src.accent ? " ad-accent" : ""}`,
      role: "img",
      tabindex: 0,
      "aria-label": `Node: ${plain(src.label)}`,
      transform: `translate(${n(p.x)} ${n(p.y)})`,
    });
    const shape = outline(src.shape, p.w, p.h);
    g.append(el("path", { class: "ad-shape", d: shape.d }));
    if (shape.detail) g.append(el("path", { class: "ad-detail", d: shape.detail }));
    const [ox, oy] = textOffset(src.shape);
    g.append(textBlock(src.text, NODE_FONT, ox, oy));
    boxes.append(g);
    nodes.set(p.id, g);
  }
  view.append(frames, lines, titles, labels, boxes);
  return { svg, view, nodes, edges, style };
}

/**
 * Marks what a step lights and what it has not reached. `step` is its
 * index, or `null` to show everything as it is.
 * @param {{ nodes: Map, edges: Map }} drawn
 * @param {{ nodes: Set<string>, edges: Set<string> }[]} steps
 * @param {{ flow: boolean }} o whether every edge flows, not only the lit ones
 */
export function applyStep(drawn, steps, step, { flow }) {
  const past = { nodes: new Set(), edges: new Set() };
  if (step !== null) {
    for (let i = 0; i < step; i++) {
      for (const id of steps[i].nodes) past.nodes.add(id);
      for (const id of steps[i].edges) past.edges.add(id);
    }
  }
  const set = (g, lit, dim, flowing) => {
    g.classList.toggle("is-lit", lit);
    g.classList.toggle("is-dim", dim);
    g.classList.toggle("is-flow", flowing);
    g.label?.classList.toggle("is-dim", dim);
  };
  for (const [id, g] of drawn.nodes) {
    const lit = step !== null && steps[step].nodes.has(id);
    set(g, lit, step !== null && !lit && !past.nodes.has(id), false);
  }
  for (const [id, g] of drawn.edges) {
    const lit = step !== null && steps[step].edges.has(id);
    set(g, lit, step !== null && !lit && !past.edges.has(id), step === null ? flow : lit);
  }
}

/** A caption under the drawing, for a picture of one step. */
export function captionBlock(lines, label, x, y) {
  const g = el("g", {});
  const head = el("text", { class: "ad-caption n", x: n(x), y: n(y) });
  head.textContent = label;
  g.append(head);
  lines.forEach((line, i) => {
    const text = el("text", { class: "ad-caption", x: n(x), y: n(y + 20 + i * 18) });
    text.textContent = line;
    g.append(text);
  });
  return g;
}
