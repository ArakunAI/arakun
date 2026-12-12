// SPDX-License-Identifier: AGPL-3.0-only
// From a shape as the scene wrote it to what is left to draw: clips are
// applied here, in world space, so a box cut by `clip_above` is simply a
// shorter box with a real top, and nothing downstream needs clip planes.

const EPS = 1e-3;

/** The plane of a face: `origin + a·e1 + b·e2`, and the axes it spans. */
export function plane(face) {
  switch (face.kind) {
    case "top":
      return { origin: [0, 0, face.at], e1: [1, 0, 0], e2: [0, 1, 0], n: [0, 0, 1], axes: [2, 0, 1] };
    case "left":
      return { origin: [0, face.at, 0], e1: [1, 0, 0], e2: [0, 0, 1], n: [0, 1, 0], axes: [1, 0, 2] };
    default:
      return { origin: [face.at, 0, 0], e1: [0, 1, 0], e2: [0, 0, 1], n: [1, 0, 0], axes: [0, 1, 2] };
  }
}

/** A rect on a face cut to a clip box, or null when nothing is left. */
function clipFlat(face, [a0, b0, a1, b1], c) {
  const [n, a, b] = plane(face).axes;
  if (face.at < c.min[n] || face.at > c.max[n]) return null;
  const r = [
    Math.max(a0, c.min[a]),
    Math.max(b0, c.min[b]),
    Math.min(a1, c.max[a]),
    Math.min(b1, c.max[b]),
  ];
  return r[2] - r[0] > EPS && r[3] - r[1] > EPS ? r : null;
}

/** The part of segment a→b inside a box (Liang–Barsky), or null. */
function clipSegment(a, b, c) {
  let [t0, t1] = [0, 1];
  for (let i = 0; i < 3; i++) {
    const d = b[i] - a[i];
    if (Math.abs(d) < 1e-12) {
      if (a[i] < c.min[i] || a[i] > c.max[i]) return null;
      continue;
    }
    let lo = (c.min[i] - a[i]) / d;
    let hi = (c.max[i] - a[i]) / d;
    if (lo > hi) [lo, hi] = [hi, lo];
    t0 = Math.max(t0, lo);
    t1 = Math.min(t1, hi);
    if (t0 > t1) return null;
  }
  const at = (t) => [0, 1, 2].map((i) => a[i] + (b[i] - a[i]) * t);
  return [t0 <= 0 ? a : at(t0), t1 >= 1 ? b : at(t1)];
}

function clipLine(points, c) {
  const parts = [];
  let run = null;
  for (let i = 0; i + 1 < points.length; i++) {
    const seg = clipSegment(points[i], points[i + 1], c);
    if (!seg) {
      run = null;
      continue;
    }
    if (run && seg[0] === points[i]) run.push(seg[1]);
    else parts.push((run = [seg[0], seg[1]]));
    // Cut short: the next piece starts a new run.
    if (seg[1] !== points[i + 1]) run = null;
  }
  return parts;
}

const inside = (p, c) => [0, 1, 2].every((i) => p[i] >= c.min[i] && p[i] <= c.max[i]);

const cross = (a, b) => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

/**
 * A⁻¹ for the matrix whose columns are a body's axes, as rows. `null` for
 * a body squashed flat.
 */
export function inverseAxes([a, b, d]) {
  const det = dot(a, cross(b, d));
  if (Math.abs(det) < 1e-6) return null;
  const k = 1 / det;
  return [cross(b, d), cross(d, a), cross(a, b)].map((r) => [r[0] * k, r[1] * k, r[2] * k]);
}

/**
 * What is left of a shape to draw, or `null`. Text keeps its shape; the
 * camera is read elsewhere.
 * @param {import("./shapes.js").Shape} s
 */
export function resolve(s) {
  if (s._alpha <= 0) return null;
  const g = s.g;
  const c = s._clip;
  switch (s.kind) {
    case "slab": {
      const lo = g.min.map((v, i) => Math.max(v, c.min[i]));
      const hi = g.min.map((v, i) => Math.min(v + g.size[i], c.max[i]));
      // A box clipped to no height is gone; one drawn flat on purpose
      // keeps its top.
      const squashed = g.size[2] > 0 && hi[2] - lo[2] <= EPS;
      if (hi[0] - lo[0] <= EPS || hi[1] - lo[1] <= EPS || hi[2] - lo[2] < 0 || squashed) return null;
      const r = Math.max(Math.min(g.r, (hi[0] - lo[0]) / 2, (hi[1] - lo[1]) / 2), 0);
      return { kind: "slab", lo, hi, r, flat: hi[2] - lo[2] <= EPS };
    }
    case "cylinder": {
      const z0 = Math.max(g.base[2], c.min[2]);
      const z1 = Math.min(g.base[2] + g.h, c.max[2]);
      if (z1 < z0 || (g.h > 0 && z1 - z0 <= EPS) || g.r <= 0) return null;
      return { kind: "cylinder", c: [g.base[0], g.base[1]], r: g.r, z0, z1, flat: z1 - z0 <= EPS };
    }
    case "tube": {
      if (g.r <= 0 || g.h <= 0) return null;
      const inner = Math.min(Math.max(g.inner, 0), g.r);
      return { kind: "tube", c: [g.base[0], g.base[1]], r: g.r, inner, z0: g.base[2], z1: g.base[2] + g.h };
    }
    case "plate": {
      const rect = clipFlat(g.face, g.rect, c);
      if (!rect) return null;
      const r = Math.max(Math.min(g.r, (rect[2] - rect[0]) / 2, (rect[3] - rect[1]) / 2), 0);
      return { kind: "plate", face: g.face, rect, r };
    }
    case "disc": {
      // A disc shows whole or not at all.
      const whole = [g.c[0] - g.r, g.c[1] - g.r, g.c[0] + g.r, g.c[1] + g.r];
      const cut = clipFlat(g.face, whole, c);
      if (g.r <= 0 || !cut || cut.some((v, i) => v !== whole[i])) return null;
      return { kind: "disc", face: g.face, c: g.c, r: g.r };
    }
    case "line": {
      const parts = c.min[0] < -1e38 && c.min[1] < -1e38 && c.min[2] < -1e38 && c.max[0] > 1e38 && c.max[1] > 1e38 && c.max[2] > 1e38
        ? [g.points]
        : clipLine(g.points, c);
      const kept = parts.filter((p) => p.length > 1);
      return kept.length ? { kind: "line", parts: kept } : null;
    }
    case "ellipsoid": {
      const inv = inverseAxes(g.axes);
      return inv ? { kind: "ellipsoid", c: g.c, axes: g.axes, inv } : null;
    }
    case "decal": {
      const inv = inverseAxes(g.axes);
      return inv ? { kind: "decal", c: g.c, axes: g.axes, inv, dir: g.dir, rect: g.rect, r: g.r } : null;
    }
    case "shadow":
      return g.alpha > 0 && g.r[0] > 0 && g.r[1] > 0 ? { kind: "shadow", c: g.c, r: g.r, alpha: g.alpha } : null;
    case "text":
      return inside(g.at, c) ? { kind: "text", ...g } : null;
    case "label":
      return { kind: "label", ...g };
    case "card":
      return { kind: "card", ...g };
    default:
      return null;
  }
}
