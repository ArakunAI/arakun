// SPDX-License-Identifier: AGPL-3.0-only
// The node shapes: how much room each needs around its text, its outline
// as an SVG path around (0, 0), and where an edge meets it. Numbers only.

/** How far a parallelogram leans and a flag is notched. */
const SKEW = 12;
const NOTCH = 14;
/** The height of the ellipse that caps a database. */
const CAP = 7;
const MIN_W = 64;
const MIN_H = 38;

/**
 * The size of a node whose text block is `tw` × `th`.
 * @returns {{ w: number, h: number }}
 */
export function sizeFor(shape, tw, th) {
  let w = tw + 32;
  let h = th + 20;
  if (shape === "circle") {
    const d = Math.max(Math.hypot(tw, th) + 18, 46);
    return { w: d, h: d };
  }
  if (shape === "diamond") {
    // The text box sits inside the rhombus: w/W + h/H = 1 at its corners.
    w = tw + th * 1.2 + 36;
    h = th + tw * 0.32 + 26;
    return { w: Math.max(w, 84), h: Math.max(h, 56) };
  }
  if (shape === "hexagon") w += h * 0.5;
  else if (shape === "stadium") w += h * 0.3;
  else if (shape === "database") h += CAP * 2;
  else if (shape === "flag") w += NOTCH * 0.6;
  else if (shape === "subroutine") w += 12;
  else if (shape.startsWith("parallelogram") || shape.startsWith("trapezoid")) w += SKEW;
  return { w: Math.max(w, MIN_W), h: Math.max(h, MIN_H) };
}

/** Where the text's center sits, relative to the node's. */
export function textOffset(shape) {
  if (shape === "database") return [0, CAP * 0.6];
  if (shape === "flag") return [NOTCH * 0.3, 0];
  return [0, 0];
}

const n = (v) => Math.round(v * 100) / 100;

function rounded(hx, hy, r) {
  r = Math.min(r, hx, hy);
  return (
    `M${n(-hx + r)} ${n(-hy)}H${n(hx - r)}A${r} ${r} 0 0 1 ${n(hx)} ${n(-hy + r)}V${n(hy - r)}` +
    `A${r} ${r} 0 0 1 ${n(hx - r)} ${n(hy)}H${n(-hx + r)}A${r} ${r} 0 0 1 ${n(-hx)} ${n(hy - r)}` +
    `V${n(-hy + r)}A${r} ${r} 0 0 1 ${n(-hx + r)} ${n(-hy)}Z`
  );
}

const poly = (points) => `M${points.map(([x, y]) => `${n(x)} ${n(y)}`).join("L")}Z`;

/**
 * The outline of a `w` × `h` node around its center.
 * @returns {{ d: string, detail?: string }} `detail` is drawn without fill
 */
export function outline(shape, w, h) {
  const [hx, hy] = [w / 2, h / 2];
  switch (shape) {
    case "round":
      return { d: rounded(hx, hy, 12) };
    case "stadium":
      return { d: rounded(hx, hy, hy) };
    case "circle":
      return { d: rounded(hx, hy, Math.min(hx, hy)) };
    case "diamond":
      return { d: poly([[0, -hy], [hx, 0], [0, hy], [-hx, 0]]) };
    case "hexagon": {
      const m = hy / 2;
      return { d: poly([[-hx + m, -hy], [hx - m, -hy], [hx, 0], [hx - m, hy], [-hx + m, hy], [-hx, 0]]) };
    }
    case "parallelogram":
      return { d: poly([[-hx + SKEW, -hy], [hx, -hy], [hx - SKEW, hy], [-hx, hy]]) };
    case "parallelogram-alt":
      return { d: poly([[-hx, -hy], [hx - SKEW, -hy], [hx, hy], [-hx + SKEW, hy]]) };
    case "trapezoid":
      return { d: poly([[-hx + SKEW, -hy], [hx - SKEW, -hy], [hx, hy], [-hx, hy]]) };
    case "trapezoid-alt":
      return { d: poly([[-hx, -hy], [hx, -hy], [hx - SKEW, hy], [-hx + SKEW, hy]]) };
    case "flag":
      return { d: poly([[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy], [-hx + NOTCH, 0]]) };
    case "database": {
      const top = -hy + CAP;
      return {
        d:
          `M${n(-hx)} ${n(top)}A${n(hx)} ${CAP} 0 0 1 ${n(hx)} ${n(top)}V${n(hy - CAP)}` +
          `A${n(hx)} ${CAP} 0 0 1 ${n(-hx)} ${n(hy - CAP)}Z`,
        detail: `M${n(-hx)} ${n(top)}A${n(hx)} ${CAP} 0 0 0 ${n(hx)} ${n(top)}`,
      };
    }
    case "subroutine":
      return { d: rounded(hx, hy, 2), detail: `M${n(-hx + 8)} ${n(-hy)}V${n(hy)}M${n(hx - 8)} ${n(-hy)}V${n(hy)}` };
    default:
      return { d: rounded(hx, hy, 6) };
  }
}

/**
 * How far the outline is from the center along `axis` ("x" or "y") on
 * the `sign` side, `off` away from the center line: where an edge that
 * runs along that axis touches the node.
 */
export function reach(shape, w, h, axis, off = 0, sign = 1) {
  const [hx, hy] = [w / 2, h / 2];
  const [along, across] = axis === "x" ? [hx, hy] : [hy, hx];
  const o = Math.min(Math.abs(off), across);
  switch (shape) {
    case "circle":
      return Math.sqrt(Math.max(along * along - o * o, 0));
    case "diamond":
      return along * (1 - o / across);
    case "hexagon": {
      const m = hy / 2;
      if (axis === "x") return hx - (m * o) / hy;
      return o <= hx - m ? hy : (hy * (hx - o)) / m;
    }
    case "stadium":
      if (axis === "x") return hx - hy + Math.sqrt(Math.max(hy * hy - o * o, 0));
      return o <= hx - hy ? hy : Math.sqrt(Math.max(hy * hy - (o - (hx - hy)) ** 2, 0));
    case "flag":
      return axis === "x" && sign < 0 ? hx - NOTCH * (1 - o / hy) : along;
    case "parallelogram":
    case "parallelogram-alt":
    case "trapezoid":
    case "trapezoid-alt":
      return axis === "x" ? hx - SKEW / 2 : along;
    default:
      return along;
  }
}
