// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.slides(markdown, options)`: the same Markdown as a document, one
// slide per screen. Slides are laid out on a fixed 1280 × 720 stage that is
// scaled to the window, so a deck looks the same on every screen and a
// capture of a slide is the same picture every time.

import { createChrome } from "../chrome.js";
import { addStyle, download, errorPanel, fileName, h } from "../dom.js";
import { splitSlides, slideFromHash } from "../doc/blocks.js";
import { PROSE } from "../doc/index.js";
import { plainText } from "../doc/markdown.js";
import { render, sourceText } from "../doc/render.js";
import { loadFonts, MONO } from "../fonts.js";
import * as host from "../host.js";
import { look, onLook, preferLook, setLook } from "../looks.js";
import { lookLabel, onLayout, prepare, relayout, settle, toggleLook } from "../page.js";
import { snapshot } from "../raster.js";

const [STAGE_W, STAGE_H] = [1280, 720];
// The type size a slide starts at, and how far it may shrink to fit its text.
const [TYPE, TYPE_MIN] = [28, 16];

const STYLE = `
html.ak-slides,html.ak-slides body{margin:0;height:100%;overflow:hidden;background:var(--ground)}
.ak-deck{position:fixed;inset:0;overflow:hidden;background:var(--ground);touch-action:pan-y;outline:none}
.ak-stage{position:absolute;left:50%;top:50%;width:${STAGE_W}px;height:${STAGE_H}px;transform-origin:50% 50%}
.ak-slide{position:absolute;inset:0;box-sizing:border-box;display:flex;flex-direction:column;padding:64px 80px 76px;
  font-size:${TYPE}px;line-height:1.4;background:var(--ground);opacity:0;visibility:hidden;overflow:hidden}
.ak-slide.ak-on{opacity:1;visibility:visible}
@media (prefers-reduced-motion:no-preference){.ak-slide{transition:opacity .18s ease-out,visibility .18s}}
.ak-slide>*{flex:none}
.ak-slide h1,.ak-slide h2{font-size:1.6em;line-height:1.12;letter-spacing:-.022em;margin:0 0 .75em}
.ak-slide h3{font-size:1.05em;line-height:1.3;margin:0 0 .5em}
.ak-slide h4,.ak-slide h5,.ak-slide h6{font:400 .55em/1.4 ${MONO};letter-spacing:.08em;text-transform:uppercase;color:var(--mute);margin:0 0 1.2em}
.ak-slide p,.ak-slide ul,.ak-slide ol,.ak-slide blockquote,.ak-slide pre,.ak-slide .ak-table{margin:0 0 .7em}
.ak-slide li{margin:.36em 0}
.ak-slide pre{font-size:.74em}
.ak-slide table{font-size:.8em}
.ak-slide img{max-height:420px}
.ak-slide .ak-figure{flex:1 1 0;min-height:200px;display:flex;flex-direction:column;margin:0}
.ak-slide .ak-figure>.ak-error{font-size:14px}
.ak-slide.ak-title{justify-content:center;padding-bottom:112px}
.ak-slide.ak-title h1{font-size:2.85em;line-height:1.02;letter-spacing:-.035em;margin:0 0 .36em;max-width:15em}
.ak-slide.ak-title h1::before{content:"";display:block;width:56px;height:4px;margin-bottom:40px;border-radius:2px;background:var(--accent)}
.ak-slide.ak-title p{font-size:1.14em;line-height:1.35;color:var(--mute);max-width:30em;margin:0}
.ak-slide-no{position:absolute;right:80px;bottom:34px;font:400 14px/1 ${MONO};letter-spacing:.06em;color:var(--mute)}
.ak-snapshot .ak-slide{opacity:1!important;visibility:visible!important}
@media print{
  @page{size:${STAGE_W}px ${STAGE_H}px;margin:0}
  html.ak-slides,html.ak-slides body{height:auto;overflow:visible}
  .ak-deck{position:static;overflow:visible}
  .ak-stage{position:static;transform:none!important;height:auto}
  .ak-slide{position:relative;inset:auto;width:${STAGE_W}px;height:${STAGE_H}px;opacity:1;visibility:visible;break-after:page;break-inside:avoid;transition:none}
  .ak-slide:last-child{break-after:auto}
}
`;

const OPTIONS = ["look"];
let deck = null;

/**
 * A deck from Markdown: a line that is exactly `---` starts the next slide.
 * @param {string|Element} [markdown] the text, an element that holds it, or `"#id"` of a `<script type="text/markdown">`
 * @param {{ look?: "arakun"|"paper" }} options
 * @returns {{ el: HTMLElement, count: number, index: number, go(n: number): void, next(): void, prev(): void }} `go(1)` is the first slide
 */
export function slides(markdown, options = {}) {
  options = options ?? {};
  for (const key of Object.keys(options)) {
    if (!OPTIONS.includes(key)) throw new Error(`slides() has no "${key}": ${OPTIONS.join(", ")}`);
  }
  if (deck) throw new Error("a page holds one deck");
  prepare();
  addStyle("prose", PROSE);
  addStyle("slides", STYLE);
  if (options.look) preferLook(options.look);

  let parts = [];
  let failure = null;
  try {
    parts = splitSlides(sourceText(markdown));
    if (!parts.length) throw new Error("the deck has no slides: write Markdown, with a line of --- between slides");
  } catch (e) {
    failure = errorPanel(e, "slides");
  }
  const stage = h("div", { class: "ak-stage" });
  const el = h("div", { class: "ak-deck", role: "region", "aria-roledescription": "slide deck", "aria-label": document.title || "Slides" }, stage);
  const pages = parts.map((part, i) => {
    const { nodes, tree } = render(part, { ids: false, fill: true, zoom: 1.5 });
    const kinds = tree.children.map((n) => n.type);
    // A slide that is only a title (and maybe a line under it) is a title slide.
    const title = tree.children[0]?.type === "heading" && tree.children[0].level === 1 && (kinds.length === 1 || (kinds.length === 2 && kinds[1] === "paragraph"));
    const heading = tree.children.find((n) => n.type === "heading");
    const name = heading ? plainText(heading.children) : "";
    const slide = h(
      "section",
      { class: `ak-slide ak-prose${title ? " ak-title" : ""}`, role: "group", "aria-roledescription": "slide", "aria-label": `${i + 1} of ${parts.length}${name ? `: ${name}` : ""}` },
      nodes,
      h("div", { class: "ak-slide-no", "aria-hidden": "true", text: String(i + 1).padStart(2, "0") }),
    );
    stage.append(slide);
    return slide;
  });
  if (failure) stage.append(h("section", { class: "ak-slide ak-on" }, failure));

  const count = pages.length;
  let index = slideFromHash(location.hash, count);
  let chrome = null;
  let ui = null;

  const show = (i, { hash = true } = {}) => {
    index = Math.min(Math.max(i, 0), Math.max(count - 1, 0));
    pages.forEach((slide, k) => {
      slide.classList.toggle("ak-on", k === index);
      slide.toggleAttribute("inert", k !== index);
      slide.setAttribute("aria-hidden", String(k !== index));
    });
    // The place is in the address, so a reload and a shared link keep it.
    if (hash && count && location.hash !== `#${index + 1}`) history.replaceState(null, "", `#${index + 1}`);
    sync();
  };
  const sync = () => {
    if (!ui) return;
    ui.step.set(count ? `${index + 1} / ${count}` : "0 / 0");
    ui.prev.el.toggleAttribute("disabled", index <= 0);
    ui.next.el.toggleAttribute("disabled", index >= count - 1);
    ui.look.set({ label: lookLabel() });
    ui.full.set({ label: document.fullscreenElement ? "Leave full screen" : "Full screen", pressed: Boolean(document.fullscreenElement) });
  };

  /** Scales the stage into the window above the bar; the rest is ground. */
  const fit = () => {
    const [w, hgt] = [innerWidth, innerHeight - (chrome?.height ?? 0)];
    const k = Math.max(Math.min(w / STAGE_W, hgt / STAGE_H), 0.05);
    stage.style.top = `${hgt / 2}px`;
    stage.style.transform = `translate(-50%,-50%) scale(${k})`;
  };

  /** Shrinks a slide's type until its text fits; charts take what is left. */
  const fitText = () => {
    for (const slide of pages) {
      let size = TYPE;
      slide.style.fontSize = "";
      while (size > TYPE_MIN && slide.scrollHeight > slide.clientHeight + 1) {
        size -= 2;
        slide.style.fontSize = `${size}px`;
      }
    }
  };

  const toggleFull = () => {
    if (document.fullscreenElement) document.exitFullscreen?.();
    else document.documentElement.requestFullscreen?.().catch(() => chrome?.toast("This view cannot go full screen"));
  };

  /**
   * A PNG `data:` URL of one slide.
   * @param {{ width?: number, slide?: number, look?: "arakun"|"paper" }} o `slide` counts from 1; default: the one on screen
   */
  const capture = async (o = {}) => {
    const width = Math.max(Math.round(o.width ?? 1600), 16);
    const n = Math.min(Math.max(Math.round(o.slide ?? index + 1), 1), Math.max(count, 1)) - 1;
    const target = pages[n] ?? stage.firstElementChild;
    const was = look();
    let draw;
    try {
      if (o.look && o.look !== was) setLook(o.look);
      draw = snapshot(target, { width: STAGE_W, height: STAGE_H });
    } finally {
      if (look() !== was) setLook(was);
    }
    return draw({ width, height: Math.round(o.height ?? (width * STAGE_H) / STAGE_W) });
  };

  const start = () => {
    document.documentElement.classList.add("ak-slides");
    document.body.prepend(el);
    chrome = createChrome();
    ui = {};
    ui.prev = chrome.button({ label: "Previous slide", icon: "prev", onClick: () => show(index - 1) });
    ui.step = chrome.readout({ className: "step" });
    ui.next = chrome.button({ label: "Next slide", icon: "next", onClick: () => show(index + 1) });
    chrome.spacer();
    ui.look = chrome.button({ label: lookLabel(), icon: "look", onClick: toggleLook });
    ui.full = chrome.button({ label: "Full screen", icon: "full", onClick: toggleFull, narrowHide: true });
    chrome.menu({
      label: "Export",
      icon: "export",
      items: [
        {
          label: "PNG",
          hint: "this slide",
          onSelect: async () => {
            download(await capture({ width: 1920 }), `${fileName("slides")}-${index + 1}.png`);
            chrome.toast("Saved the slide as PNG");
          },
        },
        { label: "Print", hint: "or save as PDF", onSelect: () => print() },
      ],
    });
    show(index, { hash: location.hash !== "" });
    fit();

    addEventListener("resize", fit);
    document.addEventListener("fullscreenchange", () => {
      fit();
      sync();
    });
    onLook(sync);
    addEventListener("hashchange", () => show(slideFromHash(location.hash, count), { hash: false }));
    addEventListener("keydown", key);
    el.addEventListener("click", click);
    el.addEventListener("pointerdown", (e) => (down = e.pointerType === "touch" ? [e.clientX, e.clientY] : null));
    el.addEventListener("pointerup", swipe);
    onLayout(fitText, { frame: true });
    loadFonts().then(() => {
      fitText();
      relayout();
    });
  };

  const key = (e) => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const target = e.composedPath()[0];
    const tag = target instanceof Element ? target.tagName : "";
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target?.isContentEditable) return;
    // A box that scrolls keeps its arrows, and a focused button its space.
    const scrolls = target instanceof Element && target.closest?.("pre,.ak-table");
    const forward = e.key === "ArrowRight" || e.key === "PageDown" || (e.key === " " && !e.shiftKey);
    const back = e.key === "ArrowLeft" || e.key === "PageUp" || (e.key === " " && e.shiftKey);
    if ((forward || back) && e.key.startsWith("Arrow") && scrolls) return;
    if (e.key === " " && (tag === "BUTTON" || tag === "A")) return;
    if (forward) show(index + 1);
    else if (back) show(index - 1);
    else if (e.key === "Home") show(0);
    else if (e.key === "End") show(count - 1);
    else if (e.key === "f" || e.key === "F") toggleFull();
    else return;
    e.preventDefault();
  };

  let down = null;
  let swiped = false;
  const swipe = (e) => {
    if (!down) return;
    const [dx, dy] = [e.clientX - down[0], e.clientY - down[1]];
    down = null;
    if (Math.abs(dx) < 48 || Math.abs(dx) < Math.abs(dy) * 1.5) return;
    // The click that follows a swipe is not a tap on a third.
    swiped = true;
    setTimeout(() => (swiped = false), 400);
    show(index + (dx < 0 ? 1 : -1));
  };
  const click = (e) => {
    if (swiped || e.defaultPrevented || e.button !== 0) return;
    // A link, a button or a chart point is for itself; so is a selection being made.
    if (e.target.closest?.("a,button,input,pre,.ak-table,.ak-chart svg")) return;
    if (String(getSelection?.() ?? "")) return;
    const x = e.clientX / Math.max(innerWidth, 1);
    if (x < 1 / 3) show(index - 1);
    else if (x > 2 / 3) show(index + 1);
  };

  host.register({ kind: "slides", capture });
  if (document.body) start();
  else addEventListener("DOMContentLoaded", start, { once: true });
  settle();

  deck = {
    el,
    count,
    get index() {
      return index + 1;
    },
    go: (n) => show(Math.round(Number(n) || 1) - 1),
    next: () => show(index + 1),
    prev: () => show(index - 1),
    capture,
  };
  return deck;
}
