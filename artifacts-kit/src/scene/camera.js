// SPDX-License-Identifier: AGPL-3.0-only
// The camera of a scene: orthographic, resting at the classic isometric
// view, where a world point lands exactly where the engine before it drew it.
// Three things stack: the orbit (which way we look), the scene's own
// `camera(focus, zoom)` lens, and the viewer's zoom and pan.

import { C30 } from "./shapes.js";

/** The isometric view: 45° around, looking down the cube's diagonal. */
export const ISO = { az: Math.PI / 4, el: Math.atan(Math.SQRT1_2) };

/**
 * Screen units per world unit across the view. The old projection drew one
 * world unit of height as one screen unit, which stretches a true
 * orthographic view by √1.5.
 */
export const SU = Math.sqrt(1.5);

/** A world point on screen in the resting view (screen units, y down). */
export function projRest([x, y, z]) {
  return [(x - y) * C30, (x + y) * 0.5 - z];
}

const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

/**
 * The camera's axes in world coordinates: `right` and `up` on screen, and
 * `back`, from the scene toward the viewer.
 */
export function basis(az, el) {
  const [sa, ca, se, ce] = [Math.sin(az), Math.cos(az), Math.sin(el), Math.cos(el)];
  return {
    right: [sa, -ca, 0],
    up: [-se * ca, -se * sa, ce],
    back: [ce * ca, ce * sa, se],
  };
}

/**
 * A view turned about `pivot`. `su(p)` is where a world point lands in
 * screen units before the lens; at the isometric angles it is `projRest`.
 */
export function makeView(az, el, pivot) {
  const b = basis(az, el);
  const pc = projRest(pivot);
  return {
    ...b,
    az,
    el,
    pivot,
    su(p) {
      const d = [p[0] - pivot[0], p[1] - pivot[1], p[2] - pivot[2]];
      return [pc[0] + SU * dot(b.right, d), pc[1] - SU * dot(b.up, d)];
    },
  };
}

export const NO_LENS = { zoom: 1, off: [0, 0] };

/**
 * `camera(focus, zoom)` as `screen = off + zoom · world`, in screen units.
 * At zoom 1 the view is left as it rests; the closer the camera comes, the
 * more the focus moves to the middle (all the way by 1.4×).
 */
export function lens(focus, zoom, center) {
  const pull = Math.min(Math.max((zoom - 1) / 0.4, 0), 1);
  const lands = [
    focus[0] + (center[0] - focus[0]) * pull,
    focus[1] + (center[1] - focus[1]) * pull,
  ];
  return { zoom, off: [lands[0] - focus[0] * zoom, lands[1] - focus[1] * zoom] };
}

/**
 * How many pixels a screen unit is when `frame` (`[x0, y0, x1, y1]` in
 * screen units) sits in a `width` × `height` stage with `pad` around it.
 */
export function fit(frame, width, height, pad) {
  const [ew, eh] = [frame[2] - frame[0], frame[3] - frame[1]];
  const [bw, bh] = [width - 2 * pad, height - 2 * pad];
  if (ew <= 0 || eh <= 0 || bw <= 0 || bh <= 0) return 1;
  return Math.min(bw / ew, bh / eh);
}

/**
 * Screen units to pixels, `px = a · su + b`: the frame's middle goes to the
 * stage's center, then the lens, then the viewer's zoom and pan.
 * @param {{ center: number[], k: number, middle: number[], lens?: {zoom: number, off: number[]}, zoom?: number, pan?: number[] }} o
 */
export function mapping({ center, k, middle, lens: l = NO_LENS, zoom = 1, pan = [0, 0] }) {
  const s = k * zoom;
  return {
    a: s * l.zoom,
    b: [
      center[0] + pan[0] + s * (l.off[0] - middle[0]),
      center[1] + pan[1] + s * (l.off[1] - middle[1]),
    ],
  };
}

/** The pan that keeps the pixel `p` still when the zoom is multiplied by `f`. */
export function zoomAbout(pan, p, center, f) {
  return [0, 1].map((i) => (1 - f) * (p[i] - center[i]) + f * pan[i]);
}

const MIN_EL = 0.06;
const MAX_EL = Math.PI / 2 - 0.002;
const MIN_ZOOM = 0.2;
const MAX_ZOOM = 16;

/**
 * The viewer's hand on the camera: drag to orbit, shift-drag or the right
 * button to pan, wheel or pinch to zoom.
 */
export class Orbit {
  /**
   * @param {HTMLElement} element what the pointer drags on
   * @param {() => number[]} center the stage's center in pixels
   * @param {() => void} changed called when the view moved
   */
  constructor(element, center, changed) {
    this.az = ISO.az;
    this.el = ISO.el;
    this.zoom = 1;
    this.pan = [0, 0];
    this.center = center;
    this.changed = changed;
    this.anim = null;
    const pointers = new Map();
    let pinch = 0;

    const at = (e) => {
      const r = element.getBoundingClientRect();
      return [e.clientX - r.left, e.clientY - r.top];
    };
    element.addEventListener("pointerdown", (e) => {
      if (e.button > 2) return;
      element.setPointerCapture(e.pointerId);
      pointers.set(e.pointerId, { p: at(e), pan: e.button !== 0 || e.shiftKey || e.ctrlKey || e.metaKey });
      pinch = 0;
      this.anim = null;
    });
    element.addEventListener("pointermove", (e) => {
      const held = pointers.get(e.pointerId);
      if (!held) return;
      const p = at(e);
      const d = [p[0] - held.p[0], p[1] - held.p[1]];
      held.p = p;
      if (pointers.size === 1) {
        if (held.pan) {
          this.pan = [this.pan[0] + d[0], this.pan[1] + d[1]];
        } else {
          this.az += d[0] * 0.008;
          this.el = Math.min(Math.max(this.el + d[1] * 0.008, MIN_EL), MAX_EL);
        }
      } else if (pointers.size === 2) {
        // Two fingers: the spread zooms about their middle, the middle pans.
        const [a, b] = [...pointers.values()].map((h) => h.p);
        const spread = Math.hypot(a[0] - b[0], a[1] - b[1]);
        const mid = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
        if (pinch > 0 && spread > 0) this.zoomBy(spread / pinch, mid);
        this.pan = [this.pan[0] + d[0] / 2, this.pan[1] + d[1] / 2];
        pinch = spread;
      }
      changed();
    });
    const release = (e) => {
      pointers.delete(e.pointerId);
      pinch = 0;
    };
    element.addEventListener("pointerup", release);
    element.addEventListener("pointercancel", release);
    element.addEventListener("contextmenu", (e) => e.preventDefault());
    element.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        this.anim = null;
        // A line or a page of wheel is many pixels.
        const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 240 : 1;
        this.zoomBy(Math.exp(-e.deltaY * unit * (e.ctrlKey ? 0.01 : 0.0018)), at(e));
        changed();
      },
      { passive: false },
    );
  }

  zoomBy(f, p) {
    const to = Math.min(Math.max(this.zoom * f, MIN_ZOOM), MAX_ZOOM);
    const real = to / this.zoom;
    this.pan = zoomAbout(this.pan, p, this.center(), real);
    this.zoom = to;
  }

  get resting() {
    return (
      Math.abs(this.az - ISO.az) < 1e-6 &&
      Math.abs(this.el - ISO.el) < 1e-6 &&
      Math.abs(this.zoom - 1) < 1e-6 &&
      Math.abs(this.pan[0]) + Math.abs(this.pan[1]) < 1e-3
    );
  }

  /** Back to the isometric view, gliding unless motion is reduced. */
  reset(glide = true) {
    if (!glide) {
      Object.assign(this, { az: ISO.az, el: ISO.el, zoom: 1, pan: [0, 0], anim: null });
      this.changed();
      return;
    }
    // The short way around.
    const turns = Math.round((this.az - ISO.az) / (2 * Math.PI));
    this.az -= turns * 2 * Math.PI;
    this.anim = { from: { az: this.az, el: this.el, zoom: this.zoom, pan: [...this.pan] }, at: 0 };
    this.changed();
  }

  /** Advances a running reset by `dt` seconds. True while it runs. */
  tick(dt) {
    if (!this.anim) return false;
    const a = this.anim;
    a.at = Math.min(a.at + dt / 0.32, 1);
    const q = 1 - (1 - a.at) ** 3;
    const mix = (x, y) => x + (y - x) * q;
    this.az = mix(a.from.az, ISO.az);
    this.el = mix(a.from.el, ISO.el);
    this.zoom = Math.exp(mix(Math.log(a.from.zoom), 0));
    this.pan = [mix(a.from.pan[0], 0), mix(a.from.pan[1], 0)];
    if (a.at >= 1) this.anim = null;
    return true;
  }
}
