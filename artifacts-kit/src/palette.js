// SPDX-License-Identifier: AGPL-3.0-only
// The colors of the line style: every fill is the ink or the accent mixed
// into the ground by a fixed share, so a look is three colors and a flag.
// The shares are the ones the engine before the kit used; ported scenes keep their
// tones.

/** @typedef {[number, number, number]} Rgb sRGB, 0..1 per channel. */
/** @typedef {{ ink: Rgb, ground: Rgb, accent: Rgb, dark: boolean, soft?: boolean }} Palette */

// [share in a light look, share in a dark look]: light shades the walls,
// dark lifts the top.
const SHARE = {
  top: [0, 0.1],
  left: [0.04, 0.05],
  right: [0.09, 0.02],
  recess: [0.06, 0.04],
  accent_top: [0.1, 0.3],
  accent_left: [0.18, 0.22],
  accent_right: [0.26, 0.16],
  mid_top: [0.2, 0.32],
  mid_right: [0.3, 0.24],
  dark_top: [0.62, 0.2],
  dark_left: [0.72, 0.15],
  dark_right: [0.8, 0.11],
  ink: [1, 1],
  accent: [1, 1],
  mute: [0.45, 0.45],
  ground: [0, 0],
};

const ACCENTED = new Set(["accent_top", "accent_left", "accent_right", "accent"]);

/** The names `.fill(name)` takes, and the tone each one means. */
export const FILL_NAMES = {
  top: "top",
  left: "left",
  right: "right",
  recess: "recess",
  accent_top: "accent_top",
  accent_left: "accent_left",
  accent_right: "accent_right",
  ink: "ink",
  mute: "mute",
  accent: "accent",
  ground: "ground",
  dark: "dark_top",
  mid: "mid_top",
};

export const INK_NAMES = ["edge", "mute", "accent", "accent_mute", "none"];

/** `color-mix(in srgb, a p, b)`. */
export function mix(a, b, p) {
  return [0, 1, 2].map((i) => a[i] * p + b[i] * (1 - p));
}

/** `"#rrggbb"` to 0..1 channels. Throws on anything else. */
export function parseHex(hex) {
  const m = /^#?([0-9a-f]{6})$/i.exec(String(hex).trim());
  if (!m) throw new Error(`not a color: ${hex} (use "#rrggbb")`);
  const v = parseInt(m[1], 16);
  return [(v >> 16) & 255, (v >> 8) & 255, v & 255].map((c) => c / 255);
}

export function toHex(c) {
  const b = (v) =>
    Math.round(Math.min(Math.max(v, 0), 1) * 255)
      .toString(16)
      .padStart(2, "0");
  return `#${b(c[0])}${b(c[1])}${b(c[2])}`;
}

/** A color that carries a name, out of sight of anything that compares colors. */
function named(color, key, name) {
  return Object.defineProperty(color, key, { value: name });
}

/**
 * The color of a tone in a palette. It carries the tone's name as `tone`,
 * for an export that writes the tone instead of the color.
 * @param {Palette} palette
 * @param {string} tone a key of the share table
 * @returns {Rgb}
 */
export function fill(palette, tone) {
  const share = SHARE[tone];
  if (!share) throw new Error(`no tone "${tone}"`);
  const over = ACCENTED.has(tone) ? palette.accent : palette.ink;
  return named(mix(over, palette.ground, palette.dark ? share[1] : share[0]), "tone", tone);
}

/**
 * Every tone as CSS: `[name, "ink"|"accent", light share, dark share]`, the
 * share being how much of the ink or the accent is mixed into the ground.
 */
export const TONES = Object.entries(SHARE).map(([name, [light, dark]]) => [name, ACCENTED.has(name) ? "accent" : "ink", light, dark]);

/**
 * A scene's own color on a face: 0 the lit top, 1 the left wall, 2 the
 * shaded right wall. In a dark look the whole color sinks toward the night.
 * @param {Palette} palette
 * @param {Rgb} color
 * @param {0|1|2} face
 */
export function custom(palette, color, face) {
  const k = [1.08, 0.92, 0.76][Math.min(face, 2)] * (palette.dark ? 0.82 : 1);
  return color.map((v) => Math.min(v * k, 1));
}

/**
 * The color of an outline. In the soft style outlines settle back so the
 * shading carries the form.
 * @param {Palette} palette
 * @param {"edge"|"mute"|"accent"|"accent_mute"} ink
 */
export function stroke(palette, ink) {
  let c;
  switch (ink) {
    case "edge":
      c = palette.ink;
      break;
    case "mute":
      c = mix(palette.ink, palette.ground, 0.45);
      break;
    case "accent":
      c = palette.accent;
      break;
    case "accent_mute":
      c = mix(palette.accent, palette.ground, 0.45);
      break;
    default:
      throw new Error(`no ink "${ink}": edge, mute, accent, accent_mute, none`);
  }
  // A copy that carries the ink's name, as `fill` carries the tone's.
  return named(palette.soft ? mix(c, palette.ground, 0.55) : [...c], "ink", ink);
}

/**
 * The three tones of a solid: top, left wall, right wall.
 * @param {Palette} palette
 * @param {{ color?: Rgb|null, accent?: boolean, dark?: boolean, mid?: boolean }} look
 * @returns {[Rgb, Rgb, Rgb]}
 */
export function solidTones(palette, look) {
  if (look.color) return [0, 1, 2].map((f) => custom(palette, look.color, f));
  const names = look.accent
    ? ["accent_top", "accent_left", "accent_right"]
    : look.dark
      ? ["dark_top", "dark_left", "dark_right"]
      : look.mid
        ? ["mid_top", "mid_top", "mid_right"]
        : ["top", "left", "right"];
  return names.map((n) => fill(palette, n));
}

/**
 * The two tones of an organic body: where the light lands and the crescent
 * it misses.
 * @returns {[Rgb, Rgb]}
 */
export function bodyTones(palette, look) {
  if (look.color) return [custom(palette, look.color, 0), custom(palette, look.color, 2)];
  const names = look.accent
    ? ["accent_top", "accent_right"]
    : look.dark
      ? ["dark_top", "dark_right"]
      : look.mid
        ? ["mid_top", "mid_right"]
        : ["top", "right"];
  return names.map((n) => fill(palette, n));
}
