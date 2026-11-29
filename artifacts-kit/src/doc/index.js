// SPDX-License-Identifier: AGPL-3.0-only
// `arakun.doc(markdown, options)`: a document page in the look. A readable
// column, an optional table of contents, and a print that comes out as a
// clean light document.

import { place, resolveMount } from "../chart/index.js";
import { addStyle, errorPanel, h } from "../dom.js";
import { MONO, SANS } from "../fonts.js";
import { preferLook } from "../looks.js";
import { prepare } from "../page.js";
import { render, sourceText } from "./render.js";

// What Markdown turns into, in em so a slide can set its own size.
export const PROSE = `
.ak-prose{font-family:${SANS};color:var(--ink);overflow-wrap:break-word}
.ak-prose>:first-child{margin-top:0}
.ak-prose>:last-child{margin-bottom:0}
.ak-prose h1,.ak-prose h2,.ak-prose h3,.ak-prose h4,.ak-prose h5,.ak-prose h6{font-weight:500;color:var(--ink);text-wrap:balance}
.ak-prose p,.ak-prose ul,.ak-prose ol,.ak-prose blockquote,.ak-prose pre,.ak-prose .ak-table{margin:0 0 1em}
.ak-prose a{color:inherit;text-decoration:underline;text-decoration-color:var(--accent);text-decoration-thickness:.09em;
  text-underline-offset:.2em;border-radius:2px}
.ak-prose a:hover{text-decoration-thickness:.14em}
.ak-prose a:focus-visible,.ak-prose pre:focus-visible,.ak-prose .ak-table:focus-visible{outline:2px solid var(--accent);outline-offset:2px}
.ak-prose strong{font-weight:500}
.ak-prose del{color:var(--mute)}
.ak-prose code{font-family:${MONO};font-size:.86em;padding:.12em .36em;border-radius:4px;background:var(--raised);border:1px solid var(--line)}
.ak-prose pre{padding:.9em 1.1em;border-radius:8px;background:var(--raised);border:1px solid var(--line);overflow-x:auto;line-height:1.55}
.ak-prose pre code{padding:0;border:0;background:none;font-size:.84em;white-space:pre}
.ak-prose blockquote{padding:0 0 0 1.1em;border-left:2px solid var(--faint);color:var(--mute)}
.ak-prose blockquote>:last-child{margin-bottom:0}
.ak-prose ul,.ak-prose ol{padding-left:1.4em}
.ak-prose li{margin:.3em 0}
.ak-prose li>ul,.ak-prose li>ol{margin:.3em 0 0}
.ak-prose li>p{margin:0 0 .5em}
.ak-prose li::marker{color:var(--mute)}
.ak-prose ul.ak-tasks{list-style:none;padding-left:0}
.ak-prose .ak-task{position:relative;padding-left:1.7em}
.ak-prose .ak-task>input{-webkit-appearance:none;appearance:none;position:absolute;left:0;top:.3em;width:1em;height:1em;margin:0;
  box-sizing:border-box;border:.09em solid var(--faint);border-radius:.2em;background:none}
.ak-prose .ak-task>input:checked{border-color:var(--accent);background:var(--accent)}
.ak-prose .ak-task>input:checked::after{content:"";position:absolute;inset:0;background:var(--on-accent);
  clip-path:polygon(18% 52%,30% 40%,43% 54%,71% 24%,83% 36%,43% 78%)}
.ak-prose .ak-table{overflow-x:auto}
.ak-prose table{border-collapse:collapse;min-width:100%;font-size:.92em;font-variant-numeric:tabular-nums}
.ak-prose th{font:400 .78em/1.4 ${MONO};letter-spacing:.06em;text-transform:uppercase;color:var(--mute);text-align:left;white-space:nowrap;
  padding:.7em 1.4em .7em 0;border-bottom:1px solid var(--faint)}
.ak-prose td{padding:.6em 1.4em .6em 0;border-bottom:1px solid var(--line);vertical-align:top}
.ak-prose th:last-child,.ak-prose td:last-child{padding-right:0}
.ak-prose img{max-width:100%;height:auto;border-radius:8px}
.ak-prose .ak-picture{text-align:center}
.ak-prose hr{height:0;border:0;border-top:1px solid var(--line);margin:2em 0}
.ak-prose .ak-figure>.ak-error{margin:0}
`;

const STYLE = `
.ak-doc-frame{font-size:16px}
.ak-doc{box-sizing:border-box;max-width:72ch;margin:0 auto;font-size:16px;line-height:1.65}
.ak-doc h1{font-size:2em;line-height:1.15;letter-spacing:-.022em;margin:0 0 .65em}
.ak-doc h2{font-size:1.4em;line-height:1.25;letter-spacing:-.012em;margin:2em 0 .6em}
.ak-doc h3{font-size:1.1em;line-height:1.35;margin:1.8em 0 .5em}
.ak-doc h4,.ak-doc h5,.ak-doc h6{font:400 .75em/1.4 ${MONO};letter-spacing:.06em;text-transform:uppercase;color:var(--mute);margin:2.2em 0 .7em}
.ak-doc :is(h1,h2,h3,h4,h5,h6){scroll-margin-top:24px}
.ak-doc .ak-figure{margin:1.9em 0}
.ak-doc h1+p{color:var(--mute);font-size:1.08em}
.ak-toc{box-sizing:border-box;max-width:72ch;margin:0 auto 36px;padding-bottom:20px;border-bottom:1px solid var(--line);font:400 13px/1.5 ${SANS}}
.ak-toc-title{margin:0 0 8px;font:400 11px/1.4 ${MONO};letter-spacing:.06em;text-transform:uppercase;color:var(--mute)}
.ak-toc ol{list-style:none;margin:0;padding:0}
.ak-toc a{display:block;padding:3px 0;color:var(--mute);text-decoration:none;border-radius:3px}
.ak-toc a:hover{color:var(--ink)}
.ak-toc a:focus-visible{outline:2px solid var(--accent);outline-offset:1px}
.ak-toc li[data-level="3"] a{padding-left:14px}
@container (min-width:1040px){
  .ak-doc-frame.ak-has-toc{display:grid;grid-template-columns:208px minmax(0,72ch);column-gap:56px;justify-content:center;align-items:start}
  .ak-doc-frame.ak-has-toc>.ak-toc{position:sticky;top:44px;margin:6px 0 0;padding:0;border:0;max-height:calc(100vh - 132px);overflow-y:auto}
  .ak-doc-frame.ak-has-toc>.ak-doc{margin:0}
}
@media print{
  @page{margin:18mm 16mm}
  .ak-doc{max-width:none;font-size:10.5pt}
  .ak-doc :is(h1,h2,h3,h4,h5,h6){break-after:avoid}
  .ak-doc :is(pre,blockquote,tr,img,.ak-figure){break-inside:avoid}
  .ak-doc pre{overflow:visible}
  .ak-doc pre code{white-space:pre-wrap}
  .ak-prose .ak-table{overflow:visible}
  .ak-toc{break-after:avoid}
}
`;

const OPTIONS = ["mount", "toc", "look"];

function buildToc(headings) {
  // The title is where the reader already is; the sections are the map.
  let list = headings.filter((x) => x.level === 2 || x.level === 3);
  if (list.length < 2) list = headings.filter((x) => x.level <= 3).slice(1);
  if (list.length < 2) return null;
  const top = Math.min(...list.map((x) => x.level));
  return h(
    "nav",
    { class: "ak-toc", "aria-label": "Contents" },
    h("p", { class: "ak-toc-title", text: "Contents" }),
    h("ol", null, list.map((x) => h("li", { "data-level": x.level === top ? 2 : 3 }, h("a", { href: `#${x.id}`, text: x.text })))),
  );
}

/**
 * A document from Markdown.
 * @param {string|Element} [markdown] the text, an element that holds it, or `"#id"` of a `<script type="text/markdown">`
 * @param {{ toc?: boolean, look?: "arakun"|"paper", mount?: Element|string|null }} options
 * @returns {HTMLElement}
 */
export function doc(markdown, options = {}) {
  options = options ?? {};
  prepare();
  addStyle("prose", PROSE);
  addStyle("doc", STYLE);
  let el;
  try {
    for (const key of Object.keys(options)) {
      if (!OPTIONS.includes(key)) throw new Error(`doc() has no "${key}": ${OPTIONS.join(", ")}`);
    }
    if (options.look) preferLook(options.look);
    const { nodes, headings } = render(sourceText(markdown));
    const toc = options.toc ? buildToc(headings) : null;
    el = h("div", { class: `ak-doc-frame${toc ? " ak-has-toc" : ""}` }, toc, h("article", { class: "ak-doc ak-prose" }, nodes));
  } catch (e) {
    el = errorPanel(e, "doc");
  }
  place(el, resolveMount(options.mount), options.mount !== undefined, "doc");
  return el;
}
