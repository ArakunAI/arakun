// SPDX-License-Identifier: AGPL-3.0-only
// One frame's shapes, made ready to draw: clipped, the two halves of an old
// tube joined, merged bodies grouped, text and the camera set aside. The
// renderer, the bounds and the SVG export all start from this.

import { outline } from "./outline.js";
import { resolve } from "./resolve.js";

/**
 * @typedef {{ s: import("./shapes.js").Shape, d: object, order: number, outerInk?: string|null, group?: object[] }} Item
 */

/**
 * @param {import("./shapes.js").Shape[]} shapes a frame, flattened
 * @returns {{ items: Item[], texts: Item[], camera: { focus: number[], zoom: number }|null }}
 */
export function prepare(shapes) {
  const items = [];
  const texts = [];
  const tubes = new Map();
  const groups = new Map();
  let camera = null;
  shapes.forEach((s, order) => {
    if (s.kind === "camera") {
      camera = s.g;
      return;
    }
    const d = resolve(s);
    if (!d) return;
    const item = { s, d, order };
    if (d.kind === "text" || d.kind === "label" || d.kind === "card") {
      texts.push(item);
      return;
    }
    if (d.kind === "tube") {
      const key = `${s.g.base}|${s.g.r}|${s.g.inner}|${s.g.h}`;
      const first = tubes.get(key);
      if (first && s.g.part === "front") {
        // The near half of a tube already drawn: only its outline is news.
        first.outerInk = s._sideInk === undefined ? s._ink : s._sideInk;
        return;
      }
      tubes.set(key, item);
    }
    if (d.kind === "ellipsoid" && s._merge !== null) {
      let group = groups.get(s._merge);
      if (!group) groups.set(s._merge, (group = []));
      group.push(d);
      item.group = group;
    }
    items.push(item);
  });
  return { items, texts, camera };
}

/**
 * The ink of one of a shape's lines, or `null` for none. `side` is what
 * `outline` passed: false for the top outline, true for side and bottom
 * edges, `"floor"` for the line around a tube's floor.
 */
export function inkFor(item, side) {
  const s = item.s;
  const sides = s._sideInk === undefined ? s._ink : s._sideInk;
  if (!side) return s._ink;
  if (item.d.kind !== "tube") return sides;
  if (side === "floor") return sides;
  return item.outerInk === undefined ? s._ink : item.outerInk;
}

/**
 * Where a frame's world shapes land in a view: their bounds on screen (in
 * screen units) and in the world. `null` when the frame draws no shape.
 * @param {Item[]} items
 * @param {ReturnType<import("./camera.js").makeView>} view
 */
export function extent(items, view) {
  let screen = null;
  let box = null;
  for (const item of items) {
    if (item.s._fixed) continue;
    outline(item.d, view, (pts) => {
      for (let i = 0; i < pts.length; i += 3) {
        const p = [pts[i], pts[i + 1], pts[i + 2]];
        const [x, y] = view.su(p);
        screen = grow(screen, [x, y, x, y]);
        if (!box) box = { min: [...p], max: [...p] };
        for (let k = 0; k < 3; k++) {
          box.min[k] = Math.min(box.min[k], p[k]);
          box.max[k] = Math.max(box.max[k], p[k]);
        }
      }
    }, item.group);
  }
  return screen ? { screen, box } : null;
}

/** The union of two rects `[x0, y0, x1, y1]`; either may be null. */
export function grow(a, b) {
  if (!a) return b ? [...b] : null;
  if (!b) return a;
  return [Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.max(a[2], b[2]), Math.max(a[3], b[3])];
}
