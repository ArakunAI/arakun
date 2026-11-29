// SPDX-License-Identifier: AGPL-3.0-only
// The motion helpers every artifact kind shares. Pure functions: a frame at
// the same time always gives the same numbers, so captures are repeatable.

/**
 * CSS `cubic-bezier(x1, y1, x2, y2)`: the progress at time `t` in 0..1.
 */
export function cubicBezier(x1, y1, x2, y2, t) {
  t = clamp(t, 0, 1);
  const bez = (a, b, s) => 3 * a * s * (1 - s) ** 2 + 3 * b * s * s * (1 - s) + s ** 3;
  const dbez = (a, b, s) =>
    3 * a * (1 - s) ** 2 + 6 * (b - a) * s * (1 - s) + 3 * (1 - b) * s * s;
  let s = t;
  for (let i = 0; i < 8; i++) {
    const d = dbez(x1, x2, s);
    if (Math.abs(d) < 1e-6) break;
    s = clamp(s - (bez(x1, x2, s) - t) / d, 0, 1);
  }
  // Newton can stall on flat stretches: finish with bisection.
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 30; i++) {
    const x = bez(x1, x2, s);
    if (Math.abs(x - t) < 1e-7) break;
    if (x < t) lo = s;
    else hi = s;
    s = (lo + hi) / 2;
  }
  return bez(y1, y2, s);
}

const EASINGS = {
  linear: (x) => clamp(x, 0, 1),
  out: (x) => cubicBezier(0.23, 1, 0.32, 1, x),
  in_out: (x) => cubicBezier(0.77, 0, 0.175, 1, x),
};

/** An easing at `x` (0..1): `"out"`, `"in_out"` or `"linear"`. */
export function ease(name, x) {
  const f = EASINGS[name];
  if (!f) throw new Error(`no easing "${name}": out, in_out, linear`);
  return f(num(x, "ease"));
}

/**
 * A value held at the first key before it and at the last after it, eased
 * between keys by the easing of the key it leaves.
 * Keys are `[time, value]` or `[time, value, "easing"]`.
 */
export function keyed(t, keys) {
  if (!Array.isArray(keys)) throw new Error("keyed(t, keys): keys is a list of [time, value]");
  if (keys.length === 0) return 0;
  for (const k of keys) {
    if (!Array.isArray(k) || k.length < 2) {
      throw new Error('a key is [time, value] or [time, value, "easing"]');
    }
  }
  if (t <= keys[0][0]) return keys[0][1];
  for (let i = 0; i + 1 < keys.length; i++) {
    const [t0, v0, e] = keys[i];
    const [t1, v1] = keys[i + 1];
    if (t <= t1) {
      const q = t1 > t0 ? (t - t0) / (t1 - t0) : 1;
      return v0 + (v1 - v0) * ease(e ?? "linear", q);
    }
  }
  return keys[keys.length - 1][1];
}

/** 0 before `a`, 1 after `b`, linear between. */
export function progress(t, a, b) {
  if (b > a) return clamp((t - a) / (b - a), 0, 1);
  return t >= b ? 1 : 0;
}

export function lerp(a, b, x) {
  return a + (b - a) * x;
}

export function clamp(x, lo, hi) {
  return Math.min(Math.max(x, lo), hi);
}

/**
 * The point `u` (0..1) of the way along a polyline, by length.
 * @param {number[][]} points
 */
export function along(points, u) {
  if (!Array.isArray(points) || points.length === 0) return [0, 0, 0];
  const len = (a, b) => Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
  let total = 0;
  for (let i = 0; i + 1 < points.length; i++) total += len(points[i], points[i + 1]);
  if (total <= 0) return [...points[0]];
  let left = clamp(u, 0, 1) * total;
  for (let i = 0; i + 1 < points.length; i++) {
    const a = points[i];
    const b = points[i + 1];
    const l = len(a, b);
    if (left <= l) {
      const q = l > 0 ? left / l : 0;
      return [0, 1, 2].map((k) => a[k] + (b[k] - a[k]) * q);
    }
    left -= l;
  }
  return [...points[points.length - 1]];
}

/**
 * Where a row of `count` things `size` wide and `step` apart starts so it
 * sits centered in `total`.
 */
export function centered(count, size, step, total) {
  return (total - (Math.max(count - 1, 0) * step + size)) / 2;
}

function num(v, what) {
  if (typeof v !== "number" || Number.isNaN(v)) throw new Error(`${what}: expected a number`);
  return v;
}
