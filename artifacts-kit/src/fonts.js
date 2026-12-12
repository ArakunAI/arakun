// SPDX-License-Identifier: AGPL-3.0-only
// Geist and Geist Mono (OFL, assets/fonts/Geist-OFL.txt), embedded so a page
// reads the same from any host and when the kit is inlined. The build turns
// each import into a base64 string.

import geistRegular from "../../assets/fonts/Geist-Regular.ttf";
import geistMedium from "../../assets/fonts/Geist-Medium.ttf";
import geistMonoRegular from "../../assets/fonts/GeistMono-Regular.ttf";

export const SANS = '"Geist", system-ui, sans-serif';
export const MONO = '"Geist Mono", ui-monospace, monospace';

const FACES = [
  ["Geist", 400, geistRegular],
  ["Geist", 500, geistMedium],
  ["Geist Mono", 400, geistMonoRegular],
];

let loading = null;

/** The `@font-face` rules, for the page and for an SVG that must carry its own fonts. */
export function fontCss() {
  return FACES.map(
    ([family, weight, data]) =>
      `@font-face{font-family:"${family}";font-weight:${weight};font-style:normal;font-display:block;` +
      `src:url(data:font/ttf;base64,${data}) format("truetype")}`,
  ).join("\n");
}

/**
 * Adds the faces to the page once and resolves when they can be drawn with.
 * A canvas falls back to another font without telling, so drawing waits.
 */
export function loadFonts() {
  if (loading) return loading;
  const css = fontCss();
  const style = document.createElement("style");
  style.dataset.arakun = "fonts";
  style.textContent = css;
  document.head.append(style);
  loading = Promise.all(
    FACES.map(([family, weight]) => document.fonts.load(`${weight} 16px "${family}"`)),
  ).then(
    () => undefined,
    // A page still works in a fallback font.
    () => undefined,
  );
  return loading;
}
