// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.slides(markdown, options)`: the same Markdown as a document, one
// slide per screen. Slides are laid out on a fixed 1280 × 720 stage that is
// scaled to the window, so a deck looks the same on every screen and a
// capture of a slide is the same picture every time.

import { createChrome } from "../chrome.js";
import { addStyle, download, errorPanel, fileName, h } from "../dom.js";
import { isSection, slideFromHash, splitColumns, splitNotes, splitSlides } from "../doc/blocks.js";
import { PROSE } from "../doc/index.js";
import { parse, plainText } from "../doc/markdown.js";
import { render, sourceText } from "../doc/render.js";
import { loadFonts, MONO, SANS } from "../fonts.js";
import * as host from "../host.js";
import { look, preferLook, setLook } from "../looks.js";
import { lookMenu } from "../lookmenu.js";
import { onLayout, prepare, relayout, settle } from "../page.js";
import { snapshot } from "../raster.js";

const [STAGE_W, STAGE_H] = [1280, 720];
// The type size a slide starts at, and how far it may shrink to fit its text.
const [TYPE, TYPE_MIN] = [28, 16];
// The overview's space between slides and around them.
const [GAP, EDGE] = [24, 32];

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
.ak-cell{display:contents}
.ak-cols{display:flex;gap:56px;min-height:0}
.ak-slide>.ak-cols{flex:1 1 0}
.ak-col{flex:1 1 0;min-width:0;display:flex;flex-direction:column}
.ak-col>*{flex:none}
.ak-col>:last-child{margin-bottom:0}
.ak-slide.ak-section{justify-content:center;align-items:center;text-align:center;padding-bottom:112px}
.ak-slide.ak-section h2{font-size:2.3em;line-height:1.05;letter-spacing:-.03em;margin:0 0 .4em;max-width:16em}
.ak-slide.ak-section h2::before{content:"";display:block;width:40px;height:4px;margin:0 auto 36px;border-radius:2px;background:var(--accent)}
.ak-slide.ak-section p{font-size:1.05em;line-height:1.35;color:var(--mute);max-width:28em;margin:0}
.ak-notes{position:fixed;left:0;right:0;box-sizing:border-box;height:min(28vh,220px);overflow:auto;padding:14px 24px 16px;font-family:${SANS};
  border-top:1px solid var(--line);background:linear-gradient(var(--raised),var(--raised)),var(--ground);font-size:16px;line-height:1.5}
.ak-notes[hidden]{display:none}
.ak-notes-label{font:400 11px/1 ${MONO};letter-spacing:.08em;text-transform:uppercase;color:var(--mute);margin:0 0 10px}
.ak-notes p,.ak-notes ul,.ak-notes ol,.ak-notes pre{margin:0 0 .5em}
.ak-notes-none{color:var(--mute)}
@media screen{
  .ak-deck.ak-overview .ak-stage{left:0;right:0;width:auto;height:auto;box-sizing:border-box;display:grid;
    grid-template-columns:repeat(var(--cols,4),minmax(0,1fr));gap:${GAP}px;padding:${EDGE}px;align-content:start;overflow:auto}
  .ak-overview .ak-notes{display:none}
  .ak-overview .ak-cell{display:block;position:relative;aspect-ratio:16/9;overflow:hidden;border-radius:6px;box-shadow:0 0 0 1px var(--line);cursor:pointer;outline:none}
  .ak-overview .ak-cell.ak-pick{box-shadow:0 0 0 3px var(--accent)}
  .ak-overview .ak-slide{inset:auto;left:0;top:0;width:${STAGE_W}px;height:${STAGE_H}px;opacity:1;visibility:visible;
    transform:scale(var(--k,.2));transform-origin:0 0;transition:none;pointer-events:none}
}
.ak-slide-no{position:absolute;right:80px;bottom:34px;font:400 14px/1 ${MONO};letter-spacing:.06em;color:var(--mute)}
.ak-snapshot .ak-slide{opacity:1!important;visibility:visible!important}
@media print{
  @page{size:${STAGE_W}px ${STAGE_H}px;margin:0}
  html.ak-slides,html.ak-slides body{height:auto;overflow:visible}
  .ak-deck{position:static;overflow:visible}
  .ak-stage{position:static;transform:none!important;height:auto}
  .ak-slide{position:relative;inset:auto;width:${STAGE_W}px;height:${STAGE_H}px;opacity:1;visibility:visible;break-after:page;break-inside:avoid;transition:none}
  .ak-cell:last-child .ak-slide{break-after:auto}
  .ak-notes{display:none!important}
}
`;

const OPTIONS = ["look"];
let deck = null;

/** A slide's Markdown as nodes: its columns side by side under its heading. */
function slideNodes(markdown) {
  const { head, columns } = splitColumns(markdown);
  const draw = (text) => render(text, { ids: false, fill: true, zoom: 1.5 });
  if (columns.length < 2) return draw(markdown).nodes;
  return [...(head ? draw(head).nodes : []), h("div", { class: "ak-cols" }, columns.map((text) => h("div", { class: "ak-col" }, draw(text).nodes)))];
}

/**
 * A deck from Markdown: a line that is exactly `---` starts the next slide,
 * `|||` the next column, and a line that starts with `Note:` the speaker notes.
 * @param {string|Element} [markdown] the text, an element that holds it, or `"#id"` of a `<script type="text/markdown">`
 * @param {{ look?: string }} options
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
  const el = h("div", { class: "ak-deck", tabindex: "-1", role: "region", "aria-roledescription": "slide deck", "aria-label": document.title || "Slides" }, stage);
  const names = [];
  const notes = [];
  const pages = parts.map((part, i) => {
    const { body, notes: said } = splitNotes(part);
    const tree = parse(body);
    const kinds = tree.children.map((n) => n.type);
    // A slide that is only a title (and maybe a line under it) is a title slide.
    const title = tree.children[0]?.type === "heading" && tree.children[0].level === 1 && (kinds.length === 1 || (kinds.length === 2 && kinds[1] === "paragraph"));
    const kind = title ? " ak-title" : isSection(body) ? " ak-section" : "";
    const heading = tree.children.find((n) => n.type === "heading");
    names[i] = heading ? plainText(heading.children) : "";
    notes[i] = said ? h("div", { class: "ak-prose" }, render(said, { ids: false }).nodes) : h("p", { class: "ak-notes-none", text: "No notes on this slide." });
    const slide = h(
      "section",
      { class: `ak-slide ak-prose${kind}`, role: "group", "aria-roledescription": "slide", "aria-label": `${i + 1} of ${parts.length}${names[i] ? `: ${names[i]}` : ""}` },
      slideNodes(body),
      h("div", { class: "ak-slide-no", "aria-hidden": "true", text: String(i + 1).padStart(2, "0") }),
    );
    // In the overview the cell is what is picked; on a slide it is no box at all.
    stage.append(h("div", { class: "ak-cell", "data-slide": i }, slide));
    return slide;
  });
  if (failure) stage.append(h("section", { class: "ak-slide ak-on" }, failure));
  const notesBody = h("div");
  const notesBox = h("aside", { class: "ak-notes", "aria-label": "Speaker notes", hidden: true }, h("p", { class: "ak-notes-label", "aria-hidden": "true", text: "Notes" }), notesBody);
  el.append(notesBox);

  const count = pages.length;
  let index = slideFromHash(location.hash, count);
  let chrome = null;
  let ui = null;
  let grid = false;
  let pick = index;
  let cols = 1;
  const cells = pages.map((slide) => slide.parentElement);

  const show = (i, { hash = true } = {}) => {
    index = Math.min(Math.max(i, 0), Math.max(count - 1, 0));
    pages.forEach((slide, k) => {
      slide.classList.toggle("ak-on", k === index);
      slide.toggleAttribute("inert", k !== index);
      slide.setAttribute("aria-hidden", String(k !== index));
    });
    // The place is in the address, so a reload and a shared link keep it.
    if (hash && count && location.hash !== `#${index + 1}`) history.replaceState(null, "", `#${index + 1}`);
    if (notes[index]) notesBody.replaceChildren(notes[index]);
    if (grid) choose(index, { focus: false });
    sync();
  };
  const sync = () => {
    if (!ui) return;
    ui.step.set(count ? `${index + 1} / ${count}` : "0 / 0");
    ui.prev.el.toggleAttribute("disabled", index <= 0);
    ui.next.el.toggleAttribute("disabled", index >= count - 1);
    ui.full.set({ label: document.fullscreenElement ? "Leave full screen" : "Full screen", pressed: Boolean(document.fullscreenElement) });
    ui.notes.set({ label: notesBox.hidden ? "Show speaker notes" : "Hide speaker notes", pressed: !notesBox.hidden });
    ui.grid.set({ label: grid ? "Close all slides" : "All slides", pressed: grid });
  };

  /**
   * Scales the stage into the window above the notes and the bar; the rest
   * is ground. In the overview the stage is a grid of small slides instead.
   */
  const fit = () => {
    const bar = chrome?.height ?? 0;
    notesBox.style.bottom = `${bar}px`;
    if (grid) {
      cols = Math.min(Math.max(Math.round(innerWidth / 340), 1), 6);
      stage.style.setProperty("--cols", String(cols));
      stage.style.top = "0";
      stage.style.bottom = `${bar}px`;
      stage.style.transform = "none";
      const cell = cells[0]?.getBoundingClientRect().width ?? 0;
      stage.style.setProperty("--k", String(Math.max(cell / STAGE_W, 0.01)));
      return;
    }
    stage.style.bottom = "";
    const [w, hgt] = [innerWidth, innerHeight - bar - (notesBox.hidden ? 0 : notesBox.offsetHeight)];
    const k = Math.max(Math.min(w / STAGE_W, hgt / STAGE_H), 0.05);
    stage.style.top = `${hgt / 2}px`;
    stage.style.transform = `translate(-50%,-50%) scale(${k})`;
  };

  const toggleNotes = () => {
    notesBox.hidden = !notesBox.hidden;
    fit();
    sync();
  };

  /** Marks slide `i` in the overview, and moves the focus to it. */
  const choose = (i, { focus = true } = {}) => {
    if (!count) return;
    cells[pick]?.classList.remove("ak-pick");
    cells[pick]?.setAttribute("tabindex", "-1");
    pick = Math.min(Math.max(i, 0), count - 1);
    const cell = cells[pick];
    cell.classList.add("ak-pick");
    cell.setAttribute("tabindex", "0");
    if (focus) cell.focus({ preventScroll: true });
    cell.scrollIntoView?.({ block: "nearest" });
  };

  /** The overview: every slide in a grid, the one on screen picked. */
  const openGrid = () => {
    if (grid || !count) return;
    grid = true;
    el.classList.add("ak-overview");
    cells.forEach((cell, k) => {
      cell.setAttribute("role", "button");
      cell.setAttribute("tabindex", "-1");
      cell.setAttribute("aria-label", `Slide ${k + 1}${names[k] ? `: ${names[k]}` : ""}`);
      pages[k].setAttribute("inert", "");
    });
    fit();
    choose(index);
    sync();
  };
  const closeGrid = (open = index) => {
    if (!grid) return;
    grid = false;
    el.classList.remove("ak-overview");
    for (const cell of cells) {
      cell.classList.remove("ak-pick");
      for (const name of ["role", "tabindex", "aria-label"]) cell.removeAttribute(name);
    }
    stage.style.removeProperty("--cols");
    stage.style.removeProperty("--k");
    show(open);
    fit();
    el.focus({ preventScroll: true });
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
   * @param {{ width?: number, slide?: number, look?: string }} o `slide` counts from 1; default: the one on screen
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
    ui.grid = chrome.button({ label: "All slides", icon: "grid", onClick: () => (grid ? closeGrid() : openGrid()) });
    ui.notes = chrome.button({ label: "Show speaker notes", icon: "notes", onClick: toggleNotes });
    lookMenu(chrome);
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
    if ((e.key === " " || e.key === "Enter") && (tag === "BUTTON" || tag === "A")) return;
    if (grid) {
      const move = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: cols, ArrowUp: -cols }[e.key];
      if (move) choose(pick + move);
      else if (e.key === "Home") choose(0);
      else if (e.key === "End") choose(count - 1);
      else if (e.key === "Enter" || e.key === " ") closeGrid(pick);
      else if (e.key === "Escape" || e.key === "o" || e.key === "O") closeGrid();
      else if (e.key === "f" || e.key === "F") toggleFull();
      else return;
      e.preventDefault();
      return;
    }
    if (forward) show(index + 1);
    else if (back) show(index - 1);
    else if (e.key === "Home") show(0);
    else if (e.key === "End") show(count - 1);
    else if (e.key === "f" || e.key === "F") toggleFull();
    else if (e.key === "n" || e.key === "N") toggleNotes();
    // Not Esc: in full screen it already leaves full screen.
    else if (e.key === "o" || e.key === "O") openGrid();
    else return;
    e.preventDefault();
  };

  let down = null;
  let swiped = false;
  const swipe = (e) => {
    if (!down || grid) return;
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
    if (grid) {
      const cell = e.target.closest?.(".ak-cell");
      if (cell) closeGrid(Number(cell.dataset.slide));
      return;
    }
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
