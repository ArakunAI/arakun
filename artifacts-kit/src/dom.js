// SPDX-License-Identifier: AGPL-3.0-only
// Small DOM helpers for the kinds that are ordinary pages (charts, documents,
// slides). Text always goes in as text, never as markup.

import { MONO, SANS } from "./fonts.js";
import * as host from "./host.js";

const SVG_NS = "http://www.w3.org/2000/svg";

function fill(node, attrs, children) {
  for (const [k, v] of Object.entries(attrs ?? {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k === "class") node.setAttribute("class", v);
    else if (k === "text") node.textContent = v;
    else if (k === "style" && typeof v === "object") {
      for (const [p, value] of Object.entries(v)) if (value !== null && value !== undefined) node.style.setProperty(p, value);
    } else if (k.startsWith("on") && typeof v === "function") node.addEventListener(k.slice(2), v);
    else node.setAttribute(k, v === true ? "" : String(v));
  }
  for (const c of children.flat(Infinity)) {
    if (c === null || c === undefined || c === false) continue;
    node.append(c);
  }
  return node;
}

/** An HTML element. `text` sets its text; `style` may be an object; `onclick` and such listen. */
export const h = (tag, attrs, ...children) => fill(document.createElement(tag), attrs, children);
/** An SVG element, the same way. */
export const s = (tag, attrs, ...children) => fill(document.createElementNS(SVG_NS, tag), attrs, children);

const added = new Set();

/** Adds a style sheet to the page once per `id`. */
export function addStyle(id, css) {
  if (added.has(id)) return;
  added.add(id);
  const style = document.createElement("style");
  style.dataset.arakun = id;
  style.textContent = css;
  document.head.append(style);
}

let context = null;

/** The width of `text` in a CSS `font`, in pixels. */
export function textWidth(text, font) {
  context ??= document.createElement("canvas").getContext("2d");
  context.font = font;
  return context.measureText(text).width;
}

/**
 * Records a failure and returns a panel that says it, to stand where the
 * broken part would have been. The rest of the page goes on. The panel
 * looks like the one `host.reportError` puts over a scene.
 */
export function errorPanel(error, where = "") {
  const text = (where ? `${where}: ` : "") + (error instanceof Error ? error.message : String(error));
  if (host.errors[host.errors.length - 1] !== text) host.errors.push(text);
  const title = h("div", { text: "This part has an error" });
  title.style.cssText = `font:500 12px/1.5 ${SANS};color:#f85149;margin-bottom:4px`;
  const panel = h("div", { role: "alert", class: "ak-error" }, title, h("div", { text }));
  panel.style.cssText =
    "box-sizing:border-box;max-width:560px;padding:12px 14px;border-radius:8px;border:1px solid #f85149;" +
    `background:var(--ground,#10121c);color:var(--ink,#e6e8ef);font:12px/1.5 ${MONO};white-space:pre-wrap;` +
    "overflow-wrap:anywhere;text-align:left";
  return panel;
}

/** A file name from the page's title. */
export function fileName(fallback) {
  return (document.title || fallback).toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || fallback;
}

/** Hands a `data:` or `blob:` URL to the browser as a download. */
export function download(url, name) {
  const a = h("a", { href: url, download: name, style: { display: "none" } });
  document.body.append(a);
  a.click();
  a.remove();
  if (url.startsWith("blob:")) setTimeout(() => URL.revokeObjectURL(url), 10_000);
}
