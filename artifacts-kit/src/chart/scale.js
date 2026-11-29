// SPDX-License-Identifier: AGPL-3.0-only
// Numbers for a chart: round axis ticks and how a value is written. Pure, so
// the tests run without a browser.

/** The round step (1, 2 or 5 times a power of ten) that cuts `span` into about `count` parts. */
export function niceStep(span, count = 5) {
  const raw = span / Math.max(count, 1);
  if (!(raw > 0) || !Number.isFinite(raw)) return 1;
  const pow = 10 ** Math.floor(Math.log10(raw));
  const f = raw / pow;
  return (f <= 1 ? 1 : f <= 2 ? 2 : f <= 5 ? 5 : 10) * pow;
}

const tidy = (v) => Number(v.toPrecision(12));

/**
 * Round ticks that cover `min`..`max`. Equal ends (one point, all zero) still
 * give an axis: it grows to include zero, or to 0..1.
 * @returns {{ ticks: number[], min: number, max: number, step: number }}
 */
export function niceTicks(min, max, count = 5) {
  if (!Number.isFinite(min) || !Number.isFinite(max)) [min, max] = [0, 1];
  if (min > max) [min, max] = [max, min];
  if (min === max) {
    if (min === 0) max = 1;
    else if (min > 0) min = 0;
    else max = 0;
  }
  const step = niceStep(max - min, count);
  const lo = Math.floor(min / step + 1e-9);
  const hi = Math.ceil(max / step - 1e-9);
  const ticks = [];
  for (let i = lo; i <= hi; i++) ticks.push(tidy(i * step));
  return { ticks, min: tidy(lo * step), max: tidy(hi * step), step };
}

/** How many decimals a step needs: 0.25 needs two, 5 none. */
export function decimalsOf(step) {
  const text = String(tidy(Math.abs(step)));
  if (text.includes("e-")) return Number(text.split("e-")[1]);
  const dot = text.indexOf(".");
  return dot < 0 ? 0 : text.length - dot - 1;
}

/**
 * A unit as what goes before and after the number: `"$"` leads, `"%"` follows
 * closely, a word (`"ms"`, `"users"`) follows after a space.
 * @param {string|{ prefix?: string, suffix?: string }|null|undefined} unit
 */
export function unitParts(unit) {
  if (unit && typeof unit === "object") return { prefix: String(unit.prefix ?? ""), suffix: String(unit.suffix ?? "") };
  const text = unit === null || unit === undefined ? "" : String(unit).trim();
  if (!text) return { prefix: "", suffix: "" };
  if (/^[$€£¥₹]/.test(text)) return { prefix: text, suffix: "" };
  if (/^[%‰°×x]$/.test(text)) return { prefix: "", suffix: text };
  // A space that does not break: the unit stays with its number.
  return { prefix: "", suffix: `\u00a0${text}` };
}

/** `1234567.5` with two decimals is `"1,234,567.50"`. */
export function group(value, decimals = 0) {
  const [whole, part] = Math.abs(value).toFixed(decimals).split(".");
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return part ? `${grouped}.${part}` : grouped;
}

const trimZeros = (text) => (text.includes(".") ? text.replace(/\.?0+$/, "") : text);
// A real minus sign: as wide as a plus, and it does not break from its number.
const signed = (value, body, { prefix, suffix }) => `${value < 0 ? "−" : ""}${prefix}${body}${suffix}`;
const isZero = (value, decimals) => Number(Math.abs(value).toFixed(decimals)) === 0;

/**
 * The exact value, for tooltips, tables and names: thousands separated, at
 * most `decimals` decimals (default 2) with trailing zeros dropped.
 */
export function formatExact(value, unit, decimals = null) {
  if (value === null || value === undefined || !Number.isFinite(value)) return "–";
  const d = decimals ?? 2;
  const body = decimals === null ? trimZeros(group(value, d)) : group(value, d);
  return signed(isZero(value, d) ? 0 : value, body, unitParts(unit));
}

const SCALES = [
  [1e12, "T"],
  [1e9, "B"],
  [1e6, "M"],
  [1e3, "K"],
];

/** Three significant digits and a letter: `12.5K`, `1.2M`. Below 1,000 as it is. */
export function formatCompact(value, unit) {
  if (value === null || value === undefined || !Number.isFinite(value)) return "–";
  const abs = Math.abs(value);
  const parts = unitParts(unit);
  for (const [size, letter] of SCALES) {
    // 999,950 rounds to "1,000K": it belongs to the next letter up.
    if (abs >= size * 0.9995) {
      const scaled = abs / size;
      const body = trimZeros(scaled.toFixed(scaled >= 99.95 ? 0 : scaled >= 9.995 ? 1 : 2));
      return signed(value, body + letter, parts);
    }
  }
  const d = abs >= 100 || Number.isInteger(abs) ? 0 : abs >= 10 ? 1 : 2;
  return signed(isZero(value, d) ? 0 : value, trimZeros(group(value, d)), parts);
}

/**
 * How an axis writes its ticks: in full below 10,000, compact once the axis
 * reaches it, and one style for the whole axis.
 * @param {{ min: number, max: number, step: number }} axis
 * @returns {(value: number) => string}
 */
export function axisFormat(axis, unit) {
  const reach = Math.max(Math.abs(axis.min), Math.abs(axis.max));
  if (reach >= 10_000) return (v) => formatCompact(v, unit);
  const decimals = Math.min(decimalsOf(axis.step), 6);
  return (v) => formatExact(v, unit, decimals);
}

/** A value written on a mark: short enough to sit there. */
export function formatLabel(value, unit) {
  if (value === null || value === undefined || !Number.isFinite(value)) return "";
  return Math.abs(value) >= 10_000 ? formatCompact(value, unit) : formatExact(value, unit);
}

/** A linear map from a domain to pixels. */
export function linear(d0, d1, r0, r1) {
  const k = d1 === d0 ? 0 : (r1 - r0) / (d1 - d0);
  return (v) => r0 + (v - d0) * k;
}
