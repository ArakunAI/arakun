// SPDX-License-Identifier: AGPL-3.0-only
// The meshes behind the shapes. Most shapes are a unit geometry made once
// and stretched by the mesh's matrix (every box, cylinder, disc and body);
// the rest are cached by the numbers that shape them, so a playing scene
// reuses GPU buffers from frame to frame.

import { BufferGeometry, Float32BufferAttribute } from "three";
import { decalBoundary, decalFrame, decalPoint, roundedRect } from "./outline.js";

const TAU = Math.PI * 2;

/** Collects triangles with a normal and a height (0 foot, 1 top) per vertex. */
class Builder {
  constructor() {
    this.p = [];
    this.n = [];
    this.h = [];
    this.i = [];
  }
  vertex(x, y, z, nx, ny, nz, h = z) {
    this.p.push(x, y, z);
    this.n.push(nx, ny, nz);
    this.h.push(0, h);
    return this.p.length / 3 - 1;
  }
  tri(a, b, c) {
    this.i.push(a, b, c);
  }
  quad(a, b, c, d) {
    this.i.push(a, b, c, a, c, d);
  }
  build() {
    const g = new BufferGeometry();
    g.setAttribute("position", new Float32BufferAttribute(this.p, 3));
    g.setAttribute("normal", new Float32BufferAttribute(this.n, 3));
    g.setAttribute("uv", new Float32BufferAttribute(this.h, 2));
    g.setIndex(this.i);
    g.computeBoundingSphere();
    return g;
  }
}

/** A flat convex loop of `[x, y]` pairs at height `z`, facing up or down. */
function cap(b, loop, z, up) {
  const n = loop.length / 2;
  let [cx, cy] = [0, 0];
  for (let i = 0; i < n; i++) {
    cx += loop[i * 2] / n;
    cy += loop[i * 2 + 1] / n;
  }
  const nz = up ? 1 : -1;
  const center = b.vertex(cx, cy, z, 0, 0, nz, z);
  const first = b.p.length / 3;
  for (let i = 0; i < n; i++) b.vertex(loop[i * 2], loop[i * 2 + 1], z, 0, 0, nz, z);
  for (let i = 0; i < n; i++) {
    const [a, c] = [first + i, first + ((i + 1) % n)];
    if (up) b.tri(center, a, c);
    else b.tri(center, c, a);
  }
}

/**
 * Upright walls along a loop between z 0 and 1. `normals` gives each loop
 * point its outward direction, or null for flat walls with sharp corners.
 * `inward` turns the walls to face the loop's inside.
 */
function walls(b, loop, normals, inward = false) {
  const n = loop.length / 2;
  const s = inward ? -1 : 1;
  for (let i = 0; i < n; i++) {
    const j = (i + 1) % n;
    const [x0, y0, x1, y1] = [loop[i * 2], loop[i * 2 + 1], loop[j * 2], loop[j * 2 + 1]];
    let n0;
    let n1;
    if (normals) {
      n0 = [normals[i * 2] * s, normals[i * 2 + 1] * s];
      n1 = [normals[j * 2] * s, normals[j * 2 + 1] * s];
    } else {
      // The loop runs counterclockwise seen from above: outside is to its right.
      const l = Math.hypot(x1 - x0, y1 - y0) || 1;
      n0 = n1 = [((y1 - y0) / l) * s, (-(x1 - x0) / l) * s];
    }
    const a = b.vertex(x0, y0, 0, n0[0], n0[1], 0);
    const c = b.vertex(x1, y1, 0, n1[0], n1[1], 0);
    const d = b.vertex(x1, y1, 1, n1[0], n1[1], 0);
    const e = b.vertex(x0, y0, 1, n0[0], n0[1], 0);
    if (inward) b.quad(a, e, d, c);
    else b.quad(a, c, d, e);
  }
}

function circle(r, n) {
  const loop = [];
  const normals = [];
  for (let i = 0; i < n; i++) {
    const a = (i / n) * TAU;
    loop.push(r * Math.cos(a), r * Math.sin(a));
    normals.push(Math.cos(a), Math.sin(a));
  }
  return { loop, normals };
}

/** The unit cube from the origin: any sharp box. */
function box() {
  const b = new Builder();
  const loop = [1, 1, 0, 1, 0, 0, 1, 0];
  walls(b, loop, null);
  cap(b, loop, 1, true);
  cap(b, loop, 0, false);
  return b.build();
}

/** A `w` × `d` box with corners rounded `r`, one unit tall. */
function roundedBox(w, d, r) {
  const b = new Builder();
  const loop = roundedRect([0, 0, w, d], r);
  // Each point's outward direction: from its corner's center.
  const normals = [];
  for (let i = 0; i < loop.length; i += 2) {
    const cx = Math.min(Math.max(loop[i], r), w - r);
    const cy = Math.min(Math.max(loop[i + 1], r), d - r);
    const l = Math.hypot(loop[i] - cx, loop[i + 1] - cy) || 1;
    normals.push((loop[i] - cx) / l, (loop[i + 1] - cy) / l);
  }
  walls(b, loop, normals);
  cap(b, loop, 1, true);
  cap(b, loop, 0, false);
  return b.build();
}

function cylinder() {
  const b = new Builder();
  const { loop, normals } = circle(1, 64);
  walls(b, loop, normals);
  cap(b, loop, 1, true);
  cap(b, loop, 0, false);
  return b.build();
}

/** A unit tube: outer wall, the hollow's wall and the rim between them. */
function tube(inner) {
  const b = new Builder();
  const out = circle(1, 64);
  const hole = circle(inner, 64);
  walls(b, out.loop, out.normals);
  walls(b, hole.loop, hole.normals, true);
  for (let i = 0; i < 64; i++) {
    const j = (i + 1) % 64;
    const v = (l, k) => b.vertex(l[k * 2], l[k * 2 + 1], 1, 0, 0, 1);
    b.quad(v(hole.loop, i), v(out.loop, i), v(out.loop, j), v(hole.loop, j));
  }
  cap(b, out.loop, 0, false);
  return b.build();
}

/** A rounded rectangle `w` × `h` in the xy plane, for plates. */
function roundedPlate(w, h, r) {
  const b = new Builder();
  cap(b, roundedRect([0, 0, w, h], r), 0, true);
  return b.build();
}

function disc() {
  const b = new Builder();
  cap(b, circle(1, 64).loop, 0, true);
  return b.build();
}

function sphere() {
  const b = new Builder();
  const [nu, nv] = [48, 28];
  for (let j = 0; j <= nv; j++) {
    const lat = (j / nv - 0.5) * Math.PI;
    for (let i = 0; i <= nu; i++) {
      const lon = (i / nu) * TAU;
      const [x, y, z] = [Math.cos(lat) * Math.cos(lon), Math.cos(lat) * Math.sin(lon), Math.sin(lat)];
      b.vertex(x, y, z, x, y, z, 0.5 + z / 2);
    }
  }
  for (let j = 0; j < nv; j++) {
    for (let i = 0; i < nu; i++) {
      const a = j * (nu + 1) + i;
      b.quad(a, a + 1, a + nu + 2, a + nu + 1);
    }
  }
  return b.build();
}

/**
 * A decal: the patch of the unit sphere inside its boundary, as rings
 * shrinking to its middle so every vertex lies on the sphere.
 */
function decal(dir, rect, r) {
  const b = new Builder();
  const f = decalFrame(dir);
  const edge = decalBoundary(rect, r);
  const mid = [(rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2];
  const rings = 8;
  const n = edge.length;
  // A hair above the body, so the patch never sinks under its facets.
  const lift = 1.004;
  const at = (lon, lat) => {
    const q = decalPoint(f, lon, lat);
    return b.vertex(q[0] * lift, q[1] * lift, q[2] * lift, q[0], q[1], q[2], 0.5 + q[2] / 2);
  };
  const center = at(mid[0], mid[1]);
  let prev = null;
  for (let k = 1; k <= rings; k++) {
    const s = k / rings;
    const row = edge.map(([lon, lat]) => at(mid[0] + (lon - mid[0]) * s, mid[1] + (lat - mid[1]) * s));
    for (let i = 0; i < n; i++) {
      const j = (i + 1) % n;
      if (prev) {
        b.quad(prev[i], row[i], row[j], prev[j]);
        b.quad(prev[j], row[j], row[i], prev[i]);
      } else {
        b.tri(center, row[i], row[j]);
        b.tri(center, row[j], row[i]);
      }
    }
    prev = row;
  }
  return b.build();
}

const round = (v) => Math.round(v * 1000) / 1000;

/**
 * Geometries by what shapes them. Unit ones live for the page; the rest are
 * kept while recently used and disposed after, so a size that animates
 * does not pile up buffers.
 */
export class GeometryCache {
  constructor(limit = 600) {
    this.limit = limit;
    this.fixed = new Map();
    this.sized = new Map();
  }

  _unit(name, make) {
    let g = this.fixed.get(name);
    if (!g) this.fixed.set(name, (g = make()));
    return g;
  }

  _sized(key, make) {
    let g = this.sized.get(key);
    if (g) {
      // Move to the fresh end.
      this.sized.delete(key);
    } else {
      g = make();
      if (this.sized.size >= this.limit) {
        const [old, stale] = this.sized.entries().next().value;
        this.sized.delete(old);
        stale.dispose();
      }
    }
    this.sized.set(key, g);
    return g;
  }

  box() {
    return this._unit("box", box);
  }
  cylinder() {
    return this._unit("cylinder", cylinder);
  }
  disc() {
    return this._unit("disc", disc);
  }
  sphere() {
    return this._unit("sphere", sphere);
  }
  roundedBox(w, d, r) {
    [w, d, r] = [round(w), round(d), round(r)];
    return this._sized(`box:${w}:${d}:${r}`, () => roundedBox(w, d, r));
  }
  tube(inner) {
    inner = round(inner);
    return this._sized(`tube:${inner}`, () => tube(inner));
  }
  roundedPlate(w, h, r) {
    [w, h, r] = [round(w), round(h), round(r)];
    return this._sized(`plate:${w}:${h}:${r}`, () => roundedPlate(w, h, r));
  }
  decal(dir, rect, r) {
    const key = `decal:${[...dir, ...rect, r].map(round).join(":")}`;
    return this._sized(key, () => decal(dir, rect, r));
  }

  dispose() {
    for (const g of [...this.fixed.values(), ...this.sized.values()]) g.dispose();
    this.fixed.clear();
    this.sized.clear();
  }
}
