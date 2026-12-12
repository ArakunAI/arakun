// SPDX-License-Identifier: AGPL-3.0-only
// The ink lines of each shape, as world polylines. Creases (a top's rim, a
// sharp corner) are fixed; silhouettes of round things (a cylinder's two
// sides, a body's outline) are found for the view, exactly, each frame.
// The depth buffer then hides what is behind something, so every line is
// given whole.

import { plane } from "./resolve.js";

const TAU = Math.PI * 2;
const RAD = Math.PI / 180;

/** Points of a circle `center + cos·u + sin·v`, flat `[x, y, z, …]`. */
function ring(center, u, v, n) {
  const out = new Array(n * 3);
  for (let i = 0; i < n; i++) {
    const a = (i / n) * TAU;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    out[i * 3] = center[0] + c * u[0] + s * v[0];
    out[i * 3 + 1] = center[1] + c * u[1] + s * v[1];
    out[i * 3 + 2] = center[2] + c * u[2] + s * v[2];
  }
  return out;
}

/** How many segments a circle of radius `r` world units gets. */
export function segments(r) {
  return Math.min(Math.max(Math.ceil(r * 2.4 / 4) * 4, 16), 72);
}

/**
 * A rounded rectangle `[a0, b0, a1, b1]` as a closed loop of `[a, b]`
 * pairs, flat. Corners are arcs of `r`.
 */
export function roundedRect([a0, b0, a1, b1], r) {
  if (r <= 1e-3) return [a1, b1, a0, b1, a0, b0, a1, b0];
  const n = Math.min(Math.max(Math.ceil(r * 0.7) + 2, 3), 14);
  const out = [];
  const corners = [
    [a1 - r, b1 - r, 0],
    [a0 + r, b1 - r, 90],
    [a0 + r, b0 + r, 180],
    [a1 - r, b0 + r, 270],
  ];
  for (const [ca, cb, start] of corners) {
    for (let i = 0; i <= n; i++) {
      const a = (start + (i * 90) / n) * RAD;
      out.push(ca + r * Math.cos(a), cb + r * Math.sin(a));
    }
  }
  return out;
}

/** Lifts a loop of `[a, b]` pairs onto a plane. */
function onPlane(loop, p) {
  const out = new Array((loop.length / 2) * 3);
  for (let i = 0, j = 0; i < loop.length; i += 2, j += 3) {
    out[j] = p.origin[0] + loop[i] * p.e1[0] + loop[i + 1] * p.e2[0];
    out[j + 1] = p.origin[1] + loop[i] * p.e1[1] + loop[i + 1] * p.e2[1];
    out[j + 2] = p.origin[2] + loop[i] * p.e1[2] + loop[i + 1] * p.e2[2];
  }
  return out;
}

const flatZ = (z) => ({ origin: [0, 0, z], e1: [1, 0, 0], e2: [0, 1, 0] });

const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
function unit(a) {
  const l = Math.max(Math.hypot(a[0], a[1], a[2]), 1e-9);
  return [a[0] / l, a[1] / l, a[2] / l];
}
const apply = (rows, v) => [dot(rows[0], v), dot(rows[1], v), dot(rows[2], v)];

/** A body's point for the unit-sphere direction `q`. */
function bodyPoint(d, q) {
  const [a, b, e] = d.axes;
  return [
    d.c[0] + a[0] * q[0] + b[0] * q[1] + e[0] * q[2],
    d.c[1] + a[1] * q[0] + b[1] * q[1] + e[1] * q[2],
    d.c[2] + a[2] * q[0] + b[2] * q[1] + e[2] * q[2],
  ];
}

/**
 * A body's outline for a view: the great circle of its unit sphere whose
 * points are edge-on to the viewer. Returns unit-sphere directions.
 */
export function silhouette(d, back, n = 96) {
  // A point q faces the viewer by the sign of q · A⁻¹ back.
  const m = unit(apply(d.inv, back));
  const e1 = unit(cross(m, Math.abs(m[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0]));
  const e2 = cross(m, e1);
  const out = [];
  for (let i = 0; i < n; i++) {
    const a = (i / n) * TAU;
    const [c, s] = [Math.cos(a), Math.sin(a)];
    out.push([e1[0] * c + e2[0] * s, e1[1] * c + e2[1] * s, e1[2] * c + e2[2] * s]);
  }
  return out;
}

/** Whether the sight line through `p` passes through body `d`. */
function covers(d, p, back) {
  const q = apply(d.inv, [p[0] - d.c[0], p[1] - d.c[1], p[2] - d.c[2]]);
  const v = apply(d.inv, back);
  const [vv, qv, qq] = [dot(v, v), dot(q, v), dot(q, q)];
  return qv * qv - vv * (qq - 1) > 1e-4 * vv;
}

/** The frame a decal's longitudes and latitudes are measured in. */
export function decalFrame(dir) {
  const q0 = unit(dir);
  const up = Math.abs(q0[2]) > 0.95 ? [0, 1, 0] : [0, 0, 1];
  const east = unit(cross(up, q0));
  return { q0, east, north: cross(q0, east) };
}

/** The unit-sphere direction at `lon`, `lat` degrees of a decal's frame. */
export function decalPoint(f, lon, lat) {
  const [lo, la] = [lon * RAD, lat * RAD];
  const [x, y, z] = [Math.cos(la) * Math.cos(lo), Math.cos(la) * Math.sin(lo), Math.sin(la)];
  return unit([
    f.q0[0] * x + f.east[0] * y + f.north[0] * z,
    f.q0[1] * x + f.east[1] * y + f.north[1] * z,
    f.q0[2] * x + f.east[2] * y + f.north[2] * z,
  ]);
}

/** A decal's edge as `[lon, lat]` pairs: a rounded rectangle in degrees. */
export function decalBoundary([l0, b0, l1, b1], r) {
  r = Math.max(Math.min(r, (l1 - l0) / 2, (b1 - b0) / 2), 0);
  const out = [];
  const corners = [
    [l1 - r, b0 + r, -90],
    [l1 - r, b1 - r, 0],
    [l0 + r, b1 - r, 90],
    [l0 + r, b0 + r, 180],
  ];
  for (const [cx, cy, start] of corners) {
    for (let i = 0; i <= 8; i++) {
      const a = (start + (i * 90) / 8) * RAD;
      out.push([cx + r * Math.cos(a), cy + r * Math.sin(a)]);
    }
  }
  return out;
}

/**
 * Calls `emit(points, closed, side)` for every line of a resolved shape.
 * `side` marks the edges below the top outline, which `side_ink` colors.
 * @param {object} d a resolved shape
 * @param {{ right: number[], back: number[] }} view
 * @param {(points: number[], closed: boolean, side: boolean) => void} emit
 * @param {object[]} [group] the other bodies merged with this one
 */
export function outline(d, view, emit, group = null) {
  switch (d.kind) {
    case "slab": {
      const rect = [d.lo[0], d.lo[1], d.hi[0], d.hi[1]];
      const loop = roundedRect(rect, d.r);
      emit(onPlane(loop, flatZ(d.hi[2])), true, false);
      if (d.flat) return;
      emit(onPlane(loop, flatZ(d.lo[2])), true, true);
      const post = (x, y) => emit([x, y, d.hi[2], x, y, d.lo[2]], false, true);
      if (d.r < 0.5) {
        // Sharp enough to read as edges: all four corners.
        const k = d.r * (1 - Math.SQRT1_2);
        post(d.lo[0] + k, d.lo[1] + k);
        post(d.hi[0] - k, d.lo[1] + k);
        post(d.hi[0] - k, d.hi[1] - k);
        post(d.lo[0] + k, d.hi[1] - k);
      } else {
        // Round corners: only where the wall turns away from the viewer.
        const [rx, ry] = unit([view.right[0], view.right[1], 0]);
        for (const s of [1, -1]) {
          const cx = s * rx >= 0 ? d.hi[0] - d.r : d.lo[0] + d.r;
          const cy = s * ry >= 0 ? d.hi[1] - d.r : d.lo[1] + d.r;
          post(cx + s * rx * d.r, cy + s * ry * d.r);
        }
      }
      return;
    }
    case "cylinder":
    case "tube": {
      const n = segments(d.r);
      const [u, v] = [
        [d.r, 0, 0],
        [0, d.r, 0],
      ];
      emit(ring([d.c[0], d.c[1], d.z1], u, v, n), true, false);
      if (d.kind === "tube" && d.inner > 0) {
        const m = segments(d.inner);
        const [ui, vi] = [
          [d.inner, 0, 0],
          [0, d.inner, 0],
        ];
        emit(ring([d.c[0], d.c[1], d.z1], ui, vi, m), true, false);
        emit(ring([d.c[0], d.c[1], d.z0], ui, vi, m), true, "floor");
      }
      if (d.flat) return;
      emit(ring([d.c[0], d.c[1], d.z0], u, v, n), true, true);
      const [rx, ry] = unit([view.right[0], view.right[1], 0]);
      for (const s of [1, -1]) {
        const [x, y] = [d.c[0] + s * rx * d.r, d.c[1] + s * ry * d.r];
        emit([x, y, d.z1, x, y, d.z0], false, true);
      }
      return;
    }
    case "plate":
      emit(onPlane(roundedRect(d.rect, d.r), plane(d.face)), true, false);
      return;
    case "disc": {
      const p = plane(d.face);
      const center = [0, 1, 2].map((i) => p.origin[i] + d.c[0] * p.e1[i] + d.c[1] * p.e2[i]);
      emit(ring(center, p.e1.map((x) => x * d.r), p.e2.map((x) => x * d.r), segments(d.r)), true, false);
      return;
    }
    case "line":
      for (const part of d.parts) emit(part.flat(), false, false);
      return;
    case "ellipsoid": {
      const pts = silhouette(d, view.back).map((q) => bodyPoint(d, q));
      const others = group?.filter((o) => o !== d) ?? [];
      if (others.length === 0) {
        emit(pts.flat(), true, true);
        return;
      }
      // One outline for the merged body: drop what another member covers.
      const keep = pts.map((p) => !others.some((o) => covers(o, p, view.back)));
      if (keep.every(Boolean)) {
        emit(pts.flat(), true, true);
        return;
      }
      const n = pts.length;
      const start = keep.findIndex((k, i) => k && !keep[(i + n - 1) % n]);
      if (start < 0) return;
      let run = [];
      for (let j = 0; j <= n; j++) {
        const i = (start + j) % n;
        if (j < n && keep[i]) {
          run.push(...pts[i]);
        } else {
          if (run.length > 3) emit(run, false, true);
          run = [];
        }
      }
      return;
    }
    case "decal": {
      const f = decalFrame(d.dir);
      const pts = decalBoundary(d.rect, d.r).map(([lon, lat]) => bodyPoint(d, decalPoint(f, lon, lat)));
      emit(pts.flat(), true, false);
      return;
    }
    default:
  }
}
