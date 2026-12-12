// SPDX-License-Identifier: AGPL-3.0-only
// Labels: split into lines and runs, wrapped to a width, and measured.
// `measure(text, font)` comes from the caller: a canvas in the browser, an
// estimate in the tests.

import { sizeFor } from "./shapes.js";

export const NODE_FONT = { size: 13, weight: 400, line: 18 };
export const EDGE_FONT = { size: 11.5, weight: 400, line: 15 };
export const GROUP_FONT = { size: 10, weight: 400, line: 12, mono: true, spacing: 0.8 };
const NODE_WRAP = 190;
const EDGE_WRAP = 150;

/** A width without a browser: close enough for Geist to test layouts with. */
export function estimate(text, font) {
  return [...text].length * font.size * (font.mono ? 0.6 : 0.54) + (font.spacing ?? 0) * [...text].length;
}

/**
 * A label as lines of runs. `**bold**` marks a run; a line longer than
 * `max` breaks between words.
 * @returns {{ lines: { text: string, bold: boolean, w: number }[][], w: number, h: number }}
 */
export function setText(label, font, max, measure) {
  const lines = [];
  const width = (text, bold) => measure(text, bold ? { ...font, weight: 500 } : font);
  const space = width(" ", false) || font.size * 0.28;
  for (const raw of String(label).split("\n")) {
    // Words, each knowing whether it is inside ** **.
    const words = [];
    raw.split("**").forEach((part, i) => {
      for (const w of part.split(/\s+/).filter(Boolean)) words.push({ text: w, bold: i % 2 === 1 });
    });
    let line = [];
    let used = 0;
    const flush = () => {
      if (!line.length) return;
      // Neighbors of one weight become one run, so the browser spaces them.
      const runs = [];
      for (const w of line) {
        const last = runs[runs.length - 1];
        if (last && last.bold === w.bold) last.text += ` ${w.text}`;
        else runs.push({ text: w.text, bold: w.bold });
      }
      for (const r of runs) r.w = width(r.text, r.bold);
      lines.push(runs);
      line = [];
      used = 0;
    };
    for (const w of words) {
      const ww = width(w.text, w.bold);
      if (line.length && used + space + ww > max) flush();
      used += (line.length ? space : 0) + ww;
      line.push(w);
    }
    flush();
  }
  if (!lines.length) lines.push([{ text: "", bold: false, w: 0 }]);
  const w = Math.max(...lines.map((runs) => lineWidth(runs, space)));
  return { lines, w, h: lines.length * font.line, space };
}

export function lineWidth(runs, space) {
  return runs.reduce((s, r) => s + r.w, 0) + space * (runs.length - 1);
}

/** The label without its marks, for names read aloud and for the scene. */
export function plain(label) {
  return String(label).replace(/\*\*/g, "").replace(/\s*\n\s*/g, " ").trim();
}

/**
 * Gives every node, edge label and group title its size, in place.
 * @param {object} graph a normalized graph
 * @param {(text: string, font: object) => number} measure
 */
export function sizeGraph(graph, measure) {
  for (const n of graph.nodes) {
    n.text = setText(n.label, NODE_FONT, NODE_WRAP, measure);
    Object.assign(n, sizeFor(n.shape, n.text.w, n.text.h));
  }
  for (const e of graph.edges) {
    e.text = e.label ? setText(e.label, EDGE_FONT, EDGE_WRAP, measure) : null;
    e.labelW = e.text ? Math.ceil(e.text.w) + 10 : 0;
    e.labelH = e.text ? e.text.h + 4 : 0;
  }
  for (const g of graph.groups) {
    g.title = plain(g.label).toLocaleUpperCase();
    g.titleW = g.title ? Math.ceil(measure(g.title, GROUP_FONT)) : 0;
  }
  return graph;
}
