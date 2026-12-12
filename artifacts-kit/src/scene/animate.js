// SPDX-License-Identifier: AGPL-3.0-only
// One loop of the line rendering as ONE animated SVG, for a web page: every
// path is written once, and only what changes carries an `<animate>` (SMIL)
// that the browser tweens at the screen's own rate.
//
// The loop is sampled; each sample is a list of painted things back to
// front (`vectorParts`, then the text marks). Three steps turn the samples
// into a document:
//
//   1. Tracks. A thing in one sample is the same thing in the next when it
//      is painted the same way (same paths, same tones) and sits nearest.
//   2. Slots. A document has one order, a loop may have many: things pass
//      each other. The samples' orders are merged into one list in which a
//      track may stand twice; each copy shows only while its place is right.
//   3. Keys. Per slot and attribute, the samples a straight tween between
//      their neighbors already gives are dropped.
//
// At every sample the picture is exactly that sample. Between two samples it
// is their tween, except where a thing appears, leaves or changes its
// outline: that happens at the sample, as a cut.
//
// Colors are classes over four CSS variables a page may set: `--iso-ink`,
// `--iso-ground`, `--iso-accent` and `--iso-dark` (0 or 1).

import { TONES, toHex } from "../palette.js";

const INKS = { edge: "e", mute: "m", accent: "ae", accent_mute: "am" };
const TONE_CLASS = Object.fromEntries(TONES.map(([name]) => [name, `t-${name.replace(/_/g, "-")}`]));

const n2 = (v) => {
  const s = (Math.round(v * 100) / 100).toString();
  return s === "-0" ? "0" : s;
};
const esc = (t) => t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** A circle or a rounded rectangle as a closed run of points, so every shape is a polyline. */
function ring(cx, cy, rx, ry, steps = 16) {
  const out = [];
  for (let i = 0; i < steps; i++) {
    const a = (i / steps) * Math.PI * 2;
    out.push(cx + rx * Math.cos(a), cy + ry * Math.sin(a));
  }
  return out;
}

function roundRect(x, y, w, h, r) {
  if (r <= 0) return [x, y, x + w, y, x + w, y + h, x, y + h];
  const out = [];
  const corner = (cx, cy, from) => {
    for (let i = 0; i <= 4; i++) {
      const a = from + (i / 4) * (Math.PI / 2);
      out.push(cx + r * Math.cos(a), cy + r * Math.sin(a));
    }
  };
  corner(x + w - r, y + r, -Math.PI / 2);
  corner(x + w - r, y + h - r, 0);
  corner(x + r, y + h - r, Math.PI / 2);
  corner(x + r, y + r, Math.PI);
  return out;
}

const fillAttr = (c) => (c.tone ? ` class="${TONE_CLASS[c.tone]}"` : ` fill="${toHex(c)}"`);
const strokeAttr = (c) => (c.ink ? ` class="${INKS[c.ink]}"` : ` stroke="${toHex(c)}"`);

/**
 * What one sample paints, as nodes: `sig` says how a node is painted (what
 * must match for two nodes to be one thing), `shapes` hold its numbers.
 * A shape is `{ head, runs, nums }` (a path: `runs` are `[points, closed]`),
 * with `flow` on a dashed line, or `{ head, body, nums: [x, y] }` for text.
 */
function nodesOf(frame, unit) {
  const nodes = [];
  for (const p of frame.parts) {
    const shapes = p.paints.map((paint) => {
      if (paint.fill) {
        return { head: `<path${fillAttr(paint.fill)}`, runs: paint.loops.map((l) => [l.length, true]), nums: paint.loops.flat(2) };
      }
      const dash = paint.dashed ? ` stroke-dasharray="${n2(2 * unit)} ${n2(3 * unit)}"` : "";
      const shape = { head: `<path${strokeAttr(paint.stroke)}${dash}`, runs: [[paint.pts.length, paint.closed]], nums: paint.pts.flat() };
      if (paint.dashed) shape.flow = paint.flow;
      return shape;
    });
    nodes.push(node(shapes, p.alpha));
  }
  for (const m of frame.marks) {
    let shape;
    if (m.type === "text") {
      const xs = [...m.text].map((_, i) => n2(i * m.step)).join(" ");
      shape = {
        head: `<text x="${xs}" y="0" font-family="'Geist Mono',ui-monospace,monospace" font-size="${n2(m.size)}"${fillAttr(m.fill)} stroke="none"`,
        body: esc(m.text),
        nums: [m.x, m.baseline],
      };
    } else if (m.type === "panel") {
      const pts = roundRect(m.x, m.y, m.w, m.h, m.r);
      // A class already says the fill, so the outline's ink goes in a style.
      const st = m.stroke ? (m.stroke.ink ? ` style="stroke:var(--s-${INKS[m.stroke.ink]})"` : ` stroke="${toHex(m.stroke)}"`) : "";
      shape = { head: `<path${fillAttr(m.fill)}${st}`, runs: [[pts.length / 2, true]], nums: pts };
    } else if (m.type === "line") {
      shape = { head: `<path${strokeAttr(m.stroke)}`, runs: [[2, false]], nums: [m.x0, m.y0, m.x1, m.y1] };
    } else {
      const pts = ring(m.x, m.y, m.r, m.r);
      shape = { head: `<path${fillAttr(m.fill)} stroke="none"`, runs: [[pts.length / 2, true]], nums: pts };
    }
    nodes.push(node([shape], m.alpha));
  }
  return nodes;
}

function node(shapes, alpha) {
  let [x0, y0, x1, y1] = [1e30, 1e30, -1e30, -1e30];
  for (const s of shapes) {
    for (let i = 0; i < s.nums.length; i += 2) {
      x0 = Math.min(x0, s.nums[i]);
      x1 = Math.max(x1, s.nums[i]);
      y0 = Math.min(y0, s.nums[i + 1]);
      y1 = Math.max(y1, s.nums[i + 1]);
    }
  }
  const sig = shapes.map((s) => `${s.head}|${s.body ?? s.runs.map((r) => `${r[0]}${r[1] ? "z" : ""}`).join(",")}`).join(";");
  return { sig, shapes, alpha, at: [(x0 + x1) / 2, (y0 + y1) / 2, x1 - x0, y1 - y0], track: -1 };
}

/**
 * Pairs each of `next` with the node of `prev` that is painted the same and
 * nearest, within `reach` pixels. Returns, per node of `next`, the index in
 * `prev` or -1.
 */
export function pair(prev, next, reach) {
  const bySig = new Map();
  prev.forEach((p, i) => {
    let list = bySig.get(p.sig);
    if (!list) bySig.set(p.sig, (list = []));
    list.push(i);
  });
  const taken = new Set();
  return next.map((q) => {
    let [best, bestD] = [-1, reach];
    for (const i of bySig.get(q.sig) ?? []) {
      if (taken.has(i)) continue;
      const a = prev[i].at;
      const d = Math.hypot(a[0] - q.at[0], a[1] - q.at[1]) + (Math.abs(a[2] - q.at[2]) + Math.abs(a[3] - q.at[3])) / 2;
      // The first of equals wins: things that do not move keep their order.
      if (d < bestD - 1e-9 || (best < 0 && d <= reach)) [best, bestD] = [i, d];
    }
    if (best >= 0) taken.add(best);
    return best;
  });
}

/**
 * Merges `seq` (track ids, back to front) into `order`, a list of slots
 * that already holds every earlier sample in its order. Returns the slot
 * index of each element of `seq`; new slots are spliced in where needed.
 * @param {{ track: number }[]} order
 * @param {number[]} seq
 * @param {(track: number) => object} make a new slot
 */
export function merge(order, seq, make) {
  const [g, n] = [order.length, seq.length];
  // The longest common subsequence: the most slots that can stay as they are.
  const w = n + 1;
  const table = new Uint16Array((g + 1) * w);
  for (let i = g - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      table[i * w + j] = order[i].track === seq[j] ? table[(i + 1) * w + j + 1] + 1 : Math.max(table[(i + 1) * w + j], table[i * w + j + 1]);
    }
  }
  const out = [];
  const merged = [];
  let [i, j] = [0, 0];
  while (i < g || j < n) {
    if (i < g && j < n && order[i].track === seq[j]) {
      out.push(merged.length);
      merged.push(order[i]);
      i++;
      j++;
    } else if (j < n && (i >= g || table[i * w + j + 1] >= table[(i + 1) * w + j])) {
      out.push(merged.length);
      merged.push(make(seq[j]));
      j++;
    } else {
      merged.push(order[i]);
      i++;
    }
  }
  order.length = 0;
  order.push(...merged);
  return out;
}

/**
 * The samples a tween between kept neighbors does not give. `rows` are the
 * values at samples 0..N (the last one closes the loop), each an array of
 * numbers of one length. Returns the kept indexes, always with 0 and N.
 */
export function keys(rows, tolerance) {
  const last = rows.length - 1;
  const within = (a, b) => {
    const [ra, rb] = [rows[a], rows[b]];
    for (let j = a + 1; j < b; j++) {
      const q = (j - a) / (b - a);
      const row = rows[j];
      for (let k = 0; k < row.length; k++) {
        if (Math.abs(row[k] - (ra[k] + (rb[k] - ra[k]) * q)) > tolerance) return false;
      }
    }
    return true;
  };
  const kept = [0];
  let a = 0;
  while (a < last) {
    let b = a + 1;
    // Doubling, then stepping back: a long still stretch costs little.
    let step = 1;
    while (b + step <= last && within(a, b + step)) {
      b += step;
      step *= 2;
    }
    while (b < last && within(a, b + 1)) b++;
    kept.push(b);
    a = b;
  }
  return kept;
}

/**
 * @param {object} o
 * @param {string} o.title
 * @param {{ parts: import("./svg.js").Part[], marks: object[] }[]} o.frames the samples, evenly spread over one loop
 * @param {number} o.width
 * @param {number} o.height
 * @param {import("../palette.js").Palette} o.palette
 * @param {number} o.lineWidth
 * @param {number} o.seconds the loop's length
 * @param {boolean} [o.ground] paint the page color behind the drawing
 * @param {number} [o.tolerance] pixels a tween may stray from a sample
 */
export function animatedSvg({ title, frames, width, height, palette, lineWidth, seconds, ground = false, tolerance = 0.05 }) {
  const N = frames.length;
  const unit = lineWidth / 1.25;
  const samples = frames.map((f) => nodesOf(f, unit));
  const reach = width * 0.08;

  // 1. Tracks.
  let tracks = 0;
  samples.forEach((nodes, i) => {
    const from = i ? pair(samples[i - 1], nodes, reach) : [];
    nodes.forEach((q, k) => (q.track = from[k] >= 0 && i ? samples[i - 1][from[k]].track : tracks++));
  });

  // 2. Slots.
  const order = [];
  const make = (track) => ({ track, nodes: new Array(N).fill(null) });
  let before = null;
  samples.forEach((nodes, i) => {
    const seq = nodes.map((q) => q.track);
    // Most samples paint the same things in the same order as the last one.
    const same = before && before.seq.length === seq.length && before.seq.every((t, k) => t === seq[k]);
    const slots = same ? before.slots : merge(order, seq, make).map((at) => order[at]);
    slots.forEach((slot, k) => (slot.nodes[i] = nodes[k]));
    before = { seq, slots };
  });
  // Which slots carry one thing across the seam, from the last sample to the first.
  const seam = pair(samples[N - 1], samples[0], reach);
  const closes = new Set();
  samples[0].forEach((q, k) => {
    if (seam[k] < 0) return;
    const slot = order.find((s) => s.nodes[0] === q);
    if (slot && slot.nodes[N - 1] === samples[N - 1][seam[k]]) closes.add(slot);
  });

  // 3. Keys, and the document.
  const dur = `${n2(seconds)}s`;
  const time = (i) => (Math.round((i / N) * 100000) / 100000).toString();
  const animate = (attribute, kept, value, extra = "") =>
    `<animate attributeName="${attribute}" dur="${dur}" repeatCount="indefinite" calcMode="linear"${extra} keyTimes="${kept.map(time).join(";")}" values="${kept.map(value).join(";")}"/>`;
  const d = (shape, nums) => {
    let [out, at] = ["", 0];
    for (const [count, closed] of shape.runs) {
      for (let k = 0; k < count; k++, at += 2) out += `${k ? "L" : "M"}${n2(nums[at])} ${n2(nums[at + 1])}`;
      if (closed) out += "Z";
    }
    return out;
  };

  const out = [];
  for (const slot of order) {
    const shown = slot.nodes.map(Boolean);
    const first = shown.indexOf(true);
    // Each sample's node, or the one it last had: a hidden slot holds still.
    const held = [];
    let last = slot.nodes[first];
    for (let i = 0; i < N; i++) held.push((last = slot.nodes[i] ?? last));
    // The value that closes the loop: the first sample's when the same thing
    // is there, else the last one's, held until the loop starts over.
    held.push(closes.has(slot) ? held[0] : held[N - 1]);

    const inner = [];
    held[0].shapes.forEach((shape, s) => {
      const rows = held.map((q) => q.shapes[s].nums);
      const kept = keys(rows, tolerance);
      const still = kept.length === 2 && rows[0].every((v, k) => Math.abs(v - rows[N][k]) <= tolerance);
      let tag;
      if (shape.body !== undefined) {
        const place = (i) => `${n2(rows[i][0])} ${n2(rows[i][1])}`;
        tag = `${shape.head} transform="translate(${place(0)})">${shape.body}`;
        if (!still) {
          tag += `<animateTransform attributeName="transform" type="translate" dur="${dur}" repeatCount="indefinite" calcMode="linear" keyTimes="${kept.map(time).join(";")}" values="${kept.map(place).join(";")}"/>`;
        }
        tag += "</text>";
      } else {
        tag = `${shape.head} d="${d(shape, rows[0])}"`;
        let children = still ? "" : animate("d", kept, (i) => d(shape, rows[i]));
        if (shape.flow !== undefined) {
          // Dashes that travel: the offset runs on past the seam instead of
          // coming back, at the pace of the last step.
          const flows = held.slice(0, N).map((q) => [(1 - q.shapes[s].flow) * 5 * unit]);
          flows.push([flows[N - 1][0] + (N > 1 ? flows[N - 1][0] - flows[N - 2][0] : 0)]);
          const fk = keys(flows, tolerance);
          tag += ` stroke-dashoffset="${n2(flows[0][0])}"`;
          if (fk.length > 2 || Math.abs(flows[0][0] - flows[N][0]) > tolerance) children += animate("stroke-dashoffset", fk, (i) => n2(flows[i][0]));
        }
        tag += children ? `>${children}</path>` : "/>";
      }
      inner.push(tag);
    });

    const alphas = held.map((q) => [q.alpha]);
    const ak = keys(alphas, 0.004);
    const fades = ak.length > 2 || Math.abs(alphas[0][0] - alphas[N][0]) > 0.004;
    const always = shown.every(Boolean);
    if (always && !fades && alphas[0][0] >= 0.999) {
      out.push(...inner);
      continue;
    }
    let open = "<g";
    if (fades || alphas[0][0] < 0.999) open += ` opacity="${n2(alphas[0][0])}"`;
    if (!shown[0]) open += ' visibility="hidden"';
    open += ">";
    if (fades) open += animate("opacity", ak, (i) => n2(alphas[i][0]));
    if (!always) {
      // Shown from the sample it is in to the sample it is not: a cut.
      const turns = [0];
      for (let i = 1; i < N; i++) if (shown[i] !== shown[i - 1]) turns.push(i);
      open += `<animate attributeName="visibility" dur="${dur}" repeatCount="indefinite" calcMode="discrete" keyTimes="${turns.map(time).join(";")}" values="${turns.map((i) => (shown[i] ? "visible" : "hidden")).join(";")}"/>`;
    }
    out.push(open, ...inner, "</g>");
  }

  const id = `iso-${title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "scene"}`;
  const tones = TONES.map(
    ([name, over, light, dark]) =>
      `.${TONE_CLASS[name]}{fill:color-mix(in srgb,var(--${over === "accent" ? "a" : "i"}) calc(var(--d) * ${n2(dark * 100)}% + (1 - var(--d)) * ${n2(light * 100)}%),var(--g))}`,
  );
  const style = [
    `svg.${id}{--d:var(--iso-dark,${palette.dark ? 1 : 0});--g:var(--iso-ground,${toHex(palette.ground)});--i:var(--iso-ink,${toHex(palette.ink)});--a:var(--iso-accent,${toHex(palette.accent)});`,
    "--s-e:var(--i);--s-m:color-mix(in srgb,var(--i) 45%,var(--g));--s-ae:var(--a);--s-am:color-mix(in srgb,var(--a) 45%,var(--g))}",
    `svg.${id} path{fill-rule:evenodd}`,
    ...tones.map((rule) => `svg.${id} ${rule}`),
    ...Object.values(INKS).map((c) => `svg.${id} .${c}{fill:none;stroke:var(--s-${c})}`),
  ].join("\n");
  return [
    `<svg class="${id}" xmlns="http://www.w3.org/2000/svg" width="${n2(width)}" height="${n2(height)}" viewBox="0 0 ${n2(width)} ${n2(height)}" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="${n2(lineWidth)}" role="img">`,
    `<title>${esc(title)}</title>`,
    `<style>\n${style}\n</style>`,
    ...(ground ? [`<rect width="100%" height="100%" class="${TONE_CLASS.ground}"/>`] : []),
    ...out,
    "</svg>",
  ].join("\n");
}
