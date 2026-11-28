// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.stat`: one number that matters, with where it is heading.
// `arakun.dashboard`: stats and charts in a grid that follows the width.

import { addStyle, errorPanel, h, s } from "../dom.js";
import { MONO, SANS } from "../fonts.js";
import { preferLook } from "../looks.js";
import { flowPage, onLayout, prepare } from "../page.js";
import { chart, place, resolveMount } from "./index.js";
import { describeDelta } from "./model.js";
import { extent } from "./layout.js";
import { formatExact, formatLabel, unitParts } from "./scale.js";

const STYLE = `
.ak-stat{box-sizing:border-box;display:flex;flex-direction:column;gap:6px;min-width:0;margin:0}
.ak-stat-label{font:400 11px/1.4 ${MONO};letter-spacing:.06em;text-transform:uppercase;color:var(--mute);
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ak-stat-value{font:500 34px/1.1 ${SANS};letter-spacing:-.02em;color:var(--ink);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ak-stat-unit{margin-left:5px;font-size:15px;font-weight:400;letter-spacing:0;color:var(--mute)}
.ak-stat-delta{display:flex;align-items:center;flex-wrap:wrap;gap:0 6px;font:400 12px/1.5 ${MONO};color:var(--ink)}
.ak-stat-delta svg{flex:none;width:8px;height:8px;fill:var(--mute)}
.ak-stat-delta[data-tone="good"] svg{fill:var(--ak-good)}
.ak-stat-delta[data-tone="bad"] svg{fill:var(--ak-bad)}
.ak-stat-note{font-family:${SANS};color:var(--mute)}
.ak-spark{position:relative;box-sizing:border-box;height:32px;margin-top:auto;padding-top:8px}
.ak-spark svg{display:block;width:100%;height:100%;overflow:visible}
.ak-spark path{fill:none;stroke:var(--ak-n1);stroke-width:1.5;stroke-linejoin:round;stroke-linecap:round;vector-effect:non-scaling-stroke}
.ak-spark i{position:absolute;right:-3px;width:7px;height:7px;margin-top:-3.5px;border-radius:50%;background:var(--accent);
  box-shadow:0 0 0 2px var(--ak-card,var(--ground))}
.ak-dash{display:block}
.ak-dash-head{margin:0 0 24px}
.ak-dash-head h1{margin:0;font:500 22px/1.25 ${SANS};letter-spacing:-.01em;color:var(--ink)}
.ak-dash-head p{margin:4px 0 0;font:400 14px/1.5 ${SANS};color:var(--mute)}
.ak-grid{display:grid;gap:16px;align-items:stretch}
.ak-card{--ak-card:var(--raised);box-sizing:border-box;display:flex;flex-direction:column;min-width:0;padding:18px 20px;border-radius:12px;
  background:var(--raised);border:1px solid var(--line)}
.ak-card .ak-chart .ak-ring,.ak-card .ak-chart .ak-gap{stroke:var(--raised)}
.ak-card .ak-chart .ak-hollow{fill:var(--raised)}
.ak-card>.ak-stat{flex:1 1 auto}
@media print{.ak-card{break-inside:avoid}}
`;

const OPTIONS = ["label", "value", "unit", "delta", "spark", "mount", "span"];

/**
 * A stat tile: a label, a big number, and optionally its change and a sparkline.
 * @param {{ label: string, value: number|string, unit?: string, delta?: unknown, spark?: number[], mount?: Element|string|null, span?: number }} spec
 * @returns {HTMLElement}
 */
export function stat(spec = {}) {
  prepare();
  addStyle("tiles", STYLE);
  let el;
  try {
    el = buildStat(spec);
  } catch (e) {
    el = errorPanel(e, "stat");
  }
  place(el, resolveMount(spec?.mount), spec?.mount !== undefined);
  return el;
}

function buildStat(spec) {
  if (!spec || typeof spec !== "object") throw new Error("stat(spec): spec is an object like { label, value }");
  for (const key of Object.keys(spec)) {
    if (!OPTIONS.includes(key)) throw new Error(`stat() has no "${key}": ${OPTIONS.join(", ")}`);
  }
  const label = String(spec.label ?? "");
  const unit = unitParts(spec.unit);
  // A word after the number ("ms", "users") is set smaller; a sign stays on it.
  const wordy = unit.suffix.startsWith("\u00a0");
  const number = typeof spec.value === "number";
  const value = number ? formatLabel(spec.value, wordy ? { prefix: unit.prefix } : spec.unit) : String(spec.value ?? "–");
  const exact = number ? formatExact(spec.value, spec.unit) : value;
  const el = h("div", { class: "ak-stat", role: "group", "data-span": spec.span ?? null });
  el.append(h("div", { class: "ak-stat-label", text: label }));
  const big = h("div", { class: "ak-stat-value", title: exact, text: value });
  if (number && wordy) big.append(h("span", { class: "ak-stat-unit", text: unit.suffix.trim() }));
  el.append(big);
  let said = `${label}: ${exact}`;
  if (spec.delta !== undefined && spec.delta !== null) {
    const d = describeDelta(spec.delta);
    const arrow = d.dir === "flat" ? null : s("svg", { viewBox: "0 0 8 8", "aria-hidden": "true" }, s("path", { d: d.dir === "up" ? "M4 .8 7.6 7H.4z" : "M4 7.2 7.6 1H.4z" }));
    el.append(
      h("div", { class: "ak-stat-delta", "data-tone": d.tone }, arrow, h("span", { text: d.text }), h("span", { class: "ak-sr", text: d.word }), d.note && h("span", { class: "ak-stat-note", text: d.note })),
    );
    said += `. ${d.word}${d.dir === "flat" ? "" : ` ${d.text.replace(/^[+−-]/, "")}`}${d.note ? ` ${d.note}` : ""}`;
  }
  const points = Array.isArray(spec.spark) ? spec.spark.filter((v) => typeof v === "number" && Number.isFinite(v)) : [];
  if (points.length > 1) {
    const [lo, hi] = extent(points);
    const y = (v) => (hi === lo ? 12 : 22 - ((v - lo) / (hi - lo)) * 20);
    const d = points.map((v, i) => `${i ? "L" : "M"}${((i / (points.length - 1)) * 100).toFixed(2)},${y(v).toFixed(2)}`).join("");
    // The drawing is 24 pixels high under 8 of padding, so its units are pixels down the tile.
    const dot = h("i", { style: { top: `${(8 + y(points[points.length - 1])).toFixed(1)}px` } });
    el.append(h("div", { class: "ak-spark", "aria-hidden": "true" }, s("svg", { viewBox: "0 0 100 24", preserveAspectRatio: "none" }, s("path", { d })), dot));
  }
  el.setAttribute("aria-label", said);
  return el;
}

/**
 * Lays stats and charts out in a grid.
 * @param {{ title?: string, subtitle?: string, columns?: number, look?: "arakun"|"paper", mount?: Element|string|null }} options
 * @param {(Element|object)[]} items elements from `chart` and `stat`, or their specs
 * @returns {HTMLElement}
 */
export function dashboard(options, items) {
  if (Array.isArray(options)) [options, items] = [{}, options];
  options = options ?? {};
  prepare();
  addStyle("tiles", STYLE);
  if (options.look) preferLook(options.look);
  const columns = Math.min(Math.max(Math.round(Number(options.columns ?? 4)) || 4, 1), 6);
  const grid = h("div", { class: "ak-grid" });
  const el = h("section", { class: "ak-dash" });
  if (options.title || options.subtitle) {
    el.append(h("header", { class: "ak-dash-head" }, options.title && h("h1", { text: String(options.title) }), options.subtitle && h("p", { text: String(options.subtitle) })));
  }
  el.append(grid);

  const cards = [];
  for (const item of Array.isArray(items) ? items : []) {
    let node = item;
    if (!(item instanceof Element)) {
      // A spec: what has a value and no series is a stat.
      const isStat = item && typeof item === "object" && "value" in item && !("series" in item) && !("type" in item);
      node = item && typeof item === "object" ? (isStat ? stat : chart)({ ...item, mount: null }) : errorPanel(`not a chart or a stat: ${JSON.stringify(item)}`, "dashboard");
    }
    const isChart = node.classList.contains("ak-chart");
    // A chart takes half of a wide grid; in a grid of two or three it takes one column.
    const span = Number(node.dataset.span) || (isChart ? Math.max(Math.floor(columns / 2), 1) : 1);
    const card = h("div", { class: "ak-card" }, node);
    cards.push({ card, span, wide: isChart });
    grid.append(card);
  }

  let last = -1;
  const layout = () => {
    const W = grid.clientWidth;
    if (!W) return;
    // Narrow: stats in pairs and charts across; a phone: one column.
    const cols = W < 520 ? 1 : W < 860 ? Math.min(columns, 2) : columns;
    if (cols === last) return;
    last = cols;
    grid.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
    for (const c of cards) c.card.style.gridColumn = `span ${cols < columns && c.wide ? cols : Math.min(c.span, cols)}`;
  };
  // After the observer's delivery, not in it: the grid's height changes with its columns.
  new ResizeObserver(() => setTimeout(layout, 0)).observe(grid);
  onLayout(layout, { frame: true });

  const mount = resolveMount(options.mount);
  if (mount) mount.append(el);
  else if (options.mount === undefined) flowPage("dashboard").root.append(el);
  layout();
  // The charts were drawn for the page; draw them for their cards.
  for (const c of cards) c.card.firstElementChild?.layout?.();
  return el;
}
