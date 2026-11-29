// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.scene(options, frame)`: an animated 3D scene that fills the page.
// The frame function returns shapes for a moment; this file runs the
// clocks, the camera, the two canvases (3D below, text above), the control
// bar and the host hooks around it.

import { createChrome } from "../chrome.js";
import { Clock } from "../clock.js";
import { loadFonts, MONO } from "../fonts.js";
import * as host from "../host.js";
import { look, onLook, paletteOf, preferLook, setLook } from "../looks.js";
import { animatedSvg } from "./animate.js";
import { ISO, NO_LENS, Orbit, fit, lens, makeView, mapping, projRest } from "./camera.js";
import { download, recordLoop } from "./export.js";
import { layout, paint, textExtent } from "./overlay.js";
import { extent, grow, prepare } from "./prepare.js";
import { LINE_WIDTH, SceneRenderer } from "./render.js";
import { flatten } from "./shapes.js";
import { paintParts, toSvg, vectorParts } from "./svg.js";

const OPTIONS = ["name", "about", "seconds", "steps", "hold", "look", "style", "render"];
const STYLE = `
html,body{margin:0;height:100%;overflow:hidden;background:var(--ground);color:var(--ink)}
.arakun-stage{position:fixed;inset:0;touch-action:none;cursor:grab;user-select:none;-webkit-user-select:none}
.arakun-stage:active{cursor:grabbing}
.arakun-stage[hidden]{display:none}
.arakun-stage canvas{position:absolute;inset:0;width:100%;height:100%;display:block}
`;

let active = null;
let current = null;

/** The page's scene, once made: what `scene()` returned. */
export const theScene = () => current;

/**
 * Starts the page's scene.
 * @param {{ seconds?: number, steps?: number, hold?: number, look?: "arakun"|"paper", style?: "soft", render?: "line"|"lit" }} options
 * @param {(clocks: { t: number, tau: number }) => unknown} frame returns the shapes to draw, arrays in arrays allowed
 */
export function scene(options, frame) {
  if (typeof options === "function") [options, frame] = [{}, options];
  options = options ?? {};
  if (typeof frame !== "function") throw new Error("scene(options, frame): frame is a function that returns shapes");
  for (const key of Object.keys(options)) {
    if (!OPTIONS.includes(key)) throw new Error(`scene() has no "${key}": ${OPTIONS.join(", ")}`);
  }
  if (active) throw new Error("a page holds one scene");
  const stage = new Stage(options, frame);
  active = stage;
  host.register({ kind: "scene", capture: (o) => stage.capture(o) });
  if (document.body) stage.start();
  else addEventListener("DOMContentLoaded", () => stage.start(), { once: true });
  return (current = stage.handle());
}

/**
 * A scene inside another artifact kind: a diagram's isometric rendering.
 * The caller keeps the host hooks. `hooks.bar(chrome, stage)` adds its
 * controls to the scene's bar; `hooks.synced()` runs when the bar is
 * brought in line with the clock.
 */
export function embedScene(options, frame, hooks = {}) {
  const stage = new Stage(options, frame, hooks);
  stage.start();
  return stage;
}

class Stage {
  constructor(options, frame, hooks = {}) {
    this.frame = frame;
    this.hooks = hooks;
    this.shown = true;
    this.clock = new Clock(options);
    this.soft = options.style === "soft";
    const asked = new URLSearchParams(location.search).get("render");
    this.mode = [asked, options.render].find((m) => m === "line" || m === "lit") ?? "line";
    // Drawn as flat paths on a 2D canvas instead of with WebGL: asked for
    // with `?render=svg`, or all there is when the browser gives no WebGL.
    this.vector = asked === "svg";
    // Seconds a vector frame took, smoothed: sets how often it draws.
    this.cost = 0;
    this.drawn = 0;
    this.wanted = options.look ?? null;
    this.dirty = true;
    this.failed = false;
    this.cached = null;
    this.recording = null;
    this.last = 0;
    // Until measured: something to stand on.
    this.rest = { frame: [-50, -50, 50, 50], box: { min: [-50, -50, -50], max: [50, 50, 50] } };
  }

  start() {
    preferLook(this.wanted);
    const style = document.createElement("style");
    style.dataset.arakun = "scene";
    style.textContent = STYLE;
    document.head.append(style);

    this.el = document.createElement("div");
    this.el.className = "arakun-stage";
    this.gl = document.createElement("canvas");
    this.gl.setAttribute("role", "img");
    this.gl.setAttribute("aria-label", document.title || "Scene");
    this.text = document.createElement("canvas");
    this.text.setAttribute("aria-hidden", "true");
    this.el.append(this.gl, this.text);
    document.body.prepend(this.el);
    this.ctx = this.text.getContext("2d");

    // No GPU, a VM, a blocked driver: the scene still plays, drawn flat.
    // Asked on a canvas of its own first, because three.js logs errors
    // when it gets no context and a host reads the console.
    if (!this.vector) {
      const probe = document.createElement("canvas").getContext("webgl2");
      if (!probe) this.vector = true;
      // A browser keeps only so many contexts alive: give this one back now.
      probe?.getExtension("WEBGL_lose_context")?.loseContext();
    }
    if (!this.vector) {
      try {
        this.renderer = new SceneRenderer(this.gl);
      } catch {
        this.vector = true;
        // A canvas that was asked for WebGL may refuse a 2D context.
        const fresh = this.gl.cloneNode();
        this.gl.replaceWith(fresh);
        this.gl = fresh;
      }
    }
    if (this.vector) {
      this.mode = "line";
      this.flat = this.gl.getContext("2d", { alpha: false });
    }
    this.orbit = new Orbit(
      this.el,
      () => this.metrics().center,
      () => (this.dirty = true),
    );
    this.reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (this.reduced) this.clock.playing = false;
    this.buildChrome();
    this.measure();

    addEventListener("resize", () => (this.dirty = true));
    addEventListener("keydown", (e) => this.key(e));
    onLook(() => {
      this.dirty = true;
      this.syncChrome();
    });
    loadFonts().then(() => {
      this.dirty = true;
      this.tick(performance.now());
      host.markReady();
    });
  }

  /** What the page's script gets back: enough to drive the scene from code. */
  handle() {
    const stage = this;
    return {
      play: () => ((stage.clock.playing = true), undefined),
      pause: () => ((stage.clock.playing = false), undefined),
      seek(t) {
        stage.clock.seek(t);
        stage.dirty = true;
      },
      /** `"line"` or `"lit"`. */
      setRender: (mode) => stage.setMode(mode),
      /** `"webgl"`, or `"vector"` where the browser gives no WebGL (or the URL says `?render=svg`). */
      get drawing() {
        return stage.vector ? "vector" : "webgl";
      },
      /** Turns the camera to `azimuth` and `elevation` degrees; the isometric view is 45 and about 35.26. */
      orbit(azimuth, elevation) {
        stage.orbit.az = (azimuth * Math.PI) / 180;
        stage.orbit.el = (elevation * Math.PI) / 180;
        stage.dirty = true;
      },
      resetCamera: () => stage.orbit.reset(false),
      /** The frame on screen as an SVG document (the line rendering). */
      svg: () => stage.svg(),
      /**
       * One loop as one animated SVG document (the line rendering, from the
       * isometric view), themeable with `--iso-ink`, `--iso-ground`,
       * `--iso-accent` and `--iso-dark`.
       * @param {{ fps?: number, width?: number, look?: "arakun"|"paper", ground?: boolean, tolerance?: number }} [options]
       */
      animatedSvg: (options) => stage.animatedSvg(options),
    };
  }

  // ---- the frame function ------------------------------------------------------

  /** The prepared shapes at a moment, or the last good ones when it throws. */
  shapesAt(t, tau) {
    if (this.cached && this.cached.t === t && this.cached.tau === tau) return this.cached.prepared;
    try {
      const prepared = prepare(flatten(this.frame({ t, tau })));
      this.cached = { t, tau, prepared };
      if (this.failed) {
        this.failed = false;
        host.clearError();
      }
      return prepared;
    } catch (e) {
      // The loop goes on: the next frame, or a saved fix, may draw again.
      this.failed = true;
      host.reportError(e, "frame");
      return this.cached?.prepared ?? { items: [], texts: [], camera: null };
    }
  }

  /**
   * The view the scene rests in: the bounds of its world over the loop,
   * grown evenly so the drawing sits in the middle and captions and labels
   * still fit.
   */
  measure() {
    const view = makeView(ISO.az, ISO.el, [0, 0, 0]);
    let [world, all, box] = [null, null, null];
    for (let i = 0; i <= 48; i++) {
      const t = i / 48;
      let prepared;
      try {
        prepared = prepare(flatten(this.frame({ t, tau: t * this.clock.seconds })));
      } catch (e) {
        this.failed = true;
        host.reportError(e, "frame");
        break;
      }
      const e = extent(prepared.items, view);
      if (e) {
        world = grow(world, e.screen);
        box = box
          ? { min: box.min.map((v, k) => Math.min(v, e.box.min[k])), max: box.max.map((v, k) => Math.max(v, e.box.max[k])) }
          : e.box;
      }
      all = grow(all, textExtent(prepared.texts));
    }
    all = grow(all, world);
    if (!all) return;
    let frame = all;
    if (world) {
      const [cx, cy] = [(world[0] + world[2]) / 2, (world[1] + world[3]) / 2];
      const [hw, hh] = [Math.max(cx - all[0], all[2] - cx), Math.max(cy - all[1], all[3] - cy)];
      frame = [cx - hw, cy - hh, cx + hw, cy + hh];
    }
    this.rest = { frame, box: box ?? this.rest.box };
  }

  // ---- layout ----------------------------------------------------------------------

  /**
   * Where things land for a stage of `width` × `height` CSS pixels with
   * `bottom` of them under the bar.
   */
  metrics(width = this.el.clientWidth, height = this.el.clientHeight, bottom = this.chrome?.height ?? 0) {
    const frame = this.rest.frame;
    const pad = width * 0.04;
    const k = fit(frame, width, height - bottom, pad);
    return {
      width,
      height,
      k,
      center: [width / 2, (height - bottom) / 2],
      middle: [(frame[0] + frame[2]) / 2, (frame[1] + frame[3]) / 2],
      visible: [0, 0, width, height - bottom],
    };
  }

  /**
   * Everything a picture needs: the shapes, the view and the maps to pixels.
   * `camera` is the viewer's: `null` for the resting view.
   */
  compose(t, tau, m, camera) {
    const prepared = this.shapesAt(t, tau);
    const box = this.rest.box;
    const pivot = box.min.map((v, i) => (v + box.max[i]) / 2);
    const view = makeView(camera?.az ?? ISO.az, camera?.el ?? ISO.el, pivot);
    const shot = prepared.camera ? lens(view.su(prepared.camera.focus), prepared.camera.zoom, m.middle) : NO_LENS;
    const map = mapping({ center: m.center, k: m.k, middle: m.middle, lens: shot, zoom: camera?.zoom ?? 1, pan: camera?.pan ?? [0, 0] });
    return {
      prepared,
      view,
      map,
      box,
      toPx(p) {
        const s = view.su(p);
        return [map.a * s[0] + map.b[0], map.a * s[1] + map.b[1]];
      },
      toPxFixed(p) {
        const s = projRest(p);
        return [m.center[0] + m.k * (s[0] - m.middle[0]), m.center[1] + m.k * (s[1] - m.middle[1])];
      },
    };
  }

  palette(name = look()) {
    return { ...paletteOf(name), soft: this.soft };
  }

  /** Draws the 3D picture into the WebGL canvas and returns the text marks. */
  render(c, m, scale, palette, mode, lineWidth) {
    const [w, h] = [Math.round(m.width * scale), Math.round(m.height * scale)];
    if (this.vector) {
      const ctx = this.flat;
      if (this.gl.width !== w || this.gl.height !== h) {
        this.gl.width = w;
        this.gl.height = h;
      }
      ctx.setTransform(scale, 0, 0, scale, 0, 0);
      ctx.fillStyle = `rgb(${palette.ground.map((v) => Math.round(v * 255)).join(" ")})`;
      ctx.fillRect(0, 0, m.width, m.height);
      const parts = vectorParts({ items: c.prepared.items, view: c.view, toPx: c.toPx, palette });
      paintParts(ctx, parts, lineWidth, () => this.scratch(w, h, scale));
    } else {
      this.renderer.setSize(w, h);
      this.renderer.draw({ items: c.prepared.items, view: c.view, map: c.map, scale, palette, mode, box: c.box, lineWidth: lineWidth * scale });
    }
    return layout(c.prepared.texts, { k: m.k, toPx: c.toPx, toPxFixed: c.toPxFixed, frame: m.visible, palette, lineWidth });
  }

  /** A second 2D canvas the size of the picture, where a fading shape is drawn before it is laid in. */
  scratch(w, h, scale) {
    this.aside ??= document.createElement("canvas").getContext("2d");
    const ctx = this.aside;
    if (ctx.canvas.width !== w || ctx.canvas.height !== h) {
      ctx.canvas.width = w;
      ctx.canvas.height = h;
    }
    ctx.setTransform(scale, 0, 0, scale, 0, 0);
    return ctx;
  }

  draw() {
    const m = this.metrics();
    if (m.width < 2 || m.height < 2) return;
    const scale = Math.min(devicePixelRatio || 1, 3);
    const c = this.compose(this.clock.t, this.clock.tau, m, this.orbit);
    const marks = this.render(c, m, scale, this.palette(), this.mode, LINE_WIDTH);
    const [w, h] = [Math.round(m.width * scale), Math.round(m.height * scale)];
    if (this.text.width !== w || this.text.height !== h) {
      this.text.width = w;
      this.text.height = h;
    }
    this.ctx.setTransform(scale, 0, 0, scale, 0, 0);
    this.ctx.clearRect(0, 0, m.width, m.height);
    paint(this.ctx, marks, LINE_WIDTH, MONO);
    this.recording?.frame(this.gl, this.text);
    this.dirty = false;
  }

  /** Shows or hides the scene and its bar. Hidden, it does not run. */
  setShown(on) {
    this.shown = on;
    if (this.el) this.el.hidden = !on;
    this.chrome?.setHidden(!on);
    this.dirty = true;
  }

  tick(now) {
    const dt = Math.min(Math.max((now - this.last) / 1000, 0), 0.1);
    this.last = now;
    if (!this.shown) {
      requestAnimationFrame((n) => this.tick(n));
      return;
    }
    this.clock.tick(dt);
    const gliding = this.orbit.tick(dt);
    // Vector frames are drawn on the CPU: at most 30 a second, and fewer
    // when one takes long, so the page stays light and the bar answers.
    const due = !this.vector || now - this.drawn >= Math.max(1000 / 30, this.cost * 2000) - 1;
    if ((this.clock.moving || gliding || this.dirty || this.recording) && due) {
      this.draw();
      if (this.vector) {
        const took = (performance.now() - now) / 1000;
        this.cost += (took - this.cost) * 0.2;
        this.drawn = now;
      }
      this.syncChrome();
    }
    requestAnimationFrame((n) => this.tick(n));
  }

  // ---- host hooks --------------------------------------------------------------------

  /**
   * A PNG `data:` URL of the scene, without the bar.
   * @param {object} o
   * @param {number} [o.width] pixels across (default 1600)
   * @param {number} [o.height] default: as tall as the scene needs
   * @param {number} [o.t] story time 0..1 (default: where the page is)
   * @param {number} [o.tau] ambient seconds (default: `t` × the loop, or where the page is)
   * @param {"arakun"|"paper"} [o.look]
   * @param {"line"|"lit"} [o.render]
   * @param {number[]} [o.orbit] `[azimuth, elevation]` in degrees (default: the isometric view)
   * @param {number} [o.zoom] closer than the resting view
   * @param {"current"} [o.view] the camera as the viewer left it
   */
  async capture(o = {}) {
    const picture = this.picture(o);
    const out = document.createElement("canvas");
    out.width = picture.width;
    out.height = picture.height;
    const ctx = out.getContext("2d");
    ctx.drawImage(this.gl, 0, 0);
    paint(ctx, picture.marks, picture.lineWidth, MONO);
    // The page's own picture comes back before the browser paints again.
    this.draw();
    return out.toDataURL("image/png");
  }

  /** Renders the picture a capture or an export asks for into the WebGL canvas. */
  picture(o) {
    const width = Math.max(Math.round(o.width ?? 1600), 16);
    const frame = this.rest.frame;
    const pad = width * 0.04;
    const live = this.metrics();
    const current = o.view === "current";
    let height = o.height;
    if (!height) {
      // The viewer's picture keeps the stage's shape; the resting one is as
      // tall as the scene needs.
      const aspect = current
        ? (live.height - (this.chrome?.height ?? 0)) / live.width
        : (frame[3] - frame[1]) / Math.max(frame[2] - frame[0], 1);
      height = current ? width * aspect : (width - 2 * pad) * aspect + 2 * pad;
    }
    height = Math.max(Math.ceil(height), 16);
    const m = this.metrics(width, height, 0);
    const t = o.t ?? this.clock.t;
    const tau = o.tau ?? (o.t === undefined ? this.clock.tau : t * this.clock.seconds);
    let camera = null;
    if (current) {
      const s = width / live.width;
      camera = { az: this.orbit.az, el: this.orbit.el, zoom: this.orbit.zoom, pan: this.orbit.pan.map((v) => v * s) };
    } else if (o.orbit || o.zoom) {
      camera = {
        az: ((o.orbit?.[0] ?? 45) * Math.PI) / 180,
        el: o.orbit ? (o.orbit[1] * Math.PI) / 180 : ISO.el,
        zoom: o.zoom ?? 1,
        pan: [0, 0],
      };
    }
    const lineWidth = Math.max(width / 1000, 1) * LINE_WIDTH;
    const palette = this.palette(o.look ?? look());
    const c = this.compose(t, tau, m, camera);
    const marks = this.render(c, m, 1, palette, o.render === "lit" ? "lit" : o.render === "line" ? "line" : this.mode, lineWidth);
    return { width, height, marks, lineWidth, c, m, palette };
  }

  // ---- controls ------------------------------------------------------------------------

  setMode(mode) {
    if (mode !== "line" && mode !== "lit") throw new Error(`no rendering "${mode}": line, lit`);
    // Light and shadow need WebGL.
    this.mode = this.vector ? "line" : mode;
    this.dirty = true;
    this.syncChrome();
  }

  buildChrome() {
    const chrome = (this.chrome = createChrome());
    const clock = this.clock;
    const touch = () => (this.dirty = true);
    this.ui = {};
    const ui = this.ui;
    ui.play = chrome.button({
      label: "Pause",
      icon: "pause",
      onClick: () => {
        clock.toggle();
        touch();
      },
    });
    ui.prev = chrome.button({
      label: "Previous step",
      icon: "prev",
      onClick: () => {
        clock.stepBy(-1);
        touch();
      },
    });
    ui.step = chrome.readout({ className: "step" });
    ui.next = chrome.button({
      label: "Next step",
      icon: "next",
      onClick: () => {
        clock.stepBy(1);
        touch();
      },
    });
    ui.timeline = chrome.slider({
      label: "Timeline",
      describe: (v) => `${(v * clock.seconds).toFixed(1)} of ${clock.seconds.toFixed(1)} seconds`,
      onInput: (v) => {
        clock.seek(v);
        touch();
      },
    });
    ui.time = chrome.readout({ narrowHide: true });
    ui.spacer = chrome.spacer();
    if (clock.steps) {
      ui.mode = chrome.segmented({
        label: "Playback",
        options: [
          { value: "video", label: "Video" },
          { value: "guide", label: "Guide" },
        ],
        value: "video",
        onChange: (v) => {
          clock.setMode(v);
          touch();
          this.syncChrome();
        },
      });
      chrome.separator();
    }
    ui.look = chrome.button({
      label: "Look",
      icon: "look",
      onClick: () => setLook(look() === "arakun" ? "paper" : "arakun", { remember: true }),
    });
    ui.render = chrome.button({
      label: "Rendering",
      icon: "line",
      onClick: () => this.setMode(this.mode === "line" ? "lit" : "line"),
    });
    this.hooks.bar?.(chrome, this);
    ui.reset = chrome.button({
      label: "Reset camera",
      icon: "camera",
      onClick: () => this.orbit.reset(!this.reduced),
    });
    ui.export = chrome.menu({
      label: "Export",
      icon: "export",
      items: [
        { label: "PNG", hint: "this frame", onSelect: () => this.exportPng() },
        { label: "SVG", hint: "this frame", onSelect: () => this.exportSvg() },
        { label: "Animated SVG", hint: "one loop", onSelect: () => this.exportAnimatedSvg() },
        { label: "WebM", hint: "one loop", onSelect: () => this.exportWebm() },
      ],
    });
    this.syncChrome();
  }

  syncChrome() {
    const { ui, clock } = this;
    if (!ui) return;
    const guide = clock.mode === "guide";
    ui.play.show(!guide);
    ui.timeline.show(!guide);
    ui.time.show(!guide);
    ui.prev.show(guide);
    ui.step.show(guide);
    ui.next.show(guide);
    ui.spacer.show(guide);
    ui.play.set(clock.playing ? { label: "Pause", icon: "pause" } : { label: "Play", icon: "play" });
    ui.timeline.set(clock.t);
    ui.time.set(`${(clock.t * clock.seconds).toFixed(1)} / ${clock.seconds.toFixed(1)} s`);
    if (guide) ui.step.set(`Step ${clock.step} of ${clock.steps}`);
    ui.mode?.set(clock.mode);
    const other = look() === "arakun" ? "paper" : "arakun";
    ui.look.set({ label: `Look: ${look()}. Switch to ${other}` });
    if (this.vector) {
      ui.render.set({ label: "Drawn without WebGL: lines only, no lit rendering", icon: "line" });
      ui.render.el.setAttribute("aria-disabled", "true");
    } else {
      ui.render.set(
        this.mode === "line"
          ? { label: "Rendering: line. Switch to lit", icon: "line" }
          : { label: "Rendering: lit. Switch to line", icon: "lit" },
      );
    }
    // A vector file of shaded pixels would be a lie; SVG is the line rendering.
    ui.export.items[1].show(this.mode === "line");
    ui.export.items[2].show(this.mode === "line");
    this.hooks.synced?.();
  }

  key(e) {
    if (!this.shown || e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const target = e.composedPath()[0];
    const tag = target instanceof Element ? target.tagName : "";
    const typing = tag === "TEXTAREA" || tag === "SELECT" || (tag === "INPUT" && !this.chrome.owns(e)) || target?.isContentEditable;
    if (typing) return;
    const guide = this.clock.mode === "guide";
    if (e.key === " ") {
      // A focused button takes its own space.
      if (tag === "BUTTON") return;
      e.preventDefault();
      if (guide) this.clock.stepBy(1);
      else this.clock.toggle();
    } else if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      // The timeline moves itself with the arrows.
      if (tag === "INPUT") return;
      const by = e.key === "ArrowRight" ? 1 : -1;
      e.preventDefault();
      if (guide) this.clock.stepBy(by);
      else this.clock.seek((((this.clock.t + by * 0.02) % 1) + 1) % 1);
    } else {
      return;
    }
    this.dirty = true;
    this.syncChrome();
  }

  // ---- exports -----------------------------------------------------------------------------

  name() {
    return (document.title || "scene").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "scene";
  }

  async exportPng() {
    const width = Math.max(1600, Math.round(this.el.clientWidth * (devicePixelRatio || 1)));
    const url = await this.capture({ width, view: "current" });
    download(url, `${this.name()}.png`);
    this.chrome.toast("Saved the frame as PNG");
  }

  svg() {
    const live = this.metrics();
    const p = this.picture({ width: live.width, height: live.height - this.chrome.height, view: "current", render: "line" });
    const svg = toSvg({ title: document.title || "Scene", items: p.c.prepared.items, marks: p.marks, view: p.c.view, toPx: p.c.toPx, width: p.width, height: p.height, palette: p.palette, lineWidth: LINE_WIDTH });
    this.draw();
    return svg;
  }

  exportSvg() {
    const svg = this.svg();
    download(URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" })), `${this.name()}.svg`);
    this.chrome.toast("Saved the frame as SVG");
  }

  /**
   * One loop as an animated SVG: `fps` samples a second (default 30), in a
   * picture `width` across (default 1000) that is as tall as the scene needs.
   */
  animatedSvg(o = {}) {
    const width = Math.max(Math.round(o.width ?? 1000), 16);
    const frame = this.rest.frame;
    const pad = width * 0.04;
    const height = Math.max(Math.ceil(((width - 2 * pad) * (frame[3] - frame[1])) / Math.max(frame[2] - frame[0], 1) + 2 * pad), 16);
    const m = this.metrics(width, height, 0);
    const palette = this.palette(o.look ?? look());
    const seconds = this.clock.seconds;
    const count = Math.max(Math.round(seconds * Math.min(Math.max(o.fps ?? 30, 1), 120)), 2);
    const lineWidth = Math.max(width / 1000, 1) * LINE_WIDTH;
    const frames = [];
    for (let i = 0; i < count; i++) {
      const t = i / count;
      const c = this.compose(t, t * seconds, m, null);
      frames.push({
        parts: vectorParts({ items: c.prepared.items, view: c.view, toPx: c.toPx, palette }),
        marks: layout(c.prepared.texts, { k: m.k, toPx: c.toPx, toPxFixed: c.toPxFixed, frame: m.visible, palette, lineWidth }),
      });
    }
    return animatedSvg({ title: document.title || "Scene", frames, width, height, palette, lineWidth, seconds, ground: o.ground, tolerance: o.tolerance });
  }

  exportAnimatedSvg() {
    this.chrome.toast("Drawing the loop…");
    // After the toast has painted: a long loop takes a moment.
    setTimeout(() => {
      const svg = this.animatedSvg();
      download(URL.createObjectURL(new Blob([svg], { type: "image/svg+xml" })), `${this.name()}-loop.svg`);
      this.chrome.toast("Saved the loop as an animated SVG");
    }, 60);
  }

  async exportWebm() {
    if (this.recording) return;
    const m = this.metrics();
    const scale = Math.min(devicePixelRatio || 1, 3);
    const recording = recordLoop(Math.round(m.width * scale), Math.round((m.height - this.chrome.height) * scale), paletteOf(look()).ground);
    if (!recording) {
      this.chrome.toast("This browser cannot record WebM");
      return;
    }
    // One loop from its start, in the video's own time.
    const was = { guide: this.clock.guide, playing: this.clock.playing, t: this.clock.t };
    this.clock.guide = null;
    this.clock.t = 0;
    this.clock.playing = true;
    this.recording = recording;
    this.chrome.toast("Recording one loop…");
    await new Promise((done) => setTimeout(done, this.clock.seconds * 1000));
    this.recording = null;
    const blob = await recording.stop();
    Object.assign(this.clock, was);
    this.dirty = true;
    download(URL.createObjectURL(blob), `${this.name()}.webm`);
    this.chrome.toast("Saved the loop as WebM");
  }
}
