// SPDX-License-Identifier: AGPL-3.0-only
// Draws a chart's marks as SVG for a given size. Each function returns what
// the interaction layer needs: the points a reader can reach, the bands a
// pointer moves over, and what a tooltip says.

import { MONO, SANS } from "../fonts.js";
import { s, textWidth } from "../dom.js";
import { DASHES, MARKERS } from "./colors.js";
import { arcPath, areaPath, barPath, extent, fitLabels, flow, foldSlices, linePath, pieSlices, stack, truncate, wrapLines } from "./layout.js";
import { axisFormat, formatCompact, formatExact, formatLabel, linear, niceTicks, unitParts } from "./scale.js";

const FONT = {
  title: `500 15px ${SANS}`,
  sub: `400 12.5px ${SANS}`,
  legend: `400 12px ${SANS}`,
  cat: `400 11.5px ${SANS}`,
  tick: `400 11px ${MONO}`,
  big: `500 22px ${SANS}`,
};
const w = (font) => (text) => textWidth(text, FONT[font]);
const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);

const paint = (color) => ({ fill: color });
const ink = (color) => ({ stroke: color });

/** A marker of a line: the shape tells the series apart when color cannot. */
function marker(shape, x, y, color, r = 4) {
  const base = { class: "ak-ring", style: paint(color) };
  switch (shape) {
    case "square":
      return s("rect", { ...base, x: x - r + 0.5, y: y - r + 0.5, width: 2 * r - 1, height: 2 * r - 1, rx: 1 });
    case "diamond":
      return s("path", { ...base, d: `M${x},${y - r - 1}L${x + r + 1},${y}L${x},${y + r + 1}L${x - r - 1},${y}Z` });
    case "up":
      return s("path", { ...base, d: `M${x},${y - r - 1}L${x + r + 1},${y + r - 0.5}H${x - r - 1}Z` });
    case "down":
      return s("path", { ...base, d: `M${x},${y + r + 1}L${x + r + 1},${y - r + 0.5}H${x - r - 1}Z` });
    case "ring":
      return s("circle", { class: "ak-hollow", cx: x, cy: y, r: r - 0.5, style: ink(color) });
    default:
      return s("circle", { ...base, cx: x, cy: y, r });
  }
}

/** The key of a series in the legend: it mirrors the mark. */
function legendKey(type, x, y, color, slot) {
  if (type === "line") {
    return [
      s("path", { class: "ak-line", d: `M${x},${y}H${x + 18}`, style: ink(color), "stroke-dasharray": DASHES[slot] || null }),
      marker(MARKERS[slot], x + 9, y, color, 3),
    ];
  }
  return s("rect", { x: x + 4, y: y - 5, width: 10, height: 10, rx: 2, style: paint(color) });
}

/**
 * The title, the subtitle and the legend. Returns the y where the plot may start.
 */
export function drawHeader(g, m, W, colors) {
  let y = 0;
  const head = s("g", { "aria-hidden": "true" });
  if (m.title) {
    for (const line of wrapLines(m.title, W, w("title"), 2)) {
      head.append(s("text", { class: "ak-t-title", x: 0, y: y + 15, text: line }));
      y += 20;
    }
  }
  if (m.subtitle) {
    head.append(s("text", { class: "ak-t-sub", x: 0, y: y + 14, text: truncate(m.subtitle, W, w("sub")) }));
    y += 19;
  }
  if (y) y += 6;
  const legend = m.legend ?? (m.type !== "pie" && m.series.length > 1);
  if (legend && m.type !== "pie" && m.series.length) {
    const names = m.series.map((sr) => truncate(sr.name, Math.min(W - 30, 220), w("legend")));
    const widths = names.map((name) => 24 + w("legend")(name));
    const { at, rows } = flow(widths, W, 16);
    names.forEach((name, i) => {
      const [x, row] = at[i];
      const cy = y + row * 20 + 10;
      head.append(...[legendKey(m.type === "area" ? "bar" : m.type, x, cy, colors[i].color, colors[i].slot)].flat());
      head.append(s("text", { class: "ak-t-legend", x: x + 24, y: cy + 4, text: name }));
    });
    y += rows * 20 + 6;
  }
  g.append(head);
  return y;
}

function emptyNote(g, x, y, text = "No data") {
  g.append(s("text", { class: "ak-t-sub", x, y, "text-anchor": "middle", text }));
}

/** What a tooltip says about one category: every series, and the total of a stack. */
function tipOf(m, colors, c) {
  const rows = m.series.map((sr, i) => ({ color: colors[i].color, name: sr.name, value: formatExact(sr.data[c], m.unit), index: i }));
  if (m.stacked && m.series.length > 1) {
    const total = m.series.reduce((sum, sr) => sum + (sr.data[c] ?? 0), 0);
    rows.push({ color: null, name: "Total", value: formatExact(total, m.unit), index: -1 });
  }
  return { head: m.labels[c], rows };
}

const pointName = (m, si, c) => `${m.labels[c]}, ${m.series[si].name}: ${formatExact(m.series[si].data[c], m.unit)}`;

/**
 * A unit that is a word ("ms", "users") is said once, on the axis' last
 * tick; on every tick and every bar it would be noise. A sign ("$", "%")
 * stays on each number.
 */
function quiet(unit) {
  const parts = unitParts(unit);
  return parts.suffix.startsWith("\u00a0") ? { prefix: parts.prefix, suffix: "" } : unit;
}

/** The value range a chart's axis must cover. */
function domain(m, stacks) {
  const all = stacks ? stacks.flat(2) : m.series.flatMap((sr) => sr.data);
  const ext = extent(all) ?? [0, 1];
  if (m.type === "line" && m.zero === false) return ext;
  return [Math.min(ext[0], 0), Math.max(ext[1], 0)];
}

/** Whether a bar is one of the dimmed ones beside a highlighted category. */
const dimmed = (m, c) => m.highlight >= 0 && m.highlight !== c;

/**
 * Bars, lines and areas over categories that run left to right.
 * @param {number|null} fillHeight the height to fill, or `null` for the chart's own
 */
export function drawVertical(g, m, W, top, fillHeight, colors) {
  const n = m.labels.length;
  const k = m.series.length;
  const isBar = m.type === "bar";
  const stacked = m.stacked && k > 1;
  const stacks = stacked ? stack(m.series.map((sr) => sr.data), n) : null;
  const [lo, hi] = domain(m, stacks);
  const headroom = 18;

  // The plot's height decides the ticks, the ticks the left margin, the
  // margin the bands, and the bands how the labels sit.
  let plotH = fillHeight === null ? clamp(Math.round(W * 0.46), 180, 380) : Math.max(fillHeight - top - headroom - 24, 60);
  let axis = niceTicks(lo, hi, clamp(Math.floor(plotH / 52), 2, 6));
  const unit = quiet(m.unit);
  const word = unit === m.unit ? "" : unitParts(m.unit).suffix;
  let fmt = axisFormat(axis, unit);
  // The top tick carries the word, so it sets the margin.
  let left = Math.ceil(Math.max(...axis.ticks.map((t, i) => w("tick")(fmt(t) + (i === axis.ticks.length - 1 ? word : ""))))) + 10;

  // Values at the end of each line: room on the right for them.
  const ends = [];
  if (!isBar && !stacked && m.values !== false && n > 1) {
    m.series.forEach((sr, si) => {
      const last = sr.data.findLastIndex((v) => v !== null);
      if (last === n - 1) ends.push({ si, text: formatLabel(sr.data[last], unit) });
    });
  }
  const right = ends.length ? Math.ceil(Math.max(...ends.map((e) => w("tick")(e.text)))) + 12 : 6;

  let band = Math.max((W - left - right) / Math.max(n, 1), 0.5);
  let lab = fitLabels(m.labels, band, w("cat"), { prefer: isBar ? "rotate" : "skip" });
  if (lab.mode === "rotate") {
    // The first turned label reaches left of its band: make room for it.
    const reach = w("cat")(lab.texts[0]) * Math.cos((35 * Math.PI) / 180) - band / 2 + 4;
    if (reach > left) {
      left = Math.ceil(reach);
      band = Math.max((W - left - right) / n, 0.5);
      lab = fitLabels(m.labels, band, w("cat"), { prefer: isBar ? "rotate" : "skip" });
    }
  }
  if (fillHeight !== null) {
    plotH = Math.max(fillHeight - top - headroom - lab.height, 60);
    axis = niceTicks(lo, hi, clamp(Math.floor(plotH / 52), 2, 6));
    fmt = axisFormat(axis, unit);
  }

  // Bars and whether their values fit on them.
  const single = k === 1 || stacked;
  let barW = single ? Math.min(band * 0.62, 40) : Math.min((band * 0.76 - (k - 1) * 2) / k, 28);
  barW = Math.max(barW, Math.min(band, 1));
  const gap = !single && barW >= 3 ? 2 : 0;
  const groupW = single ? barW : k * barW + (k - 1) * gap;
  let barLabels = null;
  if (isBar && m.values !== false && n > 0) {
    const texts = stacked
      ? [Array.from({ length: n }, (_, c) => formatLabel(m.series.reduce((sum, sr) => sum + (sr.data[c] ?? 0), 0), unit))]
      : m.series.map((sr) => sr.data.map((v) => formatLabel(v, unit)));
    const slot = single ? band - 6 : barW + gap - 1;
    const widest = Math.max(...texts.flat().map(w("tick")));
    if (widest <= slot || m.values === true) barLabels = texts;
  }
  const negative = axis.min < 0;
  const below = negative && barLabels ? 14 : 0;

  const x0 = left;
  const x1 = W - right;
  const y0 = top + headroom;
  const y1 = y0 + plotH - below;
  const height = y0 + plotH + lab.height;
  const y = linear(axis.min, axis.max, y1, y0);
  const cx = (c) => x0 + band * (c + 0.5);

  const frame = s("g", { "aria-hidden": "true" });
  for (const t of axis.ticks) {
    const ty = Math.round(y(t)) + 0.5;
    frame.append(s("path", { class: t === 0 ? "ak-base" : "ak-grid", d: `M${x0},${ty}H${x1}` }));
    frame.append(s("text", { class: "ak-t-tick", x: x0 - 8, y: ty + 3.5, "text-anchor": "end", text: fmt(t) + (t === axis.max ? word : "") }));
  }
  const labelY = y0 + plotH + 16;
  lab.texts.forEach((text, c) => {
    if (c % lab.step !== 0 || !text) return;
    // With skipped labels the last shown one must not run off the plot.
    if (lab.mode === "skip" && cx(c) + w("cat")(text) / 2 > W) return;
    if (lab.mode === "rotate") {
      frame.append(s("text", { class: "ak-t-cat", x: cx(c), y: labelY - 4, "text-anchor": "end", transform: `rotate(${lab.angle} ${cx(c)} ${labelY - 4})`, text }));
    } else {
      frame.append(s("text", { class: "ak-t-cat", x: cx(c), y: labelY, "text-anchor": "middle", text }));
    }
  });
  g.append(frame);

  const marks = s("g", { class: "ak-marks", "aria-hidden": "true" });
  const points = [];
  if (!n || !k) {
    emptyNote(marks, (x0 + x1) / 2, (y0 + y1) / 2 + 4);
  } else if (isBar) {
    const zero = y(0);
    for (let c = 0; c < n; c++) {
      // The last segment of a stack on each side of zero carries the rounded end.
      const lastUp = stacked ? m.series.findLastIndex((sr) => (sr.data[c] ?? 0) > 0) : -1;
      const lastDown = stacked ? m.series.findLastIndex((sr) => (sr.data[c] ?? 0) < 0) : -1;
      m.series.forEach((sr, si) => {
        const v = sr.data[c];
        if (v === null) return;
        const bx = stacked || k === 1 ? cx(c) - barW / 2 : cx(c) - groupW / 2 + si * (barW + gap);
        const [from, to] = stacked ? stacks[si][c].map(y) : [zero, y(v)];
        let [ya, yb] = [Math.min(from, to), Math.max(from, to)];
        const up = v >= 0;
        // The gap between segments is ground showing through, not a stroke.
        if (stacked && yb - ya > 3 && si !== (up ? lastUp : lastDown)) up ? (ya += 2) : (yb -= 2);
        const rounded = !stacked || si === (up ? lastUp : lastDown);
        const hgt = Math.max(yb - ya, v === 0 ? 0 : 1);
        if (hgt > 0) {
          marks.append(
            s("path", {
              d: barPath(bx, up ? yb - hgt : ya, barW, hgt, rounded ? 4 : 0, up ? "up" : "down"),
              style: paint(dimmed(m, c) ? "var(--ak-n2)" : colors[si].color),
            }),
          );
        }
        points.push({ s: si, c, x: bx, y: Math.min(ya, yb - hgt), w: barW, h: Math.max(hgt, 2), name: pointName(m, si, c) });
        if (barLabels && !stacked) {
          marks.append(s("text", { class: "ak-t-value", x: bx + barW / 2, y: up ? yb - hgt - 5 : ya + hgt + 12, "text-anchor": "middle", text: barLabels[si][c] }));
        }
      });
      if (barLabels && stacked) {
        const topV = Math.max(0, ...stacks.map((st) => st[c][1]));
        marks.append(s("text", { class: "ak-t-value", x: cx(c), y: y(topV) - 5, "text-anchor": "middle", text: barLabels[0][c] }));
      }
    }
  } else {
    // A filled area is busy enough: it gets markers only when the points are few.
    const showMarkers = n <= (m.type === "area" ? 12 : 24);
    const base = (c) => [cx(c), y(Math.max(axis.min, Math.min(0, axis.max)))];
    const tops = m.series.map((sr, si) => sr.data.map((v, c) => (v === null ? null : [cx(c), y(stacked ? stacks[si][c][1] : v)])));
    if (m.type === "area") {
      // Back to front, so a lower layer never hides the edge of the one above.
      for (let si = k - 1; si >= 0; si--) {
        const floor = stacked && si > 0 ? tops[si].map((p, c) => p && [cx(c), y(stacks[si][c][0])]) : tops[si].map((p, c) => p && base(c));
        marks.append(s("path", { class: "ak-area", d: areaPath(tops[si], floor), style: paint(colors[si].color), "fill-opacity": stacked ? 0.32 : k > 1 ? 0.12 : 0.16 }));
      }
    }
    m.series.forEach((sr, si) => {
      const { color, slot } = colors[si];
      marks.append(s("path", { class: "ak-line", d: linePath(tops[si]), style: ink(color), "stroke-dasharray": (m.type === "line" && DASHES[slot]) || null }));
      const last = sr.data.findLastIndex((v) => v !== null);
      tops[si].forEach((p, c) => {
        if (!p) return;
        // A point with a gap on both sides has no line to show it.
        const alone = !tops[si][c - 1] && !tops[si][c + 1];
        if (showMarkers || alone || c === last) marks.append(marker(m.type === "line" ? MARKERS[slot] : "circle", p[0], p[1], color, showMarkers || alone ? 4 : 3.5));
        points.push({ s: si, c, x: p[0] - 7, y: p[1] - 7, w: 14, h: 14, round: true, name: pointName(m, si, c) });
      });
    });
    // Labels that would sit on each other: the earlier series keeps its own.
    const placed = [];
    for (const e of ends) {
      const p = tops[e.si][n - 1];
      if (!p || placed.some((py) => Math.abs(py - p[1]) < 13)) continue;
      placed.push(p[1]);
      marks.append(s("text", { class: "ak-t-value", x: p[0] + 9, y: p[1] + 3.5, text: e.text }));
    }
    points.tops = tops;
  }
  g.append(marks);

  return {
    height,
    points,
    band: { dir: "x", from: x0, size: band, count: n, cross: isBar ? "band" : "line", span: [y0 - 6, y0 + plotH] },
    tip: (c) => tipOf(m, colors, c),
    anchor: (c, si) => {
      const p = points.find((q) => q.c === c && (si === null || q.s === si)) ?? points.find((q) => q.c === c);
      return p ? [p.x + p.w / 2, p.y + (p.round ? p.h / 2 : 0)] : [cx(c), (y0 + y1) / 2];
    },
    dots: (c) => (isBar ? [] : m.series.map((_, si) => points.tops?.[si][c] && { at: points.tops[si][c], color: colors[si].color }).filter(Boolean)),
  };
}

/** Bars that run left to right, one row per category: the form for long labels. */
export function drawHorizontal(g, m, W, top, fillHeight, colors) {
  const n = m.labels.length;
  const k = m.series.length;
  const stacked = m.stacked && k > 1;
  const single = k === 1 || stacked;
  const stacks = stacked ? stack(m.series.map((sr) => sr.data), n) : null;
  const [lo, hi] = domain(m, stacks);
  const unit = quiet(m.unit);
  const word = unit === m.unit ? "" : unitParts(m.unit).suffix;

  const catW = Math.ceil(Math.min(Math.max(0, ...m.labels.map(w("cat"))), W * 0.34, 200));
  const cats = m.labels.map((l) => truncate(l, catW, w("cat")));
  const axisH = 24;
  const wanted = single ? 30 : Math.max(30, k * 14 + 14);
  const row = fillHeight === null ? wanted : Math.max((fillHeight - top - axisH - 4) / Math.max(n, 1), 1);
  let barH = single ? Math.min(row * 0.58, 18) : Math.min((row * 0.8 - (k - 1) * 2) / k, 14);
  barH = Math.max(barH, Math.min(row, 1));
  const gap = !single && barH >= 3 ? 2 : 0;
  const groupH = single ? barH : k * barH + (k - 1) * gap;

  let texts = null;
  if (m.values !== false && n > 0 && (single ? row >= 14 : barH + gap >= 11)) {
    texts = stacked
      ? [Array.from({ length: n }, (_, c) => formatLabel(m.series.reduce((sum, sr) => sum + (sr.data[c] ?? 0), 0), unit))]
      : m.series.map((sr) => sr.data.map((v) => formatLabel(v, unit)));
  }
  const valW = texts ? Math.ceil(Math.max(...texts.flat().map(w("tick")))) + 8 : 0;
  const negative = lo < 0;
  const x0 = catW + 12 + (negative && !stacked ? valW : 0);
  const x1 = Math.max(W - Math.max(valW, 12), x0 + 20);
  const axis = niceTicks(lo, hi, clamp(Math.floor((x1 - x0) / 84), 2, 6));
  const fmt = axisFormat(axis, unit);
  const x = linear(axis.min, axis.max, x0, x1);
  const y0 = top + 4;
  const plotH = n * row;
  const y1 = y0 + plotH;
  const cy = (c) => y0 + row * (c + 0.5);

  const frame = s("g", { "aria-hidden": "true" });
  for (const t of axis.ticks) {
    const tx = Math.round(x(t)) + 0.5;
    frame.append(s("path", { class: t === 0 ? "ak-base" : "ak-grid", d: `M${tx},${y0}V${y1}` }));
    frame.append(s("text", { class: "ak-t-tick", x: tx, y: y1 + 16, "text-anchor": t === axis.max && word ? "end" : "middle", text: fmt(t) + (t === axis.max ? word : "") }));
  }
  const step = Math.max(1, Math.ceil(13 / row));
  cats.forEach((text, c) => {
    if (c % step === 0 && text) frame.append(s("text", { class: "ak-t-cat", x: catW, y: cy(c) + 4, "text-anchor": "end", text }));
  });
  g.append(frame);

  const marks = s("g", { class: "ak-marks", "aria-hidden": "true" });
  const points = [];
  if (!n || !k) emptyNote(marks, (x0 + x1) / 2, (y0 + Math.max(y1, y0 + 60)) / 2);
  const zero = x(0);
  for (let c = 0; c < n; c++) {
    const lastUp = stacked ? m.series.findLastIndex((sr) => (sr.data[c] ?? 0) > 0) : -1;
    const lastDown = stacked ? m.series.findLastIndex((sr) => (sr.data[c] ?? 0) < 0) : -1;
    m.series.forEach((sr, si) => {
      const v = sr.data[c];
      if (v === null) return;
      const by = single ? cy(c) - barH / 2 : cy(c) - groupH / 2 + si * (barH + gap);
      const [from, to] = stacked ? stacks[si][c].map(x) : [zero, x(v)];
      let [xa, xb] = [Math.min(from, to), Math.max(from, to)];
      const up = v >= 0;
      if (stacked && xb - xa > 3 && si !== (up ? lastUp : lastDown)) up ? (xb -= 2) : (xa += 2);
      const rounded = !stacked || si === (up ? lastUp : lastDown);
      const len = Math.max(xb - xa, v === 0 ? 0 : 1);
      if (len > 0) {
        marks.append(
          s("path", {
            d: barPath(up ? xa : xb - len, by, len, barH, rounded ? 4 : 0, up ? "right" : "left"),
            style: paint(dimmed(m, c) ? "var(--ak-n2)" : colors[si].color),
          }),
        );
      }
      points.push({ s: si, c, x: up ? xa : xb - len, y: by, w: Math.max(len, 2), h: barH, name: pointName(m, si, c) });
      if (texts && !stacked) {
        marks.append(s("text", { class: "ak-t-value", x: up ? xa + len + 6 : xb - len - 6, y: by + barH / 2 + 3.5, "text-anchor": up ? "start" : "end", text: texts[si][c] }));
      }
    });
    if (texts && stacked) {
      const end = Math.max(0, ...stacks.map((st) => st[c][1]));
      marks.append(s("text", { class: "ak-t-value", x: x(end) + 6, y: cy(c) + 3.5, text: texts[0][c] }));
    }
  }
  g.append(marks);

  return {
    height: y1 + axisH,
    points,
    band: { dir: "y", from: y0, size: row, count: n, cross: "band", span: [x0 - 4, x1] },
    tip: (c) => tipOf(m, colors, c),
    anchor: (c, si) => {
      const p = points.find((q) => q.c === c && (si === null || q.s === si)) ?? points.find((q) => q.c === c);
      return p ? [p.x + p.w, p.y + p.h / 2] : [x0, cy(c)];
    },
    dots: () => [],
  };
}

/** A pie or a donut with its parts listed beside it. */
export function drawPie(g, m, W, top, fillHeight) {
  const raw = m.series[0]?.data ?? [];
  const { labels, values, folded } = foldSlices(m.labels, raw.map((v) => v ?? 0), 6);
  const slices = pieSlices(values);
  const total = values.reduce((a, b) => a + b, 0);
  const n = labels.length;
  const wide = W >= 440;
  const rowH = 24;
  const avail = fillHeight === null ? null : Math.max(fillHeight - top, 80);
  let D;
  if (wide) D = Math.min(avail ?? clamp(Math.round(W * 0.36), 180, 280), W * 0.46);
  else D = Math.max(Math.min(W, 240, avail === null ? Infinity : avail - n * rowH - 16), 60);
  const height = top + (wide ? Math.max(D, avail ?? 0, Math.min(n * rowH, D)) : D + 16 + n * rowH);
  const pcx = wide ? D / 2 : W / 2;
  const pcy = top + (wide ? Math.max(D, avail ?? 0) / 2 : D / 2);
  const r1 = D / 2 - 1;
  const r0 = m.donut ? r1 * 0.62 : 0;

  const colorOf = (i) => {
    if (folded && i === n - 1) return "var(--ak-n1)";
    if (m.highlight >= 0) return i === m.highlight ? "var(--ak-s1)" : `var(--ak-n${(i % 3) + 1})`;
    return `var(--ak-s${i + 1})`;
  };
  const share = (v) => {
    if (!(total > 0)) return "–";
    const percent = (v / total) * 100;
    return v > 0 && percent < 0.5 ? "<1%" : `${Math.round(percent)}%`;
  };

  const marks = s("g", { class: "ak-marks" });
  const points = [];
  if (!slices.length) {
    marks.append(s("circle", { class: "ak-grid", cx: pcx, cy: pcy, r: r1 - 0.5, "aria-hidden": "true" }));
    emptyNote(marks, pcx, pcy + 4);
  }
  for (const sl of slices) {
    if (sl.a1 <= sl.a0) continue;
    const d = arcPath(pcx, pcy, r0, r1, sl.a0, sl.a1);
    const el = s("path", { class: "ak-gap", d, style: paint(colorOf(sl.index)) });
    marks.append(el);
    const mid = (sl.a0 + sl.a1) / 2;
    const rm = (r0 + r1) / 2;
    points.push({
      s: 0,
      c: sl.index,
      el,
      d,
      at: [pcx + rm * Math.sin(mid), pcy - rm * Math.cos(mid)],
      name: `${labels[sl.index]}: ${formatExact(values[sl.index], m.unit)}, ${share(values[sl.index])}`,
    });
  }
  if (m.donut && slices.length) {
    marks.append(s("text", { class: "ak-t-big", x: pcx, y: pcy + 4, "text-anchor": "middle", "aria-hidden": "true", text: truncate(formatCompact(total, m.unit), r0 * 1.7, w("big")) }));
    marks.append(s("text", { class: "ak-t-cat", x: pcx, y: pcy + 22, "text-anchor": "middle", "aria-hidden": "true", text: "Total" }));
  }
  g.append(marks);

  // The parts by name, with their value and share: the legend and the labels in one.
  const list = s("g", { "aria-hidden": "true" });
  const lx = wide ? D + 32 : 0;
  const lw = Math.min(W - lx, 360);
  const ly = wide ? pcy - (n * rowH) / 2 : top + D + 16;
  const valueTexts = values.map((v) => formatLabel(v, m.unit));
  const valueW = Math.max(0, ...valueTexts.map(w("tick")));
  labels.forEach((label, i) => {
    const y = ly + i * rowH + rowH / 2;
    if (i > 0) list.append(s("path", { class: "ak-grid", d: `M${lx},${Math.round(y - rowH / 2) + 0.5}H${lx + lw}` }));
    list.append(s("rect", { x: lx, y: y - 5, width: 10, height: 10, rx: 2, style: paint(colorOf(i)) }));
    list.append(s("text", { class: "ak-t-legend", x: lx + 18, y: y + 4, text: truncate(label, lw - 18 - valueW - 60, w("legend")) }));
    list.append(s("text", { class: "ak-t-tick", x: lx + lw - 48, y: y + 4, "text-anchor": "end", text: valueTexts[i] }));
    list.append(s("text", { class: "ak-t-value", x: lx + lw, y: y + 4, "text-anchor": "end", text: share(values[i]) }));
  });
  g.append(list);

  return {
    height,
    points,
    band: null,
    tip: (c) => ({ head: labels[c], rows: [{ color: colorOf(c), name: share(values[c]), value: formatExact(values[c], m.unit), index: 0 }] }),
    anchor: (c) => points.find((p) => p.c === c)?.at ?? [pcx, pcy],
    dots: () => [],
    table: { labels, values },
  };
}
