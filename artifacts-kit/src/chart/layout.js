// SPDX-License-Identifier: AGPL-3.0-only
// Where a chart's parts go: label fitting, stacks, bar and arc outlines.
// Pure: text widths come in as a `measure(text)` function.

/** `text` cut to `maxWidth` with an ellipsis. An empty string when not even one letter fits. */
export function truncate(text, maxWidth, measure) {
  text = String(text);
  if (measure(text) <= maxWidth) return text;
  let [lo, hi] = [0, text.length - 1];
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (measure(`${text.slice(0, mid).trimEnd()}…`) <= maxWidth) lo = mid;
    else hi = mid - 1;
  }
  return lo > 0 ? `${text.slice(0, lo).trimEnd()}…` : "";
}

/** `text` on at most `maxLines` lines of `maxWidth`; the last one is cut when there is more. */
export function wrapLines(text, maxWidth, measure, maxLines = 2) {
  const words = String(text).split(/\s+/).filter(Boolean);
  const lines = [];
  let line = "";
  for (let i = 0; i < words.length; i++) {
    const next = line ? `${line} ${words[i]}` : words[i];
    if (!line || measure(next) <= maxWidth) {
      line = next;
      continue;
    }
    if (lines.length === maxLines - 1) {
      line = `${line} ${words.slice(i).join(" ")}`;
      break;
    }
    lines.push(line);
    line = words[i];
  }
  if (line) lines.push(line);
  return lines.map((l) => truncate(l, maxWidth, measure));
}

const ROTATE = (35 * Math.PI) / 180;

/**
 * How category labels sit under bands of `band` pixels: flat when they fit,
 * turned when there are few, else every `step`-th one. Long labels are cut.
 * `prefer: "skip"` skips rather than turns when at least every third stays.
 * @returns {{ mode: "flat"|"rotate"|"skip", step: number, texts: string[], height: number, angle: number }}
 */
export function fitLabels(labels, band, measure, { lineHeight = 14, maxWidth = 112, gap = 10, prefer = "rotate" } = {}) {
  const n = labels.length;
  if (!n) return { mode: "flat", step: 1, texts: [], height: 0, angle: 0 };
  const widest = (texts) => texts.reduce((m, t) => Math.max(m, measure(t)), 0);
  const full = labels.map(String);
  if (widest(full) + gap <= band) return { mode: "flat", step: 1, texts: full, height: lineHeight + 8, angle: 0 };
  const cut = full.map((t) => truncate(t, maxWidth, measure));
  const step = Math.max(1, Math.ceil((widest(cut) + gap) / Math.max(band, 0.5)));
  // Points along a line read as a run: every second or third name is enough.
  if (prefer === "skip" && step <= 3) return { mode: "skip", step, texts: cut, height: lineHeight + 8, angle: 0 };
  // Turned labels need the band to be at least a line high along the axis.
  if (n <= 16 && band >= (lineHeight + 2) / Math.sin(ROTATE) - 6) {
    const height = Math.ceil(widest(cut) * Math.sin(ROTATE) + lineHeight * Math.cos(ROTATE)) + 8;
    return { mode: "rotate", step: 1, texts: cut, height, angle: -35 };
  }
  return { mode: "skip", step, texts: cut, height: lineHeight + 8, angle: 0 };
}

/**
 * Stacks series on each other: positives up from zero, negatives down.
 * @param {(number|null)[][]} rows one array of values per series
 * @returns {[number, number][][]} per series, per category: where it starts and ends
 */
export function stack(rows, count) {
  const up = new Array(count).fill(0);
  const down = new Array(count).fill(0);
  return rows.map((data) =>
    Array.from({ length: count }, (_, i) => {
      const v = data[i] ?? 0;
      const from = v >= 0 ? up[i] : down[i];
      if (v >= 0) up[i] += v;
      else down[i] += v;
      return [from, from + v];
    }),
  );
}

/** The least and most of everything given, ignoring gaps. `null` when there is nothing. */
export function extent(values) {
  let [lo, hi] = [Infinity, -Infinity];
  for (const v of values) {
    if (v === null || v === undefined || !Number.isFinite(v)) continue;
    if (v < lo) lo = v;
    if (v > hi) hi = v;
  }
  return lo <= hi ? [lo, hi] : null;
}

const f = (v) => String(Math.round(v * 100) / 100);

/**
 * A bar from its base to its data end, rounded only at the data end.
 * `end` is the side the value points to.
 * @param {"up"|"down"|"left"|"right"} end
 */
export function barPath(x, y, w, h, radius, end) {
  const r = Math.max(0, Math.min(radius, w / 2, h / 2, end === "up" || end === "down" ? h : w));
  const [x1, y1] = [x + w, y + h];
  if (r < 0.5) return `M${f(x)},${f(y)}H${f(x1)}V${f(y1)}H${f(x)}Z`;
  switch (end) {
    case "up":
      return `M${f(x)},${f(y1)}V${f(y + r)}Q${f(x)},${f(y)} ${f(x + r)},${f(y)}H${f(x1 - r)}Q${f(x1)},${f(y)} ${f(x1)},${f(y + r)}V${f(y1)}Z`;
    case "down":
      return `M${f(x)},${f(y)}V${f(y1 - r)}Q${f(x)},${f(y1)} ${f(x + r)},${f(y1)}H${f(x1 - r)}Q${f(x1)},${f(y1)} ${f(x1)},${f(y1 - r)}V${f(y)}Z`;
    case "right":
      return `M${f(x)},${f(y)}H${f(x1 - r)}Q${f(x1)},${f(y)} ${f(x1)},${f(y + r)}V${f(y1 - r)}Q${f(x1)},${f(y1)} ${f(x1 - r)},${f(y1)}H${f(x)}Z`;
    default:
      return `M${f(x1)},${f(y)}H${f(x + r)}Q${f(x)},${f(y)} ${f(x)},${f(y + r)}V${f(y1 - r)}Q${f(x)},${f(y1)} ${f(x + r)},${f(y1)}H${f(x1)}Z`;
  }
}

/** A line through points; a `null` point lifts the pen. */
export function linePath(points) {
  let d = "";
  let pen = false;
  for (const p of points) {
    if (!p) {
      pen = false;
      continue;
    }
    d += `${pen ? "L" : "M"}${f(p[0])},${f(p[1])}`;
    pen = true;
  }
  return d;
}

/**
 * The outlines of filled runs between two lines: `top` and `base` are point
 * lists of the same length, with `null` where the series has a gap.
 */
export function areaPath(top, base) {
  let d = "";
  let run = [];
  const close = () => {
    if (run.length) {
      const back = run.map((i) => base[i]).reverse();
      d += `${linePath(run.map((i) => top[i]))}${back.map((p) => `L${f(p[0])},${f(p[1])}`).join("")}Z`;
    }
    run = [];
  };
  top.forEach((p, i) => (p && base[i] ? run.push(i) : close()));
  close();
  return d;
}

/**
 * The shares of a pie. Angles are radians from twelve o'clock, clockwise.
 * @returns {{ index: number, value: number, share: number, a0: number, a1: number }[]}
 */
export function pieSlices(values) {
  const clean = values.map((v) => (Number.isFinite(v) && v > 0 ? v : 0));
  const total = clean.reduce((a, b) => a + b, 0);
  if (!(total > 0)) return [];
  let angle = 0;
  return clean.map((value, index) => {
    const a0 = angle;
    angle += (value / total) * Math.PI * 2;
    return { index, value, share: value / total, a0, a1: angle };
  });
}

/**
 * A pie reads up to about six parts. With more, the smallest fold into one
 * "Other" at the end; the kept ones stay in the order given.
 * @returns {{ labels: string[], values: number[], folded: number }}
 */
export function foldSlices(labels, values, max = 6) {
  if (values.length <= max) return { labels: [...labels], values: [...values], folded: 0 };
  const order = values.map((v, i) => [v ?? 0, i]).sort((a, b) => b[0] - a[0] || a[1] - b[1]);
  const keep = new Set(order.slice(0, max - 1).map(([, i]) => i));
  const kept = values.map((_, i) => i).filter((i) => keep.has(i));
  const other = values.reduce((sum, v, i) => (keep.has(i) ? sum : sum + (v ?? 0)), 0);
  return {
    labels: [...kept.map((i) => labels[i]), "Other"],
    values: [...kept.map((i) => values[i]), other],
    folded: values.length - kept.length,
  };
}

/** A ring segment (or a wedge when `r0` is 0) between two angles. */
export function arcPath(cx, cy, r0, r1, a0, a1) {
  const at = (r, a) => [cx + r * Math.sin(a), cy - r * Math.cos(a)];
  // A full circle has no start and end to draw between: two halves.
  if (a1 - a0 >= Math.PI * 2 - 1e-6) {
    const mid = a0 + Math.PI;
    return arcPath(cx, cy, r0, r1, a0, mid) + arcPath(cx, cy, r0, r1, mid, a0 + Math.PI * 2 - 1e-4);
  }
  const large = a1 - a0 > Math.PI ? 1 : 0;
  const [p0, p1] = [at(r1, a0), at(r1, a1)];
  if (r0 <= 0) return `M${f(cx)},${f(cy)}L${f(p0[0])},${f(p0[1])}A${f(r1)},${f(r1)} 0 ${large} 1 ${f(p1[0])},${f(p1[1])}Z`;
  const [q0, q1] = [at(r0, a1), at(r0, a0)];
  return (
    `M${f(p0[0])},${f(p0[1])}A${f(r1)},${f(r1)} 0 ${large} 1 ${f(p1[0])},${f(p1[1])}` +
    `L${f(q0[0])},${f(q0[1])}A${f(r0)},${f(r0)} 0 ${large} 0 ${f(q1[0])},${f(q1[1])}Z`
  );
}

/**
 * Lays items of known widths out in rows, left to right.
 * @returns {{ at: [number, number][], rows: number }} each item's column offset and row
 */
export function flow(widths, maxWidth, gap) {
  const at = [];
  let [x, row] = [0, 0];
  for (const w of widths) {
    if (x > 0 && x + w > maxWidth) {
      x = 0;
      row += 1;
    }
    at.push([x, row]);
    x += w + gap;
  }
  return { at, rows: widths.length ? row + 1 : 0 };
}

/** The category a pointer at `x` is over, for bands that start at `x0`. */
export function bandAt(x, x0, band, count) {
  if (count <= 0 || band <= 0) return -1;
  return Math.max(0, Math.min(count - 1, Math.floor((x - x0) / band)));
}
