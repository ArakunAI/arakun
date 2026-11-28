// SPDX-License-Identifier: AGPL-3.0-only
// What a chart spec means: checked and made regular, so drawing never meets
// a surprise. Pure. A spec that makes no sense throws with words an author
// can act on; the chart shows them where it would have been.

import { formatExact } from "./scale.js";

const TYPES = ["bar", "line", "area", "pie"];
const OPTIONS = [
  "type", "title", "subtitle", "unit", "labels", "series", "data", "stacked", "horizontal", "donut",
  "height", "fill", "values", "legend", "zero", "highlight", "mount", "span", "zoom",
];

function number(value, where) {
  if (value === null || value === undefined || value === "") return null;
  const n = typeof value === "number" ? value : typeof value === "string" ? Number(value.replace(/,/g, "")) : NaN;
  if (Number.isNaN(n)) throw new Error(`${where} has a value that is not a number: ${JSON.stringify(value)}`);
  // An infinite bar cannot be drawn; a gap can.
  return Number.isFinite(n) ? n : null;
}

/**
 * @param {object} spec what `arakun.chart` was given
 * @returns {{ type: "bar"|"line"|"area"|"pie", title: string, subtitle: string, unit: unknown, labels: string[],
 *   series: { name: string, data: (number|null)[], color: string|null, emphasis: boolean }[], stacked: boolean,
 *   horizontal: boolean, donut: boolean, height: number|null, fill: boolean, values: boolean|null,
 *   legend: boolean|null, zero: boolean|null, highlight: number, zoom: number, span: number|null }}
 */
export function normalize(spec) {
  if (!spec || typeof spec !== "object" || Array.isArray(spec)) throw new Error("chart(spec): spec is an object like { type, labels, series }");
  for (const key of Object.keys(spec)) {
    if (!OPTIONS.includes(key)) throw new Error(`chart() has no "${key}": ${OPTIONS.join(", ")}`);
  }
  let type = String(spec.type ?? "bar").toLowerCase();
  let donut = Boolean(spec.donut);
  if (type === "donut") [type, donut] = ["pie", true];
  if (type === "column") type = "bar";
  if (!TYPES.includes(type)) throw new Error(`no chart type "${spec.type}": ${TYPES.join(", ")} (and donut)`);

  let given = spec.series ?? (spec.data !== undefined ? [{ data: spec.data }] : []);
  if (!Array.isArray(given)) throw new Error("series is a list like [{ name, data: [1, 2, 3] }]");
  // A bare list of numbers is one series.
  if (given.length && given.every((v) => v === null || typeof v !== "object")) given = [{ data: given }];
  const series = given.map((sr, i) => {
    if (!sr || typeof sr !== "object" || !Array.isArray(sr.data)) throw new Error(`series ${i + 1} needs data: a list of numbers`);
    const name = sr.name === undefined || sr.name === null || sr.name === "" ? (given.length > 1 ? `Series ${i + 1}` : "Value") : String(sr.name);
    return {
      name,
      data: sr.data.map((v) => number(v, `series "${name}"`)),
      color: typeof sr.color === "string" && sr.color.trim() ? sr.color.trim() : null,
      emphasis: Boolean(sr.emphasis),
    };
  });

  if (spec.labels !== undefined && !Array.isArray(spec.labels)) throw new Error("labels is a list of names, one per value");
  const count = Math.max(spec.labels?.length ?? 0, ...series.map((sr) => sr.data.length));
  const labels = Array.from({ length: count }, (_, i) => {
    const l = spec.labels?.[i];
    return l === undefined || l === null ? String(i + 1) : String(l);
  });
  // Every series as long as the labels: what is missing is a gap.
  for (const sr of series) while (sr.data.length < count) sr.data.push(null);

  if (type === "pie") {
    if (series.length > 1) throw new Error("a pie chart shows one series; use a stacked bar for several");
    if (series[0]?.data.some((v) => v !== null && v < 0)) throw new Error("a pie chart cannot show negative values");
  }

  let highlight = -1;
  if (spec.highlight !== undefined && spec.highlight !== null) {
    highlight = typeof spec.highlight === "number" ? spec.highlight : labels.indexOf(String(spec.highlight));
    if (!(highlight >= 0 && highlight < count)) throw new Error(`highlight names no label: ${JSON.stringify(spec.highlight)}`);
  }
  const height = spec.height === undefined || spec.height === null ? null : Number(spec.height);
  if (height !== null && !(height >= 80)) throw new Error("height is a number of pixels, at least 80");

  const flag = (v) => (v === undefined || v === null ? null : Boolean(v));
  return {
    type,
    title: spec.title === undefined || spec.title === null ? "" : String(spec.title),
    subtitle: spec.subtitle === undefined || spec.subtitle === null ? "" : String(spec.subtitle),
    unit: spec.unit ?? null,
    labels,
    series,
    stacked: Boolean(spec.stacked) && type !== "pie" && type !== "line",
    horizontal: Boolean(spec.horizontal) && type === "bar",
    donut,
    height,
    fill: Boolean(spec.fill),
    values: flag(spec.values),
    legend: flag(spec.legend),
    zero: flag(spec.zero),
    highlight,
    // Everything this many times larger: a slide is read from across a room.
    zoom: Math.min(Math.max(Number(spec.zoom) || 1, 0.5), 4),
    span: spec.span === undefined || spec.span === null ? null : Math.max(1, Math.round(Number(spec.span)) || 1),
  };
}

/**
 * A change as a direction, a signed text and a note.
 * @param {number|string|{ value: number, unit?: string, label?: string, good?: "up"|"down" }} delta
 */
export function describeDelta(delta) {
  const d = delta !== null && typeof delta === "object" ? delta : { value: delta };
  let value = d.value;
  let unit = d.unit ?? "%";
  if (typeof value === "string") {
    // "+3 pts": keep the author's words, read the direction from the number in them.
    const n = Number(value.replace(/[^0-9.+-]/g, ""));
    const dir = n > 0 ? "up" : n < 0 ? "down" : "flat";
    return finish(dir, value.trim(), d);
  }
  if (typeof value !== "number" || !Number.isFinite(value)) throw new Error(`delta is a number or { value, unit, label, good }, not ${JSON.stringify(delta)}`);
  const dir = value > 0 ? "up" : value < 0 ? "down" : "flat";
  const body = formatExact(Math.abs(value), unit);
  return finish(dir, `${dir === "up" ? "+" : dir === "down" ? "−" : ""}${body}`, d);
}

function finish(dir, text, d) {
  const good = d.good === "down" ? "down" : "up";
  const tone = dir === "flat" ? "flat" : dir === good ? "good" : "bad";
  const word = dir === "up" ? "Up" : dir === "down" ? "Down" : "No change";
  return { dir, tone, text, word, note: d.label ? String(d.label) : "" };
}
