// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.chart(spec)`: a bar, line, area or pie chart as SVG in the look's
// colors. This file checks the spec, sizes the drawing to its container and
// adds what makes it readable without seeing it or pointing at it: a tooltip,
// arrow keys over the points, and a table of the numbers.

import { addStyle, errorPanel, h, s } from "../dom.js";
import { loadFonts, MONO, SANS } from "../fonts.js";
import { currentPage, flowPage, onLayout, prepare } from "../page.js";
import { standaloneSvg, svgToPng } from "../raster.js";
import { seriesColors } from "./colors.js";
import { drawHeader, drawHorizontal, drawPie, drawVertical } from "./draw.js";
import { bandAt } from "./layout.js";
import { normalize } from "./model.js";
import { formatExact } from "./scale.js";

const STYLE = `
.ak-chart{position:relative;display:block;box-sizing:border-box;margin:0;min-width:0;width:100%}
.ak-chart.ak-fill{flex:1 1 0;min-height:0;height:100%}
.ak-chart>svg{display:block;overflow:visible;max-width:100%}
.ak-chart.ak-fill>svg{position:absolute;left:0;top:0}
.ak-chart text{font-family:${SANS};font-size:11.5px;fill:var(--mute)}
.ak-chart .ak-t-title{font-weight:500;font-size:15px;fill:var(--ink)}
.ak-chart .ak-t-sub{font-size:12.5px}
.ak-chart .ak-t-legend{font-size:12px;fill:var(--ink)}
.ak-chart .ak-t-tick,.ak-chart .ak-t-value{font-family:${MONO};font-size:11px}
.ak-chart .ak-t-value{fill:var(--ink)}
.ak-chart .ak-t-big{font-weight:500;font-size:22px;fill:var(--ink)}
.ak-chart .ak-grid{stroke:var(--line);stroke-width:1;fill:none}
.ak-chart .ak-base{stroke:var(--faint);stroke-width:1;fill:none}
.ak-chart .ak-line{fill:none;stroke-width:2;stroke-linejoin:round;stroke-linecap:round}
.ak-chart .ak-ring,.ak-chart .ak-gap{stroke:var(--ground);stroke-width:2;stroke-linejoin:round}
.ak-chart .ak-hollow{fill:var(--ground);stroke-width:2}
.ak-chart .ak-hit{fill:transparent;stroke:none;outline:none;pointer-events:none}
.ak-chart .ak-gap{outline:none}
.ak-chart .ak-over{fill:transparent}
.ak-chart .ak-focus{fill:none;stroke:var(--ink);stroke-width:2;stroke-linejoin:round;pointer-events:none}
.ak-chart .ak-cross{stroke:var(--faint);stroke-width:1;pointer-events:none}
.ak-chart .ak-hover{fill:var(--ink);fill-opacity:.07;pointer-events:none}
.ak-tip{position:absolute;z-index:5;left:0;top:0;pointer-events:none;box-sizing:border-box;min-width:128px;max-width:min(280px,100%);
  padding:8px 10px;border-radius:8px;background:var(--ground);border:1px solid var(--line);
  box-shadow:0 8px 24px rgb(0 0 0 / .22);font:400 12px/1.5 ${SANS};color:var(--ink)}
.ak-tip[hidden]{display:none}
.ak-tip-head{margin-bottom:2px;color:var(--mute);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ak-tip-row{display:flex;align-items:center;gap:8px}
.ak-tip-key{flex:none;width:12px;height:0;border-top:2px solid var(--mute)}
.ak-tip-key[data-none]{border-color:transparent}
.ak-tip-name{flex:1 1 auto;min-width:0;color:var(--mute);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ak-tip-value{flex:none;margin-left:12px;font:400 12px/1.5 ${MONO};font-variant-numeric:tabular-nums}
.ak-tip-row[data-on] .ak-tip-name{color:var(--ink)}
@keyframes ak-rise{from{opacity:0;transform:translateY(6px)}}
@media (prefers-reduced-motion:no-preference){.ak-chart.ak-enter .ak-marks{animation:ak-rise .4s cubic-bezier(.2,.7,.2,1) both}}
@media print{.ak-chart{break-inside:avoid}.ak-chart>svg{height:auto}.ak-tip{display:none}}
`;

const TYPE_NAME = { bar: "Bar chart", line: "Line chart", area: "Area chart", pie: "Pie chart" };

/**
 * Makes a chart. Without `mount` it goes into the page, which the first
 * chart, stat or dashboard creates.
 * @param {object} spec `{ type, title, unit, labels, series: [{ name, data }] }` and the options of the README
 * @returns {HTMLElement} the chart's element, with `update(spec)`, `svg()` and `png({ width })`
 */
export function chart(spec = {}) {
  prepare();
  addStyle("chart", STYLE);
  const mount = resolveMount(spec?.mount);
  let el;
  try {
    el = build(normalize(spec));
  } catch (e) {
    el = errorPanel(e, "chart");
  }
  place(el, mount, spec?.mount !== undefined);
  // In the page already: drawn before the first paint.
  el.layout?.();
  return el;
}

/** `mount` as an element: itself, or the first match of a selector. */
export function resolveMount(mount) {
  if (mount === undefined || mount === null) return null;
  if (typeof mount === "string") return document.querySelector(mount);
  return mount instanceof Element ? mount : null;
}

/** Puts a part where it was asked to go, or into the page. `mount: null` leaves it to the caller. */
export function place(el, mount, asked, kind = "chart") {
  if (mount) mount.append(el);
  else if (!asked) {
    const page = flowPage(kind);
    page.root.append(el);
    if (el.png && kind === "chart") page.charts.push(el);
  }
}

/** A series' own color counts only when the browser reads it as one color. */
function checkColors(m) {
  for (const sr of m.series) {
    if (sr.color && !CSS.supports("color", sr.color)) sr.color = null;
  }
  return m;
}

function build(model) {
  let m = checkColors(model);
  const figure = h("figure", { class: `ak-chart ak-enter${m.fill ? " ak-fill" : ""}`, "data-span": m.span });
  const svg = s("svg", { role: "group" });
  const tip = h("div", { class: "ak-tip", hidden: true, "aria-hidden": "true" });
  const table = h("table");
  // A table does not clip itself: the box around it is what hides it from the eye.
  figure.append(svg, tip, h("div", { class: "ak-sr" }, table));

  let scene = null;
  let size = [0, 0];
  let live = null;
  // The point the keyboard is on, as [series, category]: it survives a redraw.
  let cursor = null;

  /** The room the drawing has, in its own units: a zoomed chart draws on a smaller sheet. */
  function measure() {
    const W = Math.floor(figure.clientWidth / m.zoom);
    const H = m.fill ? Math.floor(figure.clientHeight / m.zoom) : m.height;
    return [W, H];
  }

  function layout() {
    const [W, H] = measure();
    if (W < 40 || (m.fill && H < 40)) return;
    size = [W, H];
    const colors = seriesColors(m.series);
    const focused = svg.contains(document.activeElement);
    svg.replaceChildren();
    svg.setAttribute("aria-label", [m.title, TYPE_NAME[m.type], m.subtitle].filter(Boolean).join(". "));
    const top = drawHeader(svg, m, W, colors);
    const fillHeight = H ?? null;
    scene =
      m.type === "pie"
        ? drawPie(svg, m, W, top, fillHeight)
        : m.horizontal
          ? drawHorizontal(svg, m, W, top, fillHeight, colors)
          : drawVertical(svg, m, W, top, fillHeight, colors);
    const height = Math.ceil(fillHeight ?? scene.height);
    svg.setAttribute("width", String(Math.round(W * m.zoom)));
    svg.setAttribute("height", String(Math.round(height * m.zoom)));
    svg.setAttribute("viewBox", `0 0 ${W} ${height}`);
    interact(W, height);
    writeTable();
    if (focused && cursor) focusPoint(cursor[0], cursor[1]);
  }

  /** The layer a reader touches: where the pointer is, and a stop for each point. */
  function interact(W, height) {
    live = s("g", { "data-ak-live": true });
    const cross = s("g", { "aria-hidden": "true" });
    const ring = s("g", { "aria-hidden": "true" });
    live.append(cross);
    const band = scene.band;
    const showAt = (c, si, pointer) => {
      cross.replaceChildren();
      if (c === null || c < 0) {
        tip.hidden = true;
        return;
      }
      if (band) {
        const at = band.from + band.size * c;
        if (band.cross === "line") cross.append(s("path", { class: "ak-cross", d: `M${Math.round(at + band.size / 2) + 0.5},${band.span[0]}V${band.span[1]}` }));
        else if (band.dir === "x") cross.append(s("rect", { class: "ak-hover", x: at, y: band.span[0], width: band.size, height: band.span[1] - band.span[0] }));
        else cross.append(s("rect", { class: "ak-hover", x: band.span[0], y: at, width: band.span[1] - band.span[0], height: band.size }));
        for (const dot of scene.dots(c)) {
          cross.append(s("circle", { class: "ak-ring", cx: dot.at[0], cy: dot.at[1], r: 4, style: { fill: dot.color } }));
        }
      }
      showTip(scene.tip(c), si, pointer ?? scene.anchor(c, si), W, height);
    };
    live.show = showAt;

    if (band) {
      const over = s("rect", { class: "ak-over", x: 0, y: band.dir === "x" ? band.span[0] : band.from, width: W, height: band.dir === "x" ? band.span[1] - band.span[0] : band.size * band.count });
      const index = (e) => {
        const box = svg.getBoundingClientRect();
        const k = box.width ? W / box.width : 1;
        const p = [(e.clientX - box.left) * k, (e.clientY - box.top) * k];
        const c = bandAt(band.dir === "x" ? p[0] : p[1], band.from, band.size, band.count);
        return [c, p];
      };
      over.addEventListener("pointermove", (e) => {
        const [c, p] = index(e);
        showAt(c, null, [p[0], p[1]]);
      });
      over.addEventListener("pointerleave", () => showAt(null));
      live.prepend(over);
    }

    // One stop in the tab order for the whole chart; arrows move inside it.
    const first = cursor && scene.points.find((p) => p.s === cursor[0] && p.c === cursor[1]) ? cursor : scene.points[0] && [scene.points[0].s, scene.points[0].c];
    for (const p of scene.points) {
      const on = first && p.s === first[0] && p.c === first[1];
      const node = p.el ?? s("rect", { class: "ak-hit", x: p.x, y: p.y, width: p.w, height: p.h });
      node.setAttribute("tabindex", on ? "0" : "-1");
      node.setAttribute("role", "img");
      node.setAttribute("aria-label", p.name);
      p.node = node;
      node.addEventListener("focus", () => {
        cursor = [p.s, p.c];
        for (const q of scene.points) q.node.setAttribute("tabindex", q === p ? "0" : "-1");
        ring.replaceChildren();
        // A ring only for the keyboard: a click on a slice needs none.
        if (node.matches(":focus-visible")) {
          ring.append(
            p.d
              ? s("path", { class: "ak-focus", d: p.d })
              : s("rect", { class: "ak-focus", x: p.x - 3, y: p.y - 3, width: p.w + 6, height: p.h + 6, rx: p.round ? (p.w + 6) / 2 : 4 }),
          );
        }
        showAt(p.c, p.s);
      });
      node.addEventListener("blur", () => {
        ring.replaceChildren();
        showAt(null);
      });
      if (p.el) {
        node.addEventListener("pointermove", () => showAt(p.c, p.s));
        node.addEventListener("pointerleave", () => showAt(null));
      } else {
        live.append(node);
      }
    }
    live.append(ring);
    svg.append(live);
  }

  function showTip(content, si, at, W, height) {
    const rows = content.rows.map((row) =>
      h(
        "div",
        { class: "ak-tip-row", "data-on": si !== null && row.index === si },
        h("span", { class: "ak-tip-key", "data-none": row.color === null, style: row.color ? { "border-color": row.color } : null }),
        h("span", { class: "ak-tip-name", text: row.name }),
        h("span", { class: "ak-tip-value", text: row.value }),
      ),
    );
    tip.replaceChildren(h("div", { class: "ak-tip-head", text: content.head }), ...rows);
    tip.hidden = false;
    // The drawing may be zoomed: the tooltip is placed in the figure's own pixels.
    const z = m.zoom;
    const [tw, th] = [tip.offsetWidth, tip.offsetHeight];
    let x = at[0] * z + 14;
    if (x + tw > W * z) x = Math.max(at[0] * z - 14 - tw, 0);
    const y = Math.min(Math.max(at[1] * z - th / 2, 0), Math.max(height * z - th, 0));
    tip.style.transform = `translate(${Math.round(x)}px,${Math.round(y)}px)`;
  }

  function focusPoint(si, c) {
    const p = scene.points.find((q) => q.s === si && q.c === c);
    p?.node.focus({ preventScroll: true });
    return Boolean(p);
  }

  svg.addEventListener("keydown", (e) => {
    if (!cursor || e.altKey || e.ctrlKey || e.metaKey) return;
    const [si, c] = cursor;
    // Along the categories, and across the series; a horizontal chart turns the arrows with it.
    const along = m.horizontal ? { ArrowDown: 1, ArrowUp: -1 } : { ArrowRight: 1, ArrowLeft: -1 };
    const across = m.horizontal ? { ArrowRight: 1, ArrowLeft: -1 } : { ArrowUp: 1, ArrowDown: -1 };
    const cats = [...new Set(scene.points.map((p) => p.c))].sort((a, b) => a - b);
    let target = null;
    if (e.key in along || (m.type === "pie" && e.key in across)) {
      const step = along[e.key] ?? across[e.key];
      // The next category where this series has a value.
      const mine = scene.points.filter((p) => p.s === si).map((p) => p.c).sort((a, b) => a - b);
      const next = mine[mine.indexOf(c) + step];
      if (next !== undefined) target = [si, next];
    } else if (e.key in across) {
      const here = scene.points.filter((p) => p.c === c).map((p) => p.s).sort((a, b) => a - b);
      const next = here[here.indexOf(si) + across[e.key]];
      if (next !== undefined) target = [next, c];
    } else if (e.key === "Home" || e.key === "End") {
      const to = e.key === "Home" ? cats[0] : cats[cats.length - 1];
      target = [scene.points.some((p) => p.s === si && p.c === to) ? si : scene.points.find((p) => p.c === to).s, to];
    } else if (e.key === "Escape") {
      document.activeElement?.blur?.();
    } else {
      return;
    }
    // The chart keeps its keys: a deck around it must not turn the slide.
    e.preventDefault();
    e.stopPropagation();
    if (target) focusPoint(target[0], target[1]);
  });

  /** The numbers as a table, for a screen reader and for anyone who wants them exact. */
  function writeTable() {
    const data = scene.table;
    const head = h("tr", null, h("th", { scope: "col", text: "" }));
    const body = h("tbody");
    if (data) {
      head.append(h("th", { scope: "col", text: m.series[0]?.name ?? "Value" }));
      data.labels.forEach((label, i) => body.append(h("tr", null, h("th", { scope: "row", text: label }), h("td", { text: formatExact(data.values[i], m.unit) }))));
    } else {
      for (const sr of m.series) head.append(h("th", { scope: "col", text: sr.name }));
      m.labels.forEach((label, c) =>
        body.append(h("tr", null, h("th", { scope: "row", text: label }), ...m.series.map((sr) => h("td", { text: formatExact(sr.data[c], m.unit) })))),
      );
    }
    table.replaceChildren(h("caption", { text: m.title || TYPE_NAME[m.type] }), h("thead", null, head), body);
  }

  // Drawing changes the figure's height, which the observer would see as a
  // new resize inside its own delivery: draw after it, once.
  let queued = false;
  const observer = new ResizeObserver(() => {
    if (queued) return;
    queued = true;
    setTimeout(() => {
      queued = false;
      const [W, H] = measure();
      if (W !== size[0] || H !== size[1]) layout();
    }, 0);
  });
  observer.observe(figure);
  figure.layout = layout;
  onLayout(layout);
  loadFonts().then(layout);
  // The entrance plays once, not on every resize.
  figure.addEventListener("animationend", () => figure.classList.remove("ak-enter"), { once: true });
  figure.addEventListener("pointerenter", () => {
    const page = currentPage();
    if (page) page.active = figure;
  });

  /** Draws other data in the same place. */
  figure.update = (spec) => {
    m = checkColors(normalize({ ...spec, mount: undefined }));
    figure.classList.toggle("ak-fill", Boolean(m.fill));
    cursor = null;
    layout();
    return figure;
  };
  /** The chart as an SVG document that stands alone. */
  figure.svg = (options = {}) => {
    if (!svg.hasAttribute("width")) layout();
    return standaloneSvg(svg, { title: m.title, ...options });
  };
  /** The chart as a PNG `data:` URL, `width` pixels across (default twice its size on the page). */
  figure.png = async ({ width } = {}) => {
    await loadFonts();
    if (!svg.hasAttribute("width")) layout();
    const [, , vw, vh] = svg.getAttribute("viewBox").split(" ").map(Number);
    const [W, H] = [vw + 48, vh + 48];
    const out = Math.max(Math.round(width ?? W * 2), 16);
    return svgToPng(standaloneSvg(svg, { title: m.title, fonts: true, width: out, pad: 24 }), out, Math.round((out * H) / W));
  };
  return figure;
}
