// SPDX-License-Identifier: AGPL-3.0-only
// The page around the kinds that are ordinary pages: charts, dashboards and
// documents. The first of them to mount without a place of its own makes the
// page: a root, the bar with the look and the export, and the host hooks.
// Slides fill the screen themselves and use only the shared parts here.

import { chartVariables } from "./chart/colors.js";
import { createChrome } from "./chrome.js";
import { addStyle, download, fileName, h } from "./dom.js";
import { loadFonts, SANS } from "./fonts.js";
import * as host from "./host.js";
import { look, onLook, setLook, variables } from "./looks.js";
import { snapshot } from "./raster.js";

const important = (vars) => Object.entries(vars).map(([k, v]) => `${k}:${v}!important`).join(";");

// Paper on paper: a print is light whatever look the screen has. The look's
// variables are inline on :root, so only !important reaches over them.
const PRINT = `@media print{:root{${important({ ...variables("paper"), ...chartVariables("paper") })};color-scheme:light!important}
html,body{background:#fff!important}[data-arakun="chrome"]{display:none!important}}`;

const BASE = `
.ak-sr{position:absolute;width:1px;height:1px;margin:-1px;padding:0;overflow:hidden;clip-path:inset(50%);white-space:nowrap;border:0}
body.ak-body{margin:0;background:var(--ground);color:var(--ink);font:400 15px/1.55 ${SANS};
  -webkit-font-smoothing:antialiased;text-rendering:optimizeLegibility}
.ak-page{box-sizing:border-box;width:100%;margin:0 auto;padding:44px 24px 104px;container-type:inline-size}
.ak-page[data-kind="chart"]{max-width:920px;min-height:100vh;display:flex;flex-direction:column;justify-content:center;gap:48px;padding-top:32px}
.ak-page[data-kind="dashboard"]{max-width:1240px}
.ak-page.ak-capture{min-height:0;padding:32px 24px}
.ak-page>.ak-error{margin:0 auto}
@media print{.ak-page{padding:0;max-width:none;min-height:0}}
${PRINT}`;

// Things to lay out again when the page is measured for a capture or the
// fonts arrive. Frames (a dashboard's grid) go before what sits in them.
const layouts = [new Set(), new Set()];

/** Registers a function that lays a part out again now. `frame` ones run first. */
export function onLayout(f, { frame = false } = {}) {
  layouts[frame ? 0 : 1].add(f);
  return () => layouts[frame ? 0 : 1].delete(f);
}

export function relayout() {
  for (const set of layouts) for (const f of set) f();
}

let prepared = false;
let settled = false;

/** What every page kind needs once: the shared styles and the chart colors of the look. */
export function prepare() {
  if (prepared) return;
  prepared = true;
  addStyle("page", BASE);
  const apply = (name) => {
    for (const [k, v] of Object.entries(chartVariables(name))) document.documentElement.style.setProperty(k, v);
  };
  apply(look());
  onLook(apply);
}

const loaded = () =>
  new Promise((resolve) => {
    if (document.readyState === "complete") resolve();
    else addEventListener("load", () => resolve(), { once: true });
  });

/**
 * Resolves `arakun.ready` once the page has loaded, the fonts can be
 * measured with and everything is laid out in them.
 */
export function settle() {
  if (settled) return;
  settled = true;
  Promise.all([loadFonts(), loaded()]).then(() => {
    relayout();
    host.markReady();
  });
}

/** Switches to the other look and remembers it. */
export const toggleLook = () => setLook(look() === "arakun" ? "paper" : "arakun", { remember: true });
export const lookLabel = () => `Look: ${look()}. Switch to ${look() === "arakun" ? "paper" : "arakun"}`;

const RANK = { chart: 1, dashboard: 2, doc: 3 };
let shell = null;

/** The page, when one of these kinds has made it. */
export const currentPage = () => shell;

/**
 * The page for a chart, a dashboard or a document, made on first use. A
 * dashboard outranks the charts in it and a document outranks both, so
 * `arakun.kind` names what the page is.
 * @param {"chart"|"dashboard"|"doc"} kind
 */
export function flowPage(kind) {
  shell ??= makeShell();
  if (RANK[kind] > (RANK[shell.kind] ?? 0)) {
    shell.kind = kind;
    shell.root.dataset.kind = kind;
    shell.sync();
  }
  return shell;
}

function makeShell() {
  prepare();
  const root = h("main", { class: "ak-page" });
  const me = {
    root,
    kind: null,
    chrome: null,
    /** The charts on the page, for the export menu. */
    charts: [],
    active: null,
    sync() {},
    capture,
  };

  /**
   * A PNG `data:` URL of the page without the bar. The page is laid out at
   * `width` (at most 1200 CSS pixels, then scaled up), so the same arguments
   * give the same picture in a window of any size.
   * @param {{ width?: number, height?: number, look?: "arakun"|"paper" }} o
   */
  async function capture(o = {}) {
    const width = Math.max(Math.round(o.width ?? 1600), 16);
    const layout = Math.min(Math.max(width, 320), 1200);
    const was = look();
    let draw;
    let height;
    try {
      if (o.look && o.look !== was) setLook(o.look);
      root.classList.add("ak-capture");
      root.style.width = `${layout}px`;
      relayout();
      height = Math.ceil(root.getBoundingClientRect().height);
      draw = snapshot(root, { width: layout, height });
    } finally {
      // Back before the browser paints: the reader sees nothing move.
      root.classList.remove("ak-capture");
      root.style.width = "";
      relayout();
      if (look() !== was) setLook(was);
    }
    const scale = width / layout;
    return draw({ width, height: Math.round(o.height ?? height * scale) });
  }

  const start = () => {
    document.body.classList.add("ak-body");
    document.body.prepend(root);
    const chrome = (me.chrome = createChrome());
    const title = chrome.readout({ narrowHide: true });
    title.set(document.title);
    chrome.spacer();
    const lookButton = chrome.button({ label: lookLabel(), icon: "look", onClick: toggleLook });
    const chart = () => (me.charts.includes(me.active) ? me.active : me.charts[0]);
    const menu = chrome.menu({
      label: "Export",
      icon: "export",
      items: [
        {
          label: "PNG",
          onSelect: async () => {
            const one = me.kind === "chart" && chart();
            const url = one ? await one.png({ width: 1600 }) : await capture({ width: 1600 });
            download(url, `${fileName(me.kind)}.png`);
            chrome.toast(one ? "Saved the chart as PNG" : "Saved the page as PNG");
          },
        },
        {
          label: "SVG",
          hint: "the chart",
          onSelect: () => {
            const one = chart();
            if (!one) return;
            download(URL.createObjectURL(new Blob([one.svg()], { type: "image/svg+xml" })), `${fileName("chart")}.svg`);
            chrome.toast("Saved the chart as SVG");
          },
        },
        { label: "Print", hint: "or save as PDF", onSelect: () => print() },
      ],
    });
    me.sync = () => {
      // A vector file of one chart is clear; of a page it would be a guess.
      menu.items[1].show(me.kind === "chart" && me.charts.length > 0);
      lookButton.set({ label: lookLabel() });
    };
    onLook(me.sync);
    me.sync();
  };
  host.register({
    get kind() {
      return me.kind;
    },
    capture,
  });
  if (document.body) start();
  else addEventListener("DOMContentLoaded", start, { once: true });
  settle();
  return me;
}
