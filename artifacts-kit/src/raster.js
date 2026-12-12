// SPDX-License-Identifier: AGPL-3.0-only
// Pictures of what the page shows: an SVG drawn into a PNG, and a piece of
// the page (a slide, a dashboard) drawn through an SVG `foreignObject`.
// Both go through an image the browser loads from a `data:` URL, so nothing
// leaves the page and the canvas stays readable.

import { fontCss } from "./fonts.js";

const SVG_NS = "http://www.w3.org/2000/svg";

function loadImage(url) {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("the browser could not draw the picture"));
    img.src = url;
  });
}

/**
 * Draws an SVG document into a PNG `data:` URL of `width` × `height` pixels.
 * The SVG must carry everything it needs: an image loads nothing else.
 */
export async function svgToPng(svg, width, height) {
  const img = await loadImage(`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`);
  // The fonts inside the SVG are decoded with it; without this the first
  // draw can come out in a fallback font.
  await img.decode?.().catch(() => undefined);
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(Math.round(width), 1);
  canvas.height = Math.max(Math.round(height), 1);
  canvas.getContext("2d").drawImage(img, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL("image/png");
}

// What a mark's look is made of. Read from the live element, written on the
// copy, so the file needs no style sheet and no CSS variables.
const SHAPE_PROPS = ["fill", "stroke", "stroke-width", "stroke-dasharray", "stroke-linecap", "stroke-linejoin", "fill-opacity", "stroke-opacity"];
const TEXT_PROPS = ["fill", "font-family", "font-size", "font-weight", "letter-spacing", "text-anchor"];
const DEFAULTS = { "stroke-dasharray": "none", "stroke-linecap": "butt", "stroke-linejoin": "miter", "fill-opacity": "1", "stroke-opacity": "1", "letter-spacing": "normal", "text-anchor": "start" };

/**
 * A drawn `<svg>` as a document that stands alone: colors resolved, fonts
 * named with fallbacks, the page color behind it. Elements marked
 * `data-ak-live` (hit areas, focus rings) are left out.
 * @param {SVGSVGElement} live
 * @param {{ title?: string, fonts?: boolean, width?: number, pad?: number }} options `fonts` embeds Geist, for a PNG
 */
export function standaloneSvg(live, { title = "", fonts = false, width = null, pad = 24 } = {}) {
  const copy = live.cloneNode(true);
  const pairs = [];
  const walk = (a, b) => {
    pairs.push([a, b]);
    for (let i = 0; i < a.children.length; i++) walk(a.children[i], b.children[i]);
  };
  walk(live, copy);
  for (const [a, b] of pairs) {
    if (a === live) continue;
    const style = getComputedStyle(a);
    if (a.hasAttribute("data-ak-live") || style.display === "none" || style.visibility === "hidden") {
      b.remove();
      continue;
    }
    const tag = a.tagName.toLowerCase();
    const props = tag === "text" || tag === "tspan" ? TEXT_PROPS : tag === "g" || tag === "title" ? [] : SHAPE_PROPS;
    for (const p of props) {
      const v = style.getPropertyValue(p);
      if (v && v !== DEFAULTS[p]) b.setAttribute(p, v);
    }
    for (const name of [...b.getAttributeNames()]) {
      if (name === "class" || name === "style" || name === "tabindex" || name === "role" || name.startsWith("aria-") || name.startsWith("data-")) {
        b.removeAttribute(name);
      }
    }
  }
  // The drawing's own units: its width attribute may be a zoomed size.
  const [, , w, hgt] = live.getAttribute("viewBox").split(" ").map(Number);
  // A margin of the page color, so the file does not start at the first letter.
  const [fw, fh] = [w + 2 * pad, hgt + 2 * pad];
  const out = width ?? fw;
  for (const name of [...copy.getAttributeNames()]) copy.removeAttribute(name);
  copy.setAttribute("xmlns", SVG_NS);
  copy.setAttribute("viewBox", `${-pad} ${-pad} ${fw} ${fh}`);
  copy.setAttribute("width", String(out));
  copy.setAttribute("height", String(Math.round((out * fh) / fw)));
  const ground = getComputedStyle(document.documentElement).getPropertyValue("--ground").trim() || "#ffffff";
  const back = document.createElementNS(SVG_NS, "rect");
  back.setAttribute("x", String(-pad));
  back.setAttribute("y", String(-pad));
  back.setAttribute("width", String(fw));
  back.setAttribute("height", String(fh));
  back.setAttribute("fill", ground);
  copy.prepend(back);
  if (title) {
    const t = document.createElementNS(SVG_NS, "title");
    t.textContent = title;
    copy.prepend(t);
  }
  if (fonts) {
    const style = document.createElementNS(SVG_NS, "style");
    style.textContent = fontCss();
    copy.prepend(style);
  }
  return new XMLSerializer().serializeToString(copy);
}

/** Every rule of the page's style sheets, as text. */
function pageCss() {
  let css = "";
  for (const sheet of document.styleSheets) {
    try {
      for (const rule of sheet.cssRules) css += `${rule.cssText}\n`;
    } catch {
      // A sheet from another origin cannot be read; the page has none.
    }
  }
  return css;
}

function blobToDataUrl(blob) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

/**
 * Copies a piece of the page now, as it is laid out, and returns a function
 * that draws the copy into a PNG later. The copy is taken at once so the
 * caller can put a temporary layout back before the browser paints.
 * @param {Element} element
 * @param {{ width: number, height: number }} size the layout box of the copy, in CSS pixels
 * @returns {(out: { width: number, height: number }) => Promise<string>}
 */
export function snapshot(element, { width, height }) {
  const copy = element.cloneNode(true);
  // A picture inside an SVG image loads nothing: write the pictures in.
  const sources = [...element.querySelectorAll("img")].map((img) => img.currentSrc || img.src);
  const images = [...copy.querySelectorAll("img")];
  const root = document.documentElement;
  const wrap = document.createElement("div");
  wrap.setAttribute("xmlns", "http://www.w3.org/1999/xhtml");
  // The look's variables live on :root, which the copy does not have.
  wrap.style.cssText = root.style.cssText;
  wrap.style.width = `${width}px`;
  wrap.style.height = `${height}px`;
  wrap.style.overflow = "hidden";
  wrap.style.background = "var(--ground)";
  wrap.style.color = "var(--ink)";
  wrap.className = "ak-snapshot";
  const style = document.createElement("style");
  style.textContent = `${pageCss()}\n*,*::before,*::after{animation:none!important;transition:none!important}`;
  wrap.append(style, copy);

  return async (out) => {
    await Promise.all(
      images.map(async (img, i) => {
        img.removeAttribute("loading");
        img.removeAttribute("srcset");
        if (!sources[i] || sources[i].startsWith("data:")) return;
        try {
          img.setAttribute("src", await blobToDataUrl(await (await fetch(sources[i])).blob()));
        } catch {
          img.removeAttribute("src");
        }
      }),
    );
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("xmlns", SVG_NS);
    svg.setAttribute("width", String(out.width));
    svg.setAttribute("height", String(out.height));
    svg.setAttribute("viewBox", `0 0 ${width} ${Math.round((width * out.height) / out.width)}`);
    const foreign = document.createElementNS(SVG_NS, "foreignObject");
    foreign.setAttribute("width", String(width));
    foreign.setAttribute("height", String(height));
    foreign.append(wrap);
    svg.append(foreign);
    return svgToPng(new XMLSerializer().serializeToString(svg), out.width, out.height);
  };
}
