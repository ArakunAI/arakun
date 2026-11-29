// SPDX-License-Identifier: AGPL-3.0-only
// The two things a document adds to Markdown: a fenced `chart` block, and
// slides split on `---`. Pure.

import { toLines } from "./markdown.js";

const KEYS = ["title", "subtitle", "type", "unit"];
const FLAGS = ["stacked", "horizontal", "donut"];

/**
 * A `chart` block as a spec for `arakun.chart`: JSON, or lines of
 * `label: value` (a bar chart) with optional `title:`, `subtitle:`, `type:`,
 * `unit:` and `stacked:`/`horizontal:`/`donut:` lines among them.
 * @param {string} text
 * @returns {object}
 */
export function parseChartBlock(text) {
  const source = String(text ?? "").trim();
  if (!source) throw new Error("the chart block is empty");
  if (source.startsWith("{")) {
    let spec;
    try {
      spec = JSON.parse(source);
    } catch (e) {
      throw new Error(`the chart block is not valid JSON (${e.message})`);
    }
    if (!spec || typeof spec !== "object" || Array.isArray(spec)) throw new Error("the chart block is not a JSON object");
    return spec;
  }
  const spec = { type: "bar", labels: [], series: [{ data: [] }] };
  toLines(source).forEach((line, i) => {
    if (!line.trim()) return;
    // An option's value may hold a colon ("title: Q3: growth"), and so may a
    // label ("10:00: 4"): options split at the first one, values at the last.
    const named = new RegExp(`^\\s*(?:${[...KEYS, ...FLAGS].join("|")})\\s*:`, "i").test(line);
    const cut = named ? line.indexOf(":") : line.lastIndexOf(":");
    const key = cut < 0 ? "" : line.slice(0, cut).trim();
    const value = cut < 0 ? "" : line.slice(cut + 1).trim();
    const option = key.toLowerCase();
    const number = Number(value.replace(/[,_\s]/g, "").replace(/^([+-]?)[$€£¥]/, "$1").replace(/%$/, ""));
    if (cut >= 0 && key && value !== "" && Number.isFinite(number) && !named) {
      spec.labels.push(key);
      spec.series[0].data.push(number);
    } else if (KEYS.includes(option) && value) spec[option] = value;
    else if (FLAGS.includes(option)) spec[option] = /^(true|yes|1)$/i.test(value);
    else throw new Error(`chart block line ${i + 1}: expected "label: number", got ${JSON.stringify(line.trim())}`);
  });
  if (!spec.labels.length) throw new Error("the chart block has no values");
  return spec;
}

const FENCE = /^ {0,3}(`{3,}|~{3,})/;

/**
 * Splits a deck into slides on lines that are exactly `---`. A `---` inside
 * a fenced block is that block's text. Empty slides are dropped.
 * @param {string} markdown
 * @returns {string[]}
 */
export function splitSlides(markdown) {
  const slides = [];
  let current = [];
  let fence = null;
  for (const line of toLines(markdown)) {
    const m = FENCE.exec(line);
    if (m) {
      if (!fence) fence = m[1];
      else if (m[1][0] === fence[0] && m[1].length >= fence.length && line.trim() === m[1]) fence = null;
    }
    if (!fence && line === "---") {
      slides.push(current);
      current = [];
    } else current.push(line);
  }
  slides.push(current);
  return slides.map((lines) => lines.join("\n").trim()).filter(Boolean);
}

/**
 * The slide a URL hash names: `#3` is the third, clamped to the deck.
 * @returns {number} an index from 0
 */
export function slideFromHash(hash, count) {
  const n = Number.parseInt(String(hash ?? "").replace(/^#/, ""), 10);
  if (!Number.isFinite(n) || count <= 0) return 0;
  return Math.min(Math.max(n, 1), count) - 1;
}
