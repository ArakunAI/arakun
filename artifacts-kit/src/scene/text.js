// SPDX-License-Identifier: AGPL-3.0-only
// How scene text sets. It is Geist Mono, so every glyph advances the same
// and layout needs no font: `text_width` answers before the font has loaded,
// and a browser's own kerning or letter-spacing never changes where the
// letters land.

/** A glyph's advance and the capital height, as shares of the size. */
export const ADVANCE = 0.6;
export const CAP_HEIGHT = 0.71;

/** Capitals get air between them, running text none. */
export function tracking(text, size) {
  return /\p{Lowercase}/u.test(text) ? 0 : size * 0.12;
}

/** How wide `text` sets at `size`. */
export function textWidth(text, size) {
  const n = [...text].length;
  return n * ADVANCE * size + tracking(text, size) * Math.max(n - 1, 0);
}
