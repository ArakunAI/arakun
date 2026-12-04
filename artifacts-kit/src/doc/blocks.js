// SPDX-License-Identifier: AGPL-3.0-only
// What a document adds to Markdown: a fenced `chart` block, and slides split
// on `---`, with columns on `|||` and speaker notes after `Note:`. Pure.

import { parse, toLines } from "./markdown.js";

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
 * The lines of some Markdown, each with whether it is inside a fenced block
 * (a fence's own lines count as inside).
 * @param {string} markdown
 * @returns {{ line: string, fenced: boolean }[]}
 */
function fenced(markdown) {
  let fence = null;
  return toLines(markdown).map((line) => {
    const open = Boolean(fence);
    const m = FENCE.exec(line);
    if (m) {
      if (!fence) fence = m[1];
      else if (m[1][0] === fence[0] && m[1].length >= fence.length && line.trim() === m[1]) fence = null;
    }
    return { line, fenced: open || Boolean(fence) };
  });
}

/** Cuts Markdown into parts at the lines `cut` matches outside a fence. */
function cutAt(markdown, cut) {
  const parts = [[]];
  for (const { line, fenced: inside } of fenced(markdown)) {
    if (!inside && cut(line)) parts.push([]);
    else parts.at(-1).push(line);
  }
  return parts.map((lines) => lines.join("\n").trim());
}

/**
 * Splits a deck into slides on lines that are exactly `---`. A `---` inside
 * a fenced block is that block's text. Empty slides are dropped.
 * @param {string} markdown
 * @returns {string[]}
 */
export function splitSlides(markdown) {
  return cutAt(markdown, (line) => line === "---").filter(Boolean);
}

const NOTE = /^note:[ \t]?/i;

/**
 * A slide's speaker notes: everything from the first line that starts with
 * `Note:` outside a fence.
 * @param {string} markdown one slide
 * @returns {{ body: string, notes: string }}
 */
export function splitNotes(markdown) {
  const lines = fenced(markdown).map(({ line, fenced: inside }) => ({ line, note: !inside && NOTE.test(line) }));
  const at = lines.findIndex((l) => l.note);
  const text = (from, to) => lines.slice(from, to).map((l) => l.line);
  if (at < 0) return { body: text(0).join("\n").trim(), notes: "" };
  const notes = [lines[at].line.replace(NOTE, ""), ...text(at + 1)].join("\n").trim();
  return { body: text(0, at).join("\n").trim(), notes };
}

const HEADING = /^ {0,3}#{1,6}(\s|$)/;

/**
 * A slide cut into columns at lines that are exactly `|||`. A heading on the
 * slide's first line is `head`, above every column. Without a `|||` the
 * slide is one column and has no head. Empty columns are dropped.
 * @param {string} markdown one slide, without its notes
 * @returns {{ head: string, columns: string[] }}
 */
export function splitColumns(markdown) {
  const columns = cutAt(markdown, (line) => line.trim() === "|||").filter(Boolean);
  if (columns.length < 2) return { head: "", columns };
  const [first, ...rest] = toLines(columns[0]);
  if (!HEADING.test(first)) return { head: "", columns };
  const own = rest.join("\n").trim();
  return { head: first.trim(), columns: own ? [own, ...columns.slice(1)] : columns.slice(1) };
}

/**
 * Whether a slide is a section divider: a `##` heading alone, or with one
 * line of text under it.
 * @param {string} markdown one slide, without its notes
 */
export function isSection(markdown) {
  const kids = parse(markdown).children;
  const [heading, line] = kids;
  if (heading?.type !== "heading" || heading.level !== 2) return false;
  if (kids.length === 1) return true;
  const filled = toLines(String(markdown).trim()).filter((l) => l.trim()).length;
  return kids.length === 2 && line.type === "paragraph" && filled === 2;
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
