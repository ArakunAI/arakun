// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.diagram(source, options)`: nodes and labeled edges, laid out by
// the kit. This file is the glue: it reads the source, sizes the text,
// asks for the layout and the drawing, and runs the view (zoom and pan),
// the steps, the bar and the host hooks around them.

import { createChrome } from "../chrome.js";
import { Clock } from "../clock.js";
import { fontCss, loadFonts, MONO, SANS } from "../fonts.js";
import * as host from "../host.js";
import { look, onLook, preferLook, setLook, variables } from "../looks.js";
import { download } from "../scene/export.js";
import { embedScene } from "../scene/index.js";
import { applyStep, buildSvg, captionBlock } from "./flat.js";
import { normalize } from "./graph.js";
import { isoFrame } from "./iso.js";
import { layout } from "./layout.js";
import { parseMermaid } from "./parse.js";
import { plain, sizeGraph } from "./text.js";

const OPTIONS = ["mount", "direction", "flow", "steps", "look3d", "look", "zoom", "play", "stepSeconds", "title", "description"];
const STYLE = `
html.arakun-diagram-page,html.arakun-diagram-page body{margin:0;height:100%;overflow:hidden;background:var(--ground);color:var(--ink)}
.arakun-diagram-stage{position:fixed;left:0;right:0;top:0;overflow:hidden}
.arakun-diagram-stage.zooms{touch-action:none;cursor:grab;user-select:none;-webkit-user-select:none}
.arakun-diagram-stage.zooms.dragging{cursor:grabbing}
.arakun-diagram-stage>svg{display:block;width:100%;height:100%}
.arakun-diagram-inline{position:relative;max-width:100%}
.arakun-diagram-inline>svg{display:block;max-width:100%;height:auto;margin:0 auto}
.arakun-diagram-error{margin:0 0 12px;padding:10px 12px;border-radius:8px;border:1px solid #f85149;
  font:12px/1.5 ${MONO};white-space:pre-wrap;overflow-wrap:anywhere;color:var(--ink)}
.arakun-diagram-error b{display:block;font:500 12px/1.5 ${SANS};color:#f85149}
.arakun-diagram-caption{position:fixed;left:50%;transform:translateX(-50%);z-index:2147482000;
  box-sizing:border-box;width:max-content;max-width:min(560px,calc(100vw - 32px));padding:10px 14px;border-radius:8px;
  background:color-mix(in srgb,var(--ground) 92%,transparent);border:1px solid var(--line);
  -webkit-backdrop-filter:blur(10px);backdrop-filter:blur(10px);
  font:400 13px/1.45 ${SANS};color:var(--ink);pointer-events:none}
.arakun-diagram-caption small{display:block;margin-bottom:2px;font:400 10px/1.4 ${MONO};letter-spacing:.08em;color:var(--mute)}
.arakun-diagram-caption[hidden]{display:none}
`;
const PAD = 36;
/** A diagram is not drawn smaller than this to fit, nor larger than that. */
const MIN_FIT = 0.65;
const MAX_FIT = 1.25;
const STEP_SECONDS = 2.4;
const HOLD = 0.85;

let page = null;
let styled = false;
let canvas = null;

/** The page's diagram, once made: what `diagram()` returned. */
export const theDiagram = () => page;

/** Text widths from a canvas, in the fonts the drawing uses. */
function measure(text, font) {
  canvas ??= document.createElement("canvas").getContext("2d");
  canvas.font = `${font.weight ?? 400} ${font.size}px ${font.mono ? MONO : SANS}`;
  return canvas.measureText(text).width + (font.spacing ?? 0) * [...text].length;
}

/** Mermaid text, the id of an element that holds it, an element, or a graph. */
function read(source) {
  if (typeof source === "string" && /^#[^\s]+$/.test(source.trim())) {
    const holder = document.querySelector(source.trim());
    if (!holder) return { raw: { nodes: [] }, errors: [`there is no element ${source.trim()} to read the diagram from`] };
    source = holder.textContent;
  } else if (typeof Element !== "undefined" && source instanceof Element) {
    source = source.textContent;
  }
  if (typeof source === "string") {
    const parsed = parseMermaid(source);
    return { raw: parsed.graph, errors: parsed.errors.map((e) => `line ${e.line}: ${e.message}`) };
  }
  return { raw: source, errors: [] };
}

/**
 * Draws a diagram.
 * @param {string|Element|object} source Mermaid flowchart text, `"#id"` of the element that holds it, or `{ direction, nodes, edges, groups }`
 * @param {object} [options]
 * @param {Element} [options.mount] draw inside this element, sized to it, with no bar; without it the diagram fills the page
 * @param {boolean} [options.flow] dashes travel along every edge
 * @param {(string[]|{ ids: string[], caption?: string })[]} [options.steps] what each Guide step lights
 * @param {boolean} [options.look3d] start in the isometric rendering
 */
export function diagram(source, options = {}) {
  options = options ?? {};
  for (const key of Object.keys(options)) {
    if (!OPTIONS.includes(key)) throw new Error(`diagram() has no "${key}": ${OPTIONS.join(", ")}`);
  }
  if (!options.mount && (page || host.kind())) throw new Error("a page holds one diagram; pass { mount } to draw more");
  const d = new Diagram(source, options);
  if (!options.mount) {
    page = d.handle;
    host.register({ kind: "diagram", capture: (o) => d.capture(o) });
  }
  if (document.body) d.start();
  else addEventListener("DOMContentLoaded", () => d.start(), { once: true });
  return d.handle;
}

class Diagram {
  constructor(source, options) {
    this.options = options;
    this.mount = options.mount ?? null;
    this.failures = [];
    let raw = { nodes: [] };
    try {
      const got = read(source);
      this.failures.push(...got.errors);
      raw = got.raw;
      // Steps from the options replace the ones written in the text.
      if (raw && typeof raw === "object") raw = { ...raw, ...(options.steps ? { steps: options.steps } : {}), ...(options.direction ? { direction: options.direction } : {}) };
    } catch (e) {
      this.failures.push(e.message);
    }
    const { graph, errors } = normalize(raw);
    this.failures.push(...errors);
    this.graph = graph;
    this.steps = graph.steps;
    const query = new URLSearchParams(location.search);
    this.zooms = options.zoom ?? !this.mount;
    this.iso = !this.mount && (query.has("iso") ? query.get("iso") !== "0" : Boolean(options.look3d));
    this.flow = Boolean(options.flow);
    this.reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const n = this.steps.length;
    this.clock = new Clock({ seconds: Math.max(n, 1) * (Number(options.stepSeconds) || STEP_SECONDS), steps: n, hold: HOLD });
    this.clock.playing = false;
    if (n) {
      const first = Math.min(Math.max(Math.floor(Number(query.get("step")) || 1), 1), n);
      if (options.play && !query.has("step") && !this.reduced) this.clock.playing = true;
      else this.setGuide(first - 1);
    }
    this.view = { k: 1, x: 0, y: 0, moved: false };
    this.stage = null;
    this.handle = this.makeHandle();
  }

  makeHandle() {
    const d = this;
    return {
      kind: "diagram",
      /** The element the diagram is drawn in. */
      get el() {
        return d.el;
      },
      /** The graph as read: `{ direction, nodes, edges, groups, steps }`. */
      graph: d.graph,
      /** What could not be read, as shown in the page. */
      errors: d.failures,
      get steps() {
        return d.steps.length;
      },
      /** The step that is lit, from 1; 0 without steps. */
      get step() {
        return d.steps.length ? d.shownIndex() + 1 : 0;
      },
      /** Lights step `i` (from 1) and holds there. */
      setStep(i) {
        if (!d.steps.length) return;
        d.setGuide(Math.min(Math.max(Math.floor(i), 1), d.steps.length) - 1);
        d.push();
        d.sync();
      },
      next: () => d.stepBy(1),
      prev: () => d.stepBy(-1),
      play: () => d.setPlaying(true),
      pause: () => d.setPlaying(false),
      /** Back to the whole diagram, centered. */
      fit: () => d.resetView(),
      get look3d() {
        return d.iso;
      },
      /** Switches between the flat and the isometric rendering. */
      setLook3d: (on) => d.setIso(Boolean(on)),
      /** The flat drawing as an SVG document, colors written out. */
      svg: (o) => d.svgText(o),
    };
  }

  start() {
    if (!styled) {
      styled = true;
      const style = document.createElement("style");
      style.dataset.arakun = "diagram";
      style.textContent = STYLE;
      document.head.append(style);
    }
    look();
    this.el = document.createElement("div");
    if (this.mount) {
      this.el.className = "arakun-diagram-inline";
      this.mount.append(this.el);
    } else {
      preferLook(this.options.look ?? null);
      document.documentElement.classList.add("arakun-diagram-page");
      this.el.className = "arakun-diagram-stage";
      document.body.prepend(this.el);
      this.caption = document.createElement("div");
      this.caption.className = "arakun-diagram-caption";
      this.caption.setAttribute("role", "status");
      this.caption.hidden = true;
      document.body.append(this.caption);
      this.buildChrome();
      addEventListener("resize", () => this.resize());
      addEventListener("keydown", (e) => this.key(e));
      onLook(() => this.sync());
    }
    this.el.classList.toggle("zooms", this.zooms);
    if (this.zooms) this.listen();
    this.report();
    loadFonts().then(() => {
      try {
        this.draw();
      } catch (e) {
        this.fail(e.message);
      }
      if (!this.mount) {
        if (this.iso) this.setIso(true);
        else if (this.clock.playing) this.run();
        // The picture is in the page once the browser has laid it out.
        requestAnimationFrame(() => host.markReady());
      }
    });
  }

  // ---- errors ---------------------------------------------------------------------------

  /** Shows what could not be read. The rest of the diagram still draws. */
  report() {
    if (!this.failures.length) return;
    if (this.mount) {
      // In a document the message sits where the diagram is, not over the page.
      const box = document.createElement("div");
      box.className = "arakun-diagram-error";
      box.setAttribute("role", "alert");
      const title = document.createElement("b");
      title.textContent = "This diagram has an error";
      const body = document.createElement("span");
      body.textContent = this.failures.join("\n");
      box.append(title, body);
      this.el.append(box);
      for (const f of this.failures) host.errors.push(`diagram: ${f}`);
    } else {
      host.reportError(this.failures.join("\n"), "diagram");
    }
  }

  fail(message) {
    this.failures.push(message);
    if (this.mount) host.errors.push(`diagram: ${message}`);
    else host.reportError(message, "diagram");
  }

  // ---- the flat drawing ---------------------------------------------------------------------

  title() {
    return this.options.title ?? (this.mount ? "Diagram" : document.title || "Diagram");
  }

  description() {
    if (this.options.description) return this.options.description;
    const meta = this.mount ? null : document.querySelector('meta[name="description"]');
    const count = `${this.graph.nodes.length} nodes and ${this.graph.edges.length} edges`;
    return meta?.content ? `${meta.content} (${count})` : `A diagram of ${count}.`;
  }

  draw() {
    sizeGraph(this.graph, measure);
    this.laid = layout(this.graph);
    this.drawn = buildSvg(this.graph, this.laid, { title: this.title(), description: this.description() });
    const svg = this.drawn.svg;
    if (this.mount) {
      const [w, h] = [Math.ceil(this.laid.width) + 4, Math.ceil(this.laid.height) + 4];
      svg.setAttribute("viewBox", `-2 -2 ${w} ${h}`);
      svg.setAttribute("width", w);
      svg.setAttribute("height", h);
    }
    this.el.append(svg);
    this.resize();
    this.sync();
  }

  /** The room the drawing has, in CSS pixels. */
  room() {
    const bottom = this.chrome?.height ?? 0;
    const captions = this.steps.some((s) => s.caption) ? 76 : 0;
    const width = innerWidth;
    const height = innerHeight - bottom;
    return { width, height, usable: Math.max(height - captions, 80) };
  }

  resize() {
    if (this.mount || !this.drawn) return;
    const room = this.room();
    this.el.style.height = `${room.height}px`;
    this.caption.style.bottom = `${(this.chrome?.height ?? 0) + 14}px`;
    if (!this.view.moved) this.view = { ...this.fitted(room.width, room.usable), moved: false };
    this.applyView();
  }

  /**
   * The view a `width` × `height` room starts with: the whole diagram,
   * unless that would make it too small to read. Then it shows the part
   * where the flow starts, and the reader pans to the rest.
   */
  fitted(width, height) {
    const pad = Math.min(PAD, width * 0.05);
    const { width: w, height: h, direction } = this.laid;
    const whole = Math.min((width - 2 * pad) / Math.max(w, 1), (height - 2 * pad) / Math.max(h, 1));
    const k = Math.min(Math.max(whole, MIN_FIT), MAX_FIT);
    const place = (room, size, start) => (size <= room - 2 * pad ? (room - size) / 2 : start ? pad : room - pad - size);
    return { k, x: place(width, w * k, direction !== "RL"), y: place(height, h * k, direction !== "BT") };
  }

  applyView() {
    const { k, x, y } = this.view;
    this.drawn.view.setAttribute("transform", `translate(${x.toFixed(2)} ${y.toFixed(2)}) scale(${k.toFixed(4)})`);
  }

  resetView() {
    if (this.iso) return this.stage?.orbit.reset(!this.reduced);
    if (!this.drawn) return;
    this.view.moved = false;
    this.resize();
  }

  zoomAt(px, py, factor) {
    const v = this.view;
    const k = Math.min(Math.max(v.k * factor, 0.15), 6);
    const f = k / v.k;
    this.view = { k, x: px - (px - v.x) * f, y: py - (py - v.y) * f, moved: true };
    this.applyView();
  }

  /** Wheel, drag and pinch on the stage. */
  listen() {
    const el = this.el;
    const pointers = new Map();
    let pinch = 0;
    el.addEventListener(
      "wheel",
      (e) => {
        if (!this.drawn) return;
        e.preventDefault();
        const box = el.getBoundingClientRect();
        // A pinch on a trackpad arrives as a wheel with ctrl, in small steps.
        this.zoomAt(e.clientX - box.left, e.clientY - box.top, Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0016)));
      },
      { passive: false },
    );
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 && e.pointerType === "mouse") return;
      pointers.set(e.pointerId, [e.clientX, e.clientY]);
      el.setPointerCapture?.(e.pointerId);
      el.classList.add("dragging");
      pinch = 0;
    });
    el.addEventListener("pointermove", (e) => {
      const was = pointers.get(e.pointerId);
      if (!was || !this.drawn) return;
      pointers.set(e.pointerId, [e.clientX, e.clientY]);
      if (pointers.size === 1) {
        this.view.x += e.clientX - was[0];
        this.view.y += e.clientY - was[1];
        this.view.moved = true;
        this.applyView();
      } else if (pointers.size === 2) {
        const [a, b] = [...pointers.values()];
        const dist = Math.hypot(a[0] - b[0], a[1] - b[1]);
        const box = el.getBoundingClientRect();
        if (pinch > 0 && dist > 0) this.zoomAt((a[0] + b[0]) / 2 - box.left, (a[1] + b[1]) / 2 - box.top, dist / pinch);
        pinch = dist;
      }
    });
    const up = (e) => {
      pointers.delete(e.pointerId);
      pinch = 0;
      if (!pointers.size) el.classList.remove("dragging");
    };
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  }

  // ---- steps ------------------------------------------------------------------------------------

  /** The step that is lit, from 0. */
  index() {
    const n = this.steps.length;
    if (!n) return null;
    if (this.clock.guide) return this.clock.step - 1;
    return Math.min(Math.floor(this.clock.t * n), n - 1);
  }

  /** Guide mode, holding at step `i` (from 0). */
  setGuide(i) {
    const at = (i + HOLD) / this.steps.length;
    this.clock.guide = { at, to: at };
    this.clock.t = at;
    this.clock.playing = false;
  }

  stepBy(by) {
    const n = this.steps.length;
    if (!n) return;
    this.pull();
    this.setGuide((((this.index() + by) % n) + n) % n);
    this.push();
    this.sync();
  }

  setPlaying(on) {
    this.pull();
    if (this.steps.length) {
      if (on && this.clock.guide) {
        this.clock.t = this.index() / this.steps.length;
        this.clock.guide = null;
      }
      this.clock.playing = on;
      if (on) this.run();
    } else {
      this.paused = !on;
    }
    this.push();
    this.sync();
  }

  setMode(mode) {
    this.pull();
    if (mode === "guide") this.setGuide(this.index());
    else {
      this.clock.t = this.index() / this.steps.length;
      this.clock.guide = null;
      this.clock.playing = true;
      this.run();
    }
    this.push();
    this.sync();
  }

  /** In the isometric rendering the scene's clock runs: take its time into ours. */
  pull() {
    if (!this.iso || !this.stage) return;
    const c = this.stage.clock;
    if (!this.steps.length) {
      this.paused = !c.playing;
      return;
    }
    if (c.guide) this.setGuide(c.step - 1);
    else Object.assign(this.clock, { t: c.t, playing: c.playing, guide: null });
  }

  /** And give ours to the scene. */
  push() {
    if (!this.stage) return;
    const c = this.clock;
    const playing = this.steps.length ? c.playing : !this.paused && !this.reduced;
    Object.assign(this.stage.clock, { t: c.t, playing, guide: c.guide ? { ...c.guide } : null });
    this.stage.dirty = true;
  }

  /** Video: the steps play in a loop. Only this needs a frame loop. */
  run() {
    if (this.running) return;
    this.running = true;
    let last = performance.now();
    const tick = (now) => {
      if (!this.clock.playing || this.clock.guide || this.iso) {
        this.running = false;
        return;
      }
      const before = this.index();
      this.clock.tick(Math.min(Math.max((now - last) / 1000, 0), 0.1));
      last = now;
      if (this.index() !== before) this.sync();
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }

  /** Puts the drawing, the caption and the bar in line with the state. */
  sync() {
    const i = this.shownIndex();
    if (this.drawn && !this.iso) {
      applyStep(this.drawn, this.steps, i, { flow: this.flow });
      this.drawn.svg.classList.toggle("is-paused", Boolean(this.paused) && !this.steps.length);
    }
    const text = i === null ? "" : plain(this.steps[i].caption);
    if (this.caption && this.shownCaption !== `${i}:${text}`) {
      this.shownCaption = `${i}:${text}`;
      this.caption.hidden = !text;
      const small = document.createElement("small");
      small.textContent = `STEP ${i + 1} OF ${this.steps.length}`;
      this.caption.replaceChildren(small, text);
    }
    this.syncChrome(i);
  }

  /** The step on screen: the scene's own while the isometric rendering shows. */
  shownIndex() {
    const n = this.steps.length;
    if (!n || !this.iso || !this.stage) return this.index();
    const c = this.stage.clock;
    return c.guide ? c.step - 1 : Math.min(Math.floor(c.t * n), n - 1);
  }

  // ---- the isometric rendering ----------------------------------------------------------------------

  setIso(on) {
    if (this.mount) return;
    if (on && !this.stage) {
      // Nothing was laid out: there is nothing to stand up either.
      if (!this.laid) {
        this.iso = false;
        return;
      }
      const n = this.steps.length;
      try {
        this.stage = embedScene(
          { seconds: this.clock.seconds, steps: n, hold: HOLD, snap: true },
          isoFrame(this.graph, this.laid, { steps: this.steps, flow: this.flow }),
          {
            bar: (chrome, stage) => this.buildBar(chrome, stage),
            synced: () => this.iso && this.sync(),
          },
        );
      } catch (e) {
        this.fail(e.message);
      }
      // Without WebGL the scene has said so itself; the flat drawing stays.
      if (!this.stage?.renderer) {
        this.stage?.setShown(false);
        this.stage = null;
        on = false;
      }
    }
    if (on) {
      this.iso = true;
      this.push();
    } else {
      this.pull();
      this.iso = false;
      if (this.clock.playing && !this.clock.guide) this.run();
    }
    this.stage?.setShown(this.iso);
    this.el.hidden = this.iso;
    this.chrome.setHidden(this.iso);
    this.sync();
  }

  // ---- the bar ---------------------------------------------------------------------------------------

  buildChrome() {
    this.chrome = createChrome();
    this.ui = this.buildBar(this.chrome, null);
  }

  /** The diagram's controls, in its own bar or in the scene's. */
  buildBar(chrome, stage) {
    const ui = {};
    const n = this.steps.length;
    if (!stage) {
      if (n || this.flow) {
        ui.play = chrome.button({ label: "Play", icon: "play", onClick: () => this.setPlaying(n ? !this.clock.playing : Boolean(this.paused)) });
      }
      if (n) {
        ui.prev = chrome.button({ label: "Previous step", icon: "prev", onClick: () => this.stepBy(-1) });
        ui.step = chrome.readout({ className: "step" });
        ui.next = chrome.button({ label: "Next step", icon: "next", onClick: () => this.stepBy(1) });
      }
      chrome.spacer();
      if (n) {
        ui.mode = chrome.segmented({
          label: "Playback",
          options: [
            { value: "video", label: "Video" },
            { value: "guide", label: "Guide" },
          ],
          value: "guide",
          onChange: (v) => this.setMode(v),
        });
        chrome.separator();
      }
      ui.look = chrome.button({ label: "Look", icon: "look", onClick: () => setLook(look() === "arakun" ? "paper" : "arakun", { remember: true }) });
    }
    ui.iso = chrome.button({
      label: stage ? "Rendering: isometric. Switch to flat" : "Rendering: flat. Switch to isometric",
      icon: stage ? "lit" : "line",
      text: stage ? "Flat" : "Isometric",
      onClick: () => this.setIso(!stage),
    });
    if (!stage) {
      ui.reset = chrome.button({ label: "Reset view", icon: "camera", onClick: () => this.resetView() });
      ui.export = chrome.menu({
        label: "Export",
        icon: "export",
        items: [
          { label: "PNG", hint: "this view", onSelect: () => this.exportPng() },
          { label: "SVG", hint: "the diagram", onSelect: () => this.exportSvg() },
        ],
      });
    }
    return ui;
  }

  syncChrome(i) {
    const ui = this.ui;
    if (!ui) return;
    const guide = Boolean(this.clock.guide);
    const playing = this.steps.length ? this.clock.playing && !guide : !this.paused && !this.reduced;
    ui.play?.set(playing ? { label: "Pause", icon: "pause" } : { label: "Play", icon: "play" });
    ui.play?.show(!this.steps.length || !guide);
    ui.prev?.show(guide);
    ui.next?.show(guide);
    if (i !== null) ui.step?.set(`Step ${i + 1} of ${this.steps.length}`);
    ui.mode?.set(guide ? "guide" : "video");
    const other = look() === "arakun" ? "paper" : "arakun";
    ui.look.set({ label: `Look: ${look()}. Switch to ${other}` });
  }

  key(e) {
    if (this.iso || e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const target = e.composedPath()[0];
    const tag = target instanceof Element ? target.tagName : "";
    if (tag === "TEXTAREA" || tag === "SELECT" || tag === "INPUT" || target?.isContentEditable) return;
    const n = this.steps.length;
    if (e.key === " " && tag !== "BUTTON") {
      if (n && this.clock.guide) this.stepBy(1);
      else if (n || this.flow) this.setPlaying(n ? !this.clock.playing : Boolean(this.paused));
      else return;
    } else if ((e.key === "ArrowRight" || e.key === "ArrowLeft") && n) {
      this.stepBy(e.key === "ArrowRight" ? 1 : -1);
    } else if (e.key === "0") {
      this.resetView();
    } else if (e.key === "+" || e.key === "=" || e.key === "-") {
      const room = this.room();
      this.zoomAt(room.width / 2, room.usable / 2, e.key === "-" ? 1 / 1.25 : 1.25);
    } else {
      return;
    }
    e.preventDefault();
  }

  // ---- pictures ---------------------------------------------------------------------------------------

  name() {
    return (document.title || "diagram").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "diagram";
  }

  /**
   * The flat drawing as a new SVG element with its colors written out.
   * `view` gives the picture the stage's size and the viewer's zoom and
   * pan; without it the picture is the whole diagram.
   */
  picture({ look: name = look(), step, width, height, view = null, fonts = false } = {}) {
    const made = buildSvg(this.graph, this.laid, { look: name, title: this.title(), description: this.description() });
    const i = step === undefined ? this.index() : this.steps.length ? Math.min(Math.max(Math.floor(step), 1), this.steps.length) - 1 : null;
    applyStep(made, this.steps, i, { flow: false });
    const caption = i !== null && !view ? plain(this.steps[i].caption) : "";
    const pad = 28;
    let [w, h] = [Math.ceil(this.laid.width) + 2 * pad, Math.ceil(this.laid.height) + 2 * pad];
    if (caption) {
      made.svg.append(captionBlock([caption], `STEP ${i + 1} OF ${this.steps.length}`, pad, h + 4));
      h += 52;
      w = Math.max(w, measure(caption, { size: 13 }) + 2 * pad);
    }
    let box = [0, 0, w, h];
    if (view) {
      box = [0, 0, view.width, view.height];
      made.view.setAttribute("transform", `translate(${view.x.toFixed(2)} ${view.y.toFixed(2)}) scale(${view.k.toFixed(4)})`);
    } else {
      made.view.setAttribute("transform", `translate(${((w - this.laid.width) / 2).toFixed(2)} ${pad})`);
    }
    const outW = Math.round(width ?? box[2]);
    const outH = Math.round(height ?? (outW * box[3]) / box[2]);
    made.svg.setAttribute("viewBox", box.join(" "));
    made.svg.setAttribute("width", outW);
    made.svg.setAttribute("height", outH);
    const ground = document.createElementNS("http://www.w3.org/2000/svg", "rect");
    for (const [k, v] of Object.entries({ x: 0, y: 0, width: box[2], height: box[3], fill: variables(name)["--ground"] })) ground.setAttribute(k, v);
    made.style.after(ground);
    // A picture drawn from the SVG cannot reach the page's fonts.
    if (fonts) made.style.textContent = fontCss() + made.style.textContent;
    return { svg: made.svg, width: outW, height: outH };
  }

  svgText(o = {}) {
    return new XMLSerializer().serializeToString(this.picture(o).svg);
  }

  /**
   * A PNG `data:` URL of the diagram, without the bar.
   * @param {{ width?: number, height?: number, step?: number, look?: string, view?: "current" }} o
   */
  async capture(o = {}) {
    if (this.iso && this.stage) {
      const n = this.steps.length;
      const t = o.step && n ? (Math.min(Math.max(Math.floor(o.step), 1), n) - 1 + HOLD) / n : o.t;
      return this.stage.capture({ ...o, t });
    }
    if (!this.laid) throw new Error("the diagram did not draw");
    let view = null;
    if (o.view === "current") {
      const room = this.room();
      view = { ...this.view, width: room.width, height: room.height };
    }
    const p = this.picture({ look: o.look, step: o.step, width: o.width ?? 1600, height: o.height, view, fonts: true });
    const text = new XMLSerializer().serializeToString(p.svg);
    const image = new Image();
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(text)}`;
    await image.decode();
    const out = document.createElement("canvas");
    out.width = p.width;
    out.height = p.height;
    out.getContext("2d").drawImage(image, 0, 0, p.width, p.height);
    return out.toDataURL("image/png");
  }

  async exportPng() {
    const width = Math.max(1600, Math.round(innerWidth * (devicePixelRatio || 1)));
    download(await this.capture({ width, view: "current" }), `${this.name()}.png`);
    this.chrome.toast("Saved the view as PNG");
  }

  exportSvg() {
    download(URL.createObjectURL(new Blob([this.svgText()], { type: "image/svg+xml" })), `${this.name()}.svg`);
    this.chrome.toast("Saved the diagram as SVG");
  }
}
