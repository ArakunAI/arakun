// SPDX-License-Identifier: AGPL-3.0-only
// Text, labels and cards. They face the viewer and keep their size when the
// camera zooms, so they are laid out in pixels and painted over the 3D
// picture on a 2D canvas: crisp at any zoom, and part of every capture.
// `layout` turns them into a few plain marks that the canvas painter and the
// SVG export both draw.

import { ease } from "../motion.js";
import { fill, stroke } from "../palette.js";
import { projRest } from "./camera.js";
import { ADVANCE, CAP_HEIGHT, textWidth, tracking } from "./text.js";

/** The color of text after its look: accent, muted ink or ink. */
function textTone(s) {
  return s._accent ? "accent" : s._ink === "mute" ? "mute" : "ink";
}

/**
 * How a label's leader fits the frame: it shortens to keep its words in
 * view, or turns to the other side when its own side has no room.
 * All in pixels. Returns the signed length.
 */
export function fitLabel(length, x, need, frame, k) {
  const margin = 6 * k;
  const right = frame[2] - margin - x - need;
  const left = x - frame[0] - margin - need;
  let [room, side] = length >= 0 ? [right, 1] : [left, -1];
  const other = side > 0 ? left : right;
  if (room < 12 * k && other > room) [room, side] = [other, -side];
  return Math.max(Math.min(Math.abs(length) * k, room), 12 * k) * side;
}

/**
 * @typedef {object} Env
 * @property {number} k pixels per screen unit: what sizes are multiplied by
 * @property {(p: number[]) => number[]} toPx a world point, through the camera
 * @property {(p: number[]) => number[]} toPxFixed a world point in the resting view, whatever the camera does
 * @property {number[]} frame the visible stage `[x0, y0, x1, y1]`
 * @property {import("../palette.js").Palette} palette
 * @property {number} lineWidth
 */

/**
 * The marks of a frame's text shapes, back to front, in pixels.
 * @param {import("./prepare.js").Item[]} texts
 * @param {Env} env
 */
export function layout(texts, env) {
  const { k, palette } = env;
  const marks = [];
  for (const { s, d } of texts) {
    const alpha = s._alpha;
    const at = (p) => (s._fixed ? env.toPxFixed(p) : env.toPx(p));
    const tone = fill(palette, textTone(s));
    if (d.kind === "text") {
      const [x, y] = at(d.at);
      marks.push(textMark(d.text, x, y, d.size * k, d.align, tone, alpha));
    } else if (d.kind === "card") {
      const [x, y] = at(d.at);
      const [w, h] = [d.size[0] * k, d.size[1] * k];
      marks.push({
        type: "panel",
        x,
        y,
        w,
        h,
        r: Math.max(Math.min(d.r * k, w / 2, h / 2), 0),
        fill: fill(palette, typeof s._fill === "string" ? s._fill : "ground"),
        stroke: s._ink ? stroke(palette, s._ink) : null,
        alpha,
      });
    } else if (d.kind === "label") {
      const p = at(d.from);
      const size = d.size * k;
      const w = textWidth(d.text, size);
      const length = s._fixed
        ? d.length * k
        : fitLabel(d.length, p[0], w + size * 0.8, env.frame, k);
      const end = [p[0] + length, p[1]];
      const reveal = Math.min(Math.max(d.reveal, 0), 1);
      if (reveal > 0 && s._ink) {
        marks.push({
          type: "line",
          x0: end[0],
          y0: end[1],
          x1: end[0] - length * reveal,
          y1: p[1],
          stroke: stroke(palette, s._ink),
          alpha,
        });
      }
      // The dot lands last, so the eye follows the line to the thing.
      const dot = 1.6 * k * ease("out", Math.min(Math.max((reveal - 0.85) / 0.15, 0), 1));
      if (dot > 0.05 * k) marks.push({ type: "dot", x: p[0], y: p[1], r: dot, fill: tone, alpha });
      const gap = size * 0.8 * Math.sign(length || 1);
      const x0 = length < 0 ? end[0] + gap - w : end[0] + gap;
      const [pad, h] = [size * 0.35, size * 1.1];
      // The page color behind the words, so a label over the drawing still reads.
      marks.push({
        type: "panel",
        x: x0 - pad,
        y: end[1] - h / 2,
        w: w + 2 * pad,
        h,
        r: 0,
        fill: fill(palette, "ground"),
        stroke: null,
        alpha,
      });
      marks.push(textMark(d.text, end[0] + gap, end[1], size, length < 0 ? 1 : 0, tone, alpha));
    }
  }
  return marks;
}

function textMark(text, x, y, size, align, color, alpha) {
  const gap = tracking(text, size);
  return {
    type: "text",
    text,
    x: x - textWidth(text, size) * align,
    // `y` is the middle of the capitals.
    baseline: y + (CAP_HEIGHT * size) / 2,
    size,
    step: ADVANCE * size + gap,
    fill: color,
    alpha,
  };
}

const css = (c, a = 1) =>
  `rgb(${Math.round(c[0] * 255)} ${Math.round(c[1] * 255)} ${Math.round(c[2] * 255)} / ${a})`;

/**
 * Paints marks. The context is in the marks' pixels.
 * @param {CanvasRenderingContext2D} ctx
 */
export function paint(ctx, marks, lineWidth, font) {
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.textBaseline = "alphabetic";
  ctx.textAlign = "left";
  for (const m of marks) {
    ctx.globalAlpha = m.alpha;
    if (m.type === "text") {
      ctx.font = `${m.size}px ${font}`;
      ctx.fillStyle = css(m.fill);
      // One glyph at a time at the monospace step: the same layout in every
      // browser, and what `text_width` promised.
      let x = m.x;
      for (const ch of m.text) {
        if (ch !== " ") ctx.fillText(ch, x, m.baseline);
        x += m.step;
      }
    } else if (m.type === "panel") {
      ctx.beginPath();
      if (m.r > 0) ctx.roundRect(m.x, m.y, m.w, m.h, m.r);
      else ctx.rect(m.x, m.y, m.w, m.h);
      ctx.fillStyle = css(m.fill);
      ctx.fill();
      if (m.stroke) {
        ctx.lineWidth = lineWidth;
        ctx.strokeStyle = css(m.stroke);
        ctx.stroke();
      }
    } else if (m.type === "line") {
      ctx.beginPath();
      ctx.moveTo(m.x0, m.y0);
      ctx.lineTo(m.x1, m.y1);
      ctx.lineWidth = lineWidth;
      ctx.strokeStyle = css(m.stroke);
      ctx.stroke();
    } else if (m.type === "dot") {
      ctx.beginPath();
      ctx.arc(m.x, m.y, m.r, 0, Math.PI * 2);
      ctx.fillStyle = css(m.fill);
      ctx.fill();
    }
  }
  ctx.globalAlpha = 1;
}

/**
 * Where a frame's text lands in the resting view, in screen units: what
 * the view must make room for. Labels count at their shortest, so the view
 * leaves each room to show its words on its own side.
 * @param {import("./prepare.js").Item[]} texts
 * @returns {number[]|null} `[x0, y0, x1, y1]`
 */
export function textExtent(texts) {
  let b = null;
  const add = (x0, y0, x1, y1) => {
    b = b
      ? [Math.min(b[0], x0), Math.min(b[1], y0), Math.max(b[2], x1), Math.max(b[3], y1)]
      : [x0, y0, x1, y1];
  };
  for (const { d } of texts) {
    if (d.kind === "text") {
      const [x, y] = projRest(d.at);
      const w = textWidth(d.text, d.size);
      const h = CAP_HEIGHT * d.size;
      add(x - w * d.align, y - h / 2, x - w * d.align + w, y + h / 2);
    } else if (d.kind === "card") {
      const [x, y] = projRest(d.at);
      add(x, y, x + d.size[0], y + d.size[1]);
    } else if (d.kind === "label") {
      const [x, y] = projRest(d.from);
      const side = d.length < 0 ? -1 : 1;
      const w = textWidth(d.text, d.size) + d.size * (0.8 + 0.35);
      const h = d.size * 1.1;
      add(Math.min(x, x + side * (18 + w)) - 1.6, y - h / 2, Math.max(x, x + side * (18 + w)) + 1.6, y + h / 2);
    }
  }
  return b;
}
