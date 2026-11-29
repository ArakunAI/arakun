// SPDX-License-Identifier: AGPL-3.0-only
// The scene vocabulary: what a frame function returns. Same names and
// argument shapes as the Rhai scenes of the Isometric tab, so those port
// line by line. Shapes are plain values: every modifier returns a changed
// copy, as in Rhai, so a shape can be pushed twice with different looks.
//
// World axes: x runs down-right on screen, y down-left, z up.

import { FILL_NAMES, INK_NAMES, parseHex } from "../palette.js";
import { textWidth } from "./text.js";

const BIG = 3.0e38;
const NO_CLIP = { min: [-BIG, -BIG, -BIG], max: [BIG, BIG, BIG] };

/** cos 30°: how much of x and y shows across the screen at rest. */
export const C30 = Math.sqrt(3) / 2;

function num(v, what) {
  if (typeof v !== "number" || !Number.isFinite(v)) {
    throw new Error(`${what}: expected a number, got ${describe(v)}`);
  }
  return v;
}

function nums(a, n, what) {
  if (!Array.isArray(a) || a.length !== n) {
    throw new Error(`${what} takes ${n} numbers, got ${describe(a)}`);
  }
  return a.map((v) => num(v, what));
}

const v3 = (a, what = "a point [x, y, z]") => nums(a, 3, what);

function describe(v) {
  if (Array.isArray(v)) return `[${v.length} values]`;
  if (v === null) return "null";
  if (typeof v === "string") return `"${v}"`;
  if (typeof v === "number") return String(v);
  return typeof v;
}

/** A face flat things lie on. */
export class Face {
  constructor(kind, at) {
    this.kind = kind;
    this.at = at;
  }
}

/** The horizontal plane at this z; `a` is x, `b` is y. */
export const top = (z) => new Face("top", num(z, "top(z)"));
/** The vertical plane at this y, facing down-left; `a` is x, `b` is z. */
export const left = (y) => new Face("left", num(y, "left(y)"));
/** The vertical plane at this x, facing down-right; `a` is y, `b` is z. */
export const right = (x) => new Face("right", num(x, "right(x)"));

function face(f, what) {
  if (!(f instanceof Face)) throw new Error(`${what}: the first argument is top(z), left(y) or right(x)`);
  return f;
}

const FLAT = new Set(["plate", "disc", "line", "decal"]);
const BODY = new Set(["ellipsoid", "decal"]);

export class Shape {
  /**
   * @param {string} kind
   * @param {object} g the shape's own numbers
   */
  constructor(kind, g) {
    this.kind = kind;
    this.g = g;
    this._accent = false;
    this._dark = false;
    this._mid = false;
    /** @type {number[]|null} a color of its own, 0..1 */
    this._color = null;
    /** @type {string|{ custom: number[] }|null} */
    this._fill = null;
    /** @type {string|null} `null` draws no outline */
    this._ink = FLAT.has(kind) ? "mute" : "edge";
    this._sideInk = undefined;
    this._dashed = false;
    this._flow = 0;
    this._alpha = 1;
    this._clip = NO_CLIP;
    this._layer = null;
    this._fixed = false;
    this._merge = null;
  }

  _with(change) {
    const copy = Object.create(Shape.prototype);
    Object.assign(copy, this, change);
    return copy;
  }

  /** Accent tones (solids, plates) or solid accent (discs, text). */
  accent() {
    return this._with({ _accent: true, _ink: this._ink === "edge" ? "accent" : this._ink });
  }

  /** A color of its own, `"#rrggbb"`. */
  color(hex) {
    const c = parseHex(hex);
    const flat = this.kind === "plate" || this.kind === "disc";
    return this._with({ _color: c, _fill: flat ? { custom: c } : this._fill });
  }

  /** Mid gray tones: fur, stone. */
  mid() {
    const flat = this.kind === "plate" || this.kind === "disc";
    return this._with({ _mid: true, _fill: flat && !this._fill ? "mid_top" : this._fill });
  }

  /** Dark tones with volume: rubber, a mask. */
  dark() {
    const flat = this.kind === "plate" || this.kind === "disc";
    return this._with({ _dark: true, _fill: flat && !this._fill ? "dark_top" : this._fill });
  }

  /** The fill of plates, discs, decals and cards, by name. */
  fill(name) {
    const tone = FILL_NAMES[name];
    if (!tone) throw new Error(`no fill "${name}": ${Object.keys(FILL_NAMES).join(", ")}`);
    return this._with({ _fill: tone });
  }

  /** The outline: `edge`, `mute`, `accent`, `accent_mute` or `none`. */
  ink(name) {
    return this._with({ _ink: inkOf(name) });
  }

  /** The outline of side and bottom edges only. */
  side_ink(name) {
    return this._with({ _sideInk: inkOf(name) });
  }

  dashed() {
    return this._with({ _dashed: true });
  }

  /** Dashes that have travelled `f` dash periods along the line. */
  flow(f) {
    return this._with({ _flow: num(f, "flow(f)"), _dashed: true });
  }

  /** Stays put on screen when the camera moves. */
  fixed() {
    return this._with({ _fixed: true });
  }

  /** On a label: 0..1 of its leader drawn, from the text toward the thing. */
  reveal(r) {
    if (this.kind !== "label") throw new Error("reveal() is for labels");
    return this._with({ g: { ...this.g, reveal: num(r, "reveal(r)") } });
  }

  alpha(a) {
    return this._with({ _alpha: Math.min(Math.max(num(a, "alpha(a)"), 0), 1) });
  }

  /**
   * Kept so ported scenes run. With a depth buffer a fading shape never
   * shows its own back edges, so there is nothing left for a layer to do.
   */
  layer(n) {
    return this._with({ _layer: num(n, "layer(n)") });
  }

  /** Cuts away what lies below `z`. */
  clip_above(z) {
    return this._with({ _clip: { min: [-BIG, -BIG, num(z, "clip_above(z)")], max: NO_CLIP.max } });
  }

  /** Cuts away what lies outside the world box `min`..`max`. */
  clip(min, max) {
    return this._with({ _clip: { min: v3(min), max: v3(max) } });
  }

  _body(what) {
    if (!BODY.has(this.kind)) throw new Error(`${what} works on ellipsoids and their decals`);
  }

  /** Turns a body about the world's up axis through its center. */
  yaw(deg) {
    this._body("yaw()");
    const d = num(deg, "yaw(deg)");
    return this._with({ g: { ...this.g, axes: this.g.axes.map((a) => yawed(a, d)) } });
  }

  /** Tilts a body so its own z axis runs along `dir`. */
  orient(dir) {
    this._body("orient()");
    const to = v3(dir, "orient(dir)");
    return this._with({ g: { ...this.g, axes: this.g.axes.map((a) => turnOnto(a, [0, 0, 1], to)) } });
  }

  /** The world point at `local` in a body's own axes (1 = its radius). */
  at(local) {
    this._body("at()");
    const l = v3(local, "at(local)");
    const [a, b, d] = this.g.axes;
    return [0, 1, 2].map((i) => this.g.c[i] + a[i] * l[0] + b[i] * l[1] + d[i] * l[2]);
  }

  /**
   * A patch painted on a body around its local direction `dir`:
   * `[lon0, lat0, lon1, lat1]` degrees, corners rounded `r` degrees.
   */
  decal(dir, rect, r = 0) {
    this._body("decal()");
    const d = new Shape("decal", {
      c: this.g.c,
      axes: this.g.axes,
      dir: v3(dir, "decal(dir, …)"),
      rect: nums(rect, 4, "[lon0, lat0, lon1, lat1]"),
      r: num(r, "decal(…, r)"),
    });
    d._clip = this._clip;
    return d;
  }

  /** Shapes pushed with the same id draw as one body, with one outline. */
  merge(id) {
    return this._with({ _merge: Math.max(Math.floor(num(id, "merge(id)")), 0) });
  }

  // camelCase for those who prefer it.
  sideInk(name) {
    return this.side_ink(name);
  }
  clipAbove(z) {
    return this.clip_above(z);
  }
}

function inkOf(name) {
  if (!INK_NAMES.includes(name)) throw new Error(`no ink "${name}": ${INK_NAMES.join(", ")}`);
  return name === "none" ? null : name;
}

// ---- solids ---------------------------------------------------------------

/** A box from corner `min` with `size` `[w, d, h]`; `r` rounds its vertical edges. */
export function slab(min, size, r = 0) {
  return new Shape("slab", {
    min: v3(min, "slab(min, …)"),
    size: v3(size, "slab(…, size) [w, d, h]"),
    r: num(r, "slab(…, r)"),
  });
}

/** An upright cylinder standing on `base`, the center of its bottom. */
export function cylinder(base, r, h) {
  return new Shape("cylinder", {
    base: v3(base, "cylinder(base, …)"),
    r: num(r, "cylinder(…, r, …)"),
    h: num(h, "cylinder(…, h)"),
  });
}

function tubeOf(part, base, r, inner, h) {
  const s = new Shape("tube", {
    base: v3(base, "tube(base, …)"),
    r: num(r, "tube(…, r, …)"),
    inner: num(inner, "tube(…, inner, …)"),
    h: num(h, "tube(…, h)"),
    part,
  });
  // The hollow's floor line is a detail, as it was on the old far half.
  if (part !== "front") s._sideInk = "mute";
  return s;
}

/** An open-topped tube: rim, hollow, floor, walls. */
export const tube = (base, r, inner, h) => tubeOf("whole", base, r, inner, h);
/**
 * The old far half of a tube. Depth is real now, so this draws the whole
 * tube and a `tube_front` with the same numbers only passes on its outline.
 */
export const tube_back = (base, r, inner, h) => tubeOf("back", base, r, inner, h);
export const tube_front = (base, r, inner, h) => tubeOf("front", base, r, inner, h);

// ---- organic bodies ---------------------------------------------------------

/** A body centered on `c` with radii `[rx, ry, rz]` along its own axes. */
export function ellipsoid(c, r) {
  const [rx, ry, rz] = v3(r, "ellipsoid(…, [rx, ry, rz])");
  return new Shape("ellipsoid", {
    c: v3(c, "ellipsoid(c, …)"),
    axes: [
      [rx, 0, 0],
      [0, ry, 0],
      [0, 0, rz],
    ],
  });
}

export function sphere(c, r) {
  num(r, "sphere(…, r)");
  return ellipsoid(c, [r, r, r]);
}

/** A soft contact shadow on the ground under `c` (soft style only). */
export function shadow(c, r, alpha) {
  return new Shape("shadow", {
    c: v3(c, "shadow(c, …)"),
    r: nums(r, 2, "shadow(…, [rx, ry], …)"),
    alpha: num(alpha, "shadow(…, alpha)"),
  });
}

// ---- flat things ------------------------------------------------------------

/** A rounded rectangle `[a0, b0, a1, b1]` on a face; outline only unless filled. */
export function plate(f, rect, r = 0) {
  return new Shape("plate", {
    face: face(f, "plate"),
    rect: nums(rect, 4, "a rect [a0, b0, a1, b1]"),
    r: num(r, "plate(…, r)"),
  });
}

/** A circle on a face; outline only unless filled. */
export function disc(f, c, r) {
  return new Shape("disc", {
    face: face(f, "disc"),
    c: nums(c, 2, "a center [a, b]"),
    r: num(r, "disc(…, r)"),
  });
}

/** A polyline in the world. */
export function line(points) {
  if (!Array.isArray(points)) throw new Error("line(points): points are [x, y, z] arrays");
  return new Shape("line", { points: points.map((p) => v3(p, "points are [x, y, z] arrays")) });
}

// ---- text -------------------------------------------------------------------

/** Text facing the viewer, vertically centered on `at`; `align` 0, 0.5 or 1. */
export function text(at, s, size, align = 0) {
  return new Shape("text", {
    at: v3(at, "text(at, …)"),
    text: String(s),
    size: num(size, "text(…, size)"),
    align: num(align, "text(…, align)"),
  });
}

/** A callout: a dot on `from`, a level leader `length` long, then the text. */
export function label(from, length, s, size = 9) {
  return new Shape("label", {
    from: v3(from, "label(from, …)"),
    length: num(length, "label(…, length, …)"),
    text: String(s),
    size: num(size, "label(…, size)"),
    reveal: 1,
  });
}

/** A rounded panel flat on the screen from its top-left `at`. */
export function card(at, size, r = 0) {
  return new Shape("card", {
    at: v3(at, "card(at, …)"),
    size: nums(size, 2, "a size [w, h]"),
    r: num(r, "card(…, r)"),
  });
}

// ---- camera -----------------------------------------------------------------

/** Where the frame looks. Push one per frame; the last one wins. */
export function camera(focus, zoom) {
  return new Shape("camera", {
    focus: v3(focus, "camera(focus, …)"),
    zoom: Math.max(num(zoom, "camera(…, zoom)"), 0.05),
  });
}

/** The ground point that shows at screen `(sx, sy)` in the resting view. */
export function at_screen(sx, sy) {
  const x = num(sx, "at_screen(sx, …)") / C30;
  const y = num(sy, "at_screen(…, sy)") * 2;
  return [(x + y) / 2, (y - x) / 2, 0];
}

/** How wide `text` sets at `size`, for layout. */
export function text_width(s, size) {
  return textWidth(String(s), num(size, "text_width(…, size)"));
}

// ---- turning bodies -----------------------------------------------------------

const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
];
const scale = (a, k) => [a[0] * k, a[1] * k, a[2] * k];
const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
function unit(a) {
  const l = Math.max(Math.hypot(a[0], a[1], a[2]), 1e-9);
  return [a[0] / l, a[1] / l, a[2] / l];
}

function yawed(v, deg) {
  const a = (deg * Math.PI) / 180;
  const [s, c] = [Math.sin(a), Math.cos(a)];
  return [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]];
}

/** `v` under the rotation that turns `from` onto `to` (Rodrigues). */
export function turnOnto(v, from, to) {
  const f = unit(from);
  const t = unit(to);
  let k = cross(f, t);
  const s = Math.hypot(k[0], k[1], k[2]);
  const c = dot(f, t);
  if (s < 1e-6) return c > 0 ? v : scale(v, -1);
  k = scale(k, 1 / s);
  return add(add(scale(v, c), scale(cross(k, v), s)), scale(k, dot(k, v) * (1 - c)));
}

/**
 * A frame's return value as a flat list: nested arrays are flattened,
 * `null` and `undefined` skipped.
 * @returns {Shape[]}
 */
export function flatten(value, out = []) {
  if (value === null || value === undefined) return out;
  if (Array.isArray(value)) {
    for (const v of value) flatten(v, out);
    return out;
  }
  if (value instanceof Shape) {
    out.push(value);
    return out;
  }
  throw new Error(`a scene returns shapes, not ${describe(value)}`);
}
