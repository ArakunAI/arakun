// SPDX-License-Identifier: AGPL-3.0-only
// One frame of the line rendering as vector paths: an SVG file, or strokes
// and fills on a 2D canvas where the browser gives no WebGL. There is no
// depth buffer here, so this does what the old engine did, for any camera:
// each shape gives only the faces and edges that face the viewer, and the
// shapes are painted back to front. The order comes from the shapes' boxes
// (what is separated from what along the view); where boxes cannot tell,
// the order the scene pushed them decides. Shapes that pass through each
// other can therefore come out wrong, which the WebGL picture never does.
// The soft style's gradients and shadows are left out: tones stay flat.

import { bodyTones, custom, fill, solidTones, stroke, toHex } from "../palette.js";
import { decalBoundary, decalFrame, decalPoint, outline, roundedRect, segments, silhouette } from "./outline.js";
import { inkFor } from "./prepare.js";
import { LIGHT } from "./light.js";
import { plane } from "./resolve.js";

const TAU = Math.PI * 2;
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a) => {
  const l = Math.hypot(...a) || 1;
  return a.map((v) => v / l);
};
const apply = (rows, v) => rows.map((r) => dot(r, v));

function circleLoop(c, r) {
  const n = segments(r);
  const out = [];
  for (let i = 0; i < n; i++) out.push(c[0] + r * Math.cos((i / n) * TAU), c[1] + r * Math.sin((i / n) * TAU));
  return out;
}

/** The longest cyclic run of true values, as `[start, length]`. */
function run(flags) {
  const n = flags.length;
  if (flags.every(Boolean)) return [0, n];
  let best = [0, 0];
  for (let i = 0; i < n; i++) {
    if (!flags[i] || flags[(i + n - 1) % n]) continue;
    let len = 0;
    while (len < n && flags[(i + len) % n]) len++;
    if (len > best[1]) best = [i, len];
  }
  return best;
}

/**
 * @typedef {object} Paint
 * @property {number[]} [fill] a color, 0..1, with `loops` (even-odd)
 * @property {number[][][]} [loops]
 * @property {number[]} [stroke] a color, 0..1, with `pts`
 * @property {number[][]} [pts]
 * @property {boolean} [closed]
 * @property {boolean} [dashed]
 * @property {number} [flow]
 *
 * @typedef {object} Part paints that are sorted, and fade, as one thing
 * @property {number} item the index of its shape in `items`
 * @property {number} sub which of that shape's parts it is
 * @property {number} alpha
 * @property {Paint[]} paints
 * @property {number[]} box2 its bounds in pixels
 */

/**
 * A frame's shapes as flat paints in pixels, back to front.
 * @param {object} o
 * @param {import("./prepare.js").Item[]} o.items
 * @param {{ right: number[], up: number[], back: number[] }} o.view
 * @param {(p: number[]) => number[]} o.toPx
 * @param {import("../palette.js").Palette} o.palette
 * @returns {Part[]}
 */
export function vectorParts({ items, view, toPx, palette: soft }) {
  const palette = { ...soft, soft: false };
  const { back, right } = view;
  const parts = [];

  items.forEach((item, index) => {
    const { s, d } = item;
    const look = { color: s._color, accent: s._accent, dark: s._dark, mid: s._mid };
    const ink = (side) => {
      const name = inkFor(item, side);
      return name ? stroke(palette, name) : null;
    };
    let subs = 0;
    /** Starts a part: paints that are sorted as one thing. */
    const part = (role = null) => {
      const p = { role, order: parts.length, item: index, sub: subs++, alpha: s._alpha, paints: [], min: [1e30, 1e30, 1e30], max: [-1e30, -1e30, -1e30], box2: [1e30, 1e30, -1e30, -1e30] };
      parts.push(p);
      const px = (pts) => {
        const out = [];
        for (let i = 0; i < pts.length; i += 3) {
          const w = [pts[i], pts[i + 1], pts[i + 2]];
          for (let k = 0; k < 3; k++) {
            p.min[k] = Math.min(p.min[k], w[k]);
            p.max[k] = Math.max(p.max[k], w[k]);
          }
          const q = toPx(w);
          p.box2 = [Math.min(p.box2[0], q[0]), Math.min(p.box2[1], q[1]), Math.max(p.box2[2], q[0]), Math.max(p.box2[3], q[1])];
          out.push(q);
        }
        return out;
      };
      return {
        fill: (loops, color) => p.paints.push({ fill: color, loops: loops.map(px) }),
        line: (pts, closed, side) => {
          const c = ink(side);
          const q = px(pts);
          if (c && q.length > 1) p.paints.push({ stroke: c, pts: q, closed: !!closed, dashed: s._dashed, flow: s._flow });
        },
      };
    };
    const lift = (loop, z, from = 0, count = loop.length / 2) => {
      const n = loop.length / 2;
      const out = [];
      for (let k = 0; k < count; k++) {
        const i = (from + k) % n;
        out.push(loop[i * 2], loop[i * 2 + 1], z);
      }
      return out;
    };
    const reversed = (pts) => {
      const out = [];
      for (let i = pts.length - 3; i >= 0; i -= 3) out.push(pts[i], pts[i + 1], pts[i + 2]);
      return out;
    };
    /** Per edge of a loop: does its wall face the viewer, and screen-left? */
    const facing = (loop, inward = false) => {
      const n = loop.length / 2;
      const seen = [];
      const leftward = [];
      for (let i = 0; i < n; i++) {
        const j = (i + 1) % n;
        const k = inward ? -1 : 1;
        const nx = (loop[j * 2 + 1] - loop[i * 2 + 1]) * k;
        const ny = -(loop[j * 2] - loop[i * 2]) * k;
        seen.push(nx * back[0] + ny * back[1] > 1e-9);
        leftward.push(nx * right[0] + ny * right[1] < 0);
      }
      return { seen, leftward };
    };
    /** The walls of an upright loop that face the viewer, and their edges. */
    const walls = (p, loop, z0, z1, tones, { inward = false, sharp = false, edges = true } = {}) => {
      const { seen, leftward } = facing(loop, inward);
      const [start, len] = run(seen);
      if (!len) return null;
      const whole = len === seen.length;
      const count = whole ? len : len + 1;
      p.fill([[...lift(loop, z1, start, count), ...reversed(lift(loop, z0, start, count))]], tones[2]);
      const lefts = [];
      for (let k = 0; k < len; k++) lefts.push(leftward[(start + k) % seen.length]);
      const [ls, ll] = run(lefts);
      if (ll) p.fill([[...lift(loop, z1, start + ls, ll + 1), ...reversed(lift(loop, z0, start + ls, ll + 1))]], tones[1]);
      if (edges) {
        p.line(lift(loop, z0, start, count), whole, inward ? "floor" : true);
        if (!inward) {
          const post = (i) => p.line([...lift(loop, z1, i, 1), ...lift(loop, z0, i, 1)], false, true);
          if (!whole) {
            post(start);
            post(start + len);
          }
          if (sharp) for (let k = 1; k < len; k++) post(start + k);
        }
      }
      return { start, count };
    };

    switch (d.kind) {
      case "slab":
      case "cylinder": {
        const p = part();
        const tones = solidTones(palette, look);
        const slab = d.kind === "slab";
        const loop = slab ? roundedRect([d.lo[0], d.lo[1], d.hi[0], d.hi[1]], d.r) : circleLoop(d.c, d.r);
        const [z0, z1] = slab ? [d.lo[2], d.hi[2]] : [d.z0, d.z1];
        if (!d.flat) walls(p, loop, z0, z1, tones, { sharp: slab && d.r < 0.5 });
        p.fill([lift(loop, z1)], tones[0]);
        p.line(lift(loop, z1), true, false);
        break;
      }
      case "tube": {
        const tones = solidTones(palette, look);
        const outer = circleLoop(d.c, d.r);
        const inner = circleLoop(d.c, d.inner);
        const far = part("back");
        far.fill([lift(inner, d.z0)], fill(palette, "recess"));
        walls(far, inner, d.z0, d.z1, tones, { inward: true });
        far.fill([lift(outer, d.z1), lift(inner, d.z1)], tones[0]);
        far.line(lift(outer, d.z1), true, false);
        far.line(lift(inner, d.z1), true, false);
        // The near half goes over whatever stands in the tube.
        const near = part("front");
        const w = walls(near, outer, d.z0, d.z1, tones);
        if (w && w.count < outer.length / 2) {
          // Both circles have their points at the same angles when equally
          // divided; the hollow's may be fewer, so take its near half by angle.
          const { seen } = facing(inner);
          const [is, il] = run(seen);
          const rim = lift(outer, d.z1, w.start, w.count);
          const lip = lift(inner, d.z1, is, il + 1);
          near.fill([[...rim, ...reversed(lip)]], tones[0]);
          near.line(rim, false, false);
          near.line(lip, false, false);
        }
        break;
      }
      case "plate":
      case "disc": {
        const p = part();
        const pl = plane(d.face);
        const loop2 = d.kind === "plate" ? roundedRect(d.rect, d.r) : circleLoop(d.c, d.r);
        const loop = [];
        for (let i = 0; i < loop2.length; i += 2) {
          for (let k = 0; k < 3; k++) loop.push(pl.origin[k] + loop2[i] * pl.e1[k] + loop2[i + 1] * pl.e2[k]);
        }
        if (s._fill || s._accent) {
          const name = s._fill ?? (d.kind === "plate" ? "accent_top" : "accent");
          p.fill([loop], typeof name === "string" ? fill(palette, name) : custom(palette, name.custom, 0));
        }
        p.line(loop, true, false);
        break;
      }
      case "line": {
        const p = part();
        for (const pts of d.parts) p.line(pts.flat(), false, false);
        break;
      }
      case "ellipsoid": {
        const p = part();
        const tones = bodyTones(palette, look);
        const at = (q) => [0, 1, 2].map((i) => d.c[i] + d.axes[0][i] * q[0] + d.axes[1][i] * q[1] + d.axes[2][i] * q[2]);
        p.fill([silhouette(d, back).flatMap(at)], tones[0]);
        // The crescent the light misses: along the outline where it is
        // unlit, then back along the line where the surface turns from the light.
        const md = unit(apply(d.inv, back));
        const ml = unit(apply(d.inv, LIGHT));
        const k = cross(md, ml);
        if (dot(k, k) > 1e-6) {
          const ku = unit(k);
          const half = (m, other, positive, from) => {
            let e2 = unit(cross(m, from));
            if (dot(e2, other) > 0 !== positive) e2 = e2.map((v) => -v);
            const out = [];
            for (let i = 0; i <= 32; i++) {
              const a = (i / 32) * Math.PI;
              out.push(at(from.map((v, j) => v * Math.cos(a) + e2[j] * Math.sin(a))));
            }
            return out;
          };
          p.fill([[...half(md, ml, false, ku), ...half(ml, md, true, ku.map((v) => -v))].flat()], tones[1]);
        }
        outline(d, view, (pts, closed, side) => p.line(pts, closed, side), item.group);
        break;
      }
      case "decal": {
        const f = decalFrame(d.dir);
        const m = unit(apply(d.inv, back));
        const mid = decalPoint(f, (d.rect[0] + d.rect[2]) / 2, (d.rect[1] + d.rect[3]) / 2);
        if (dot(mid, m) <= 0) break;
        const p = part();
        const pts = decalBoundary(d.rect, d.r).flatMap(([lon, lat]) => {
          // What wraps past the horizon is pressed onto it.
          let q = decalPoint(f, lon, lat);
          const h = dot(q, m);
          if (h < 0) q = unit(q.map((v, i) => v - m[i] * h));
          return [0, 1, 2].map((i) => d.c[i] + d.axes[0][i] * q[0] + d.axes[1][i] * q[1] + d.axes[2][i] * q[2]);
        });
        const tone = s._fill
          ? typeof s._fill === "string" ? fill(palette, s._fill) : custom(palette, s._fill.custom, 0)
          : s._color
            ? custom(palette, s._color, 0)
            : fill(palette, s._accent ? "accent" : s._dark ? "dark_top" : s._mid ? "mid_top" : "top");
        p.fill([pts], tone);
        p.line(pts, true, false);
        break;
      }
      default:
    }
  });

  return paintersOrder(parts.filter((p) => p.paints.length), back);
}

/**
 * Paints parts on a 2D canvas whose context is in the parts' pixels.
 * @param {CanvasRenderingContext2D} ctx
 * @param {Part[]} parts
 * @param {number} lineWidth
 * @param {() => CanvasRenderingContext2D} scratch a second context of the same size and transform, for fades
 */
export function paintParts(ctx, parts, lineWidth, scratch) {
  const css = (c) => `rgb(${Math.round(c[0] * 255)} ${Math.round(c[1] * 255)} ${Math.round(c[2] * 255)})`;
  const unit = lineWidth / 1.25;
  const draw = (to, p) => {
    to.lineCap = "round";
    to.lineJoin = "round";
    to.lineWidth = lineWidth;
    for (const paint of p.paints) {
      to.beginPath();
      for (const pts of paint.fill ? paint.loops : [paint.pts]) {
        pts.forEach((q, i) => (i ? to.lineTo(q[0], q[1]) : to.moveTo(q[0], q[1])));
        if (paint.fill || paint.closed) to.closePath();
      }
      if (paint.fill) {
        to.fillStyle = css(paint.fill);
        to.fill("evenodd");
      } else {
        to.setLineDash(paint.dashed ? [2 * unit, 3 * unit] : []);
        to.lineDashOffset = paint.dashed ? (1 - mod1(paint.flow)) * 5 * unit : 0;
        to.strokeStyle = css(paint.stroke);
        to.stroke();
      }
    }
    to.setLineDash([]);
  };
  for (const p of parts) {
    if (p.alpha >= 0.999) {
      draw(ctx, p);
      continue;
    }
    if (p.alpha <= 0.001) continue;
    // A fading part fades as one picture: drawn opaque aside, then laid in.
    const s = scratch();
    const pad = lineWidth + 1;
    const [x, y] = [Math.floor(p.box2[0] - pad), Math.floor(p.box2[1] - pad)];
    const [w, h] = [Math.ceil(p.box2[2] + pad) - x, Math.ceil(p.box2[3] + pad) - y];
    s.clearRect(x, y, w, h);
    draw(s, p);
    const k = ctx.getTransform().a;
    const [sx, sy, sw, sh] = [x * k, y * k, w * k, h * k].map(Math.round);
    if (sw < 1 || sh < 1) continue;
    ctx.globalAlpha = p.alpha;
    ctx.drawImage(s.canvas, sx, sy, sw, sh, sx / k, sy / k, sw / k, sh / k);
    ctx.globalAlpha = 1;
  }
}

const mod1 = (x) => ((x % 1) + 1) % 1;

/**
 * @param {object} o
 * @param {string} o.title
 * @param {import("./prepare.js").Item[]} o.items
 * @param {object[]} o.marks text marks, from `layout`
 * @param {{ right: number[], up: number[], back: number[] }} o.view
 * @param {(p: number[]) => number[]} o.toPx
 * @param {number} o.width
 * @param {number} o.height
 * @param {import("../palette.js").Palette} o.palette
 * @param {number} o.lineWidth
 */
export function toSvg({ title, items, marks, view, toPx, width, height, palette, lineWidth }) {
  const sorted = vectorParts({ items, view, toPx, palette });
  const n = (v) => String(Math.round(v * 100) / 100);
  const path = (pts, closed) => `M${pts.map((q) => `${n(q[0])} ${n(q[1])}`).join("L")}${closed ? "Z" : ""}`;
  const esc = (t) => t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const hex = (c) => toHex(c);
  const out = [
    `<svg xmlns="http://www.w3.org/2000/svg" width="${n(width)}" height="${n(height)}" viewBox="0 0 ${n(width)} ${n(height)}" fill="none" stroke-linecap="round" stroke-linejoin="round" stroke-width="${n(lineWidth)}" role="img">`,
    `<title>${esc(title)}</title>`,
    `<rect width="100%" height="100%" fill="${hex(palette.ground)}"/>`,
  ];
  for (const p of sorted) {
    const fading = p.alpha < 0.999;
    if (fading) out.push(`<g opacity="${n(p.alpha)}">`);
    for (const paint of p.paints) {
      if (paint.fill) {
        out.push(`<path fill="${hex(paint.fill)}" fill-rule="evenodd" d="${paint.loops.map((l) => path(l, true)).join("")}"/>`);
      } else {
        const dash = paint.dashed ? ` stroke-dasharray="${n(2 * lineWidth / 1.25)} ${n(3 * lineWidth / 1.25)}" stroke-dashoffset="${n((1 - mod1(paint.flow)) * 5 * lineWidth / 1.25)}"` : "";
        out.push(`<path stroke="${hex(paint.stroke)}"${dash} d="${path(paint.pts, paint.closed)}"/>`);
      }
    }
    if (fading) out.push("</g>");
  }
  for (const m of marks) {
    const a = m.alpha < 0.999 ? ` opacity="${n(m.alpha)}"` : "";
    if (m.type === "text") {
      const xs = [...m.text].map((_, i) => n(m.x + i * m.step)).join(" ");
      out.push(`<text x="${xs}" y="${n(m.baseline)}" font-family="'Geist Mono',ui-monospace,monospace" font-size="${n(m.size)}" fill="${hex(m.fill)}"${a}>${esc(m.text)}</text>`);
    } else if (m.type === "panel") {
      const st = m.stroke ? ` stroke="${hex(m.stroke)}"` : "";
      out.push(`<rect x="${n(m.x)}" y="${n(m.y)}" width="${n(m.w)}" height="${n(m.h)}" rx="${n(m.r)}" fill="${hex(m.fill)}"${st}${a}/>`);
    } else if (m.type === "line") {
      out.push(`<path stroke="${hex(m.stroke)}"${a} d="M${n(m.x0)} ${n(m.y0)}L${n(m.x1)} ${n(m.y1)}"/>`);
    } else if (m.type === "dot") {
      out.push(`<circle cx="${n(m.x)}" cy="${n(m.y)}" r="${n(m.r)}" fill="${hex(m.fill)}"${a}/>`);
    }
  }
  out.push("</svg>");
  return out.join("\n");
}

/**
 * Parts back to front. `a` goes before `b` when a plane across one world
 * axis has all of `a` on its far side and all of `b` on its near side.
 * Pure, so the tests can pin it down.
 * @param {{ min: number[], max: number[], box2: number[], role: string|null, order: number }[]} parts
 * @param {number[]} back from the scene toward the viewer
 */
export function paintersOrder(parts, back) {
  const e = 1e-3;
  const behind = (a, b) =>
    [0, 1, 2].some((i) => (back[i] > 1e-6 && a.max[i] <= b.min[i] + e) || (back[i] < -1e-6 && a.min[i] >= b.max[i] - e));
  const n = parts.length;
  const after = parts.map(() => []);
  const waits = new Array(n).fill(0);
  for (let i = 0; i < n; i++) {
    for (let j = i + 1; j < n; j++) {
      const [a, b] = [parts[i], parts[j]];
      if (a.box2[0] > b.box2[2] || b.box2[0] > a.box2[2] || a.box2[1] > b.box2[3] || b.box2[1] > a.box2[3]) continue;
      const [ab, ba] = [behind(a, b), behind(b, a)];
      let first = true;
      if (ab !== ba) first = ab;
      // Boxes cannot tell: a tube's far half goes under what it holds and
      // its near half over; otherwise the scene's own order stands.
      else if (a.role === "front" || b.role === "back") first = false;
      const [from, to] = first ? [i, j] : [j, i];
      after[from].push(to);
      waits[to]++;
    }
  }
  const done = new Array(n).fill(false);
  const out = [];
  for (let k = 0; k < n; k++) {
    // The earliest part nothing waits on; in a cycle, simply the earliest.
    let pick = -1;
    for (let i = 0; i < n; i++) {
      if (done[i]) continue;
      if (waits[i] === 0) {
        pick = i;
        break;
      }
      if (pick < 0) pick = i;
    }
    done[pick] = true;
    out.push(parts[pick]);
    for (const j of after[pick]) waits[j]--;
  }
  return out;
}
