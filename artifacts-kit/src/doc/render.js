// SPDX-License-Identifier: AGPL-3.0-only
// The Markdown tree as DOM. Everything is made with createElement and set
// as text: no string from the document is ever parsed as HTML. Addresses
// were checked by the parser; this file only places them.

import { chart } from "../chart/index.js";
import { errorPanel, h } from "../dom.js";
import { parseChartBlock } from "./blocks.js";
import { dedent, parse, plainText } from "./markdown.js";

function inline(nodes) {
  return nodes.map((n) => {
    switch (n.type) {
      case "text":
        return document.createTextNode(n.value);
      case "code":
        return h("code", { text: n.value });
      case "em":
      case "strong":
      case "del":
        return h(n.type, null, inline(n.children));
      case "br":
        return h("br");
      case "link": {
        // A link inside the page stays in it; any other opens beside it and
        // gets no handle on this page.
        const local = n.href.startsWith("#");
        return h("a", { href: n.href, title: n.title || null, target: local ? null : "_blank", rel: local ? null : "noopener noreferrer" }, inline(n.children));
      }
      case "image":
        return h("img", { src: n.src, alt: n.alt, title: n.title || null, loading: "lazy" });
      default:
        return document.createTextNode("");
    }
  });
}

function codeBlock(node) {
  return h("pre", { tabindex: "0", "data-lang": node.lang || null }, h("code", { text: node.text }));
}

/** A fenced `chart` block as a chart, or as a panel that says what is wrong with it. */
function chartBlock(node, options) {
  const holder = h("div", { class: "ak-figure" });
  try {
    const spec = parseChartBlock(node.text);
    // The block decides what is drawn, never where: `mount` is ours.
    holder.append(chart({ ...spec, mount: null, fill: options.fill || Boolean(spec.fill), zoom: options.zoom ?? spec.zoom }));
  } catch (e) {
    holder.append(errorPanel(e, "chart block"));
  }
  return holder;
}

/** A fenced `mermaid` block as a diagram when the kit has diagrams, else as its source. */
function diagramBlock(node) {
  const diagram = globalThis.arakun?.diagram;
  if (typeof diagram !== "function") return codeBlock(node);
  const holder = h("div", { class: "ak-figure ak-diagram" });
  try {
    diagram(node.text, { mount: holder });
  } catch (e) {
    holder.replaceChildren(errorPanel(e, "diagram block"));
  }
  return holder;
}

function block(node, options) {
  switch (node.type) {
    case "heading":
      return h(`h${node.level}`, { id: options.ids ? node.id : null }, inline(node.children));
    case "paragraph": {
      // A picture alone in its paragraph is a figure, not a word in a line.
      const alone = node.children.length === 1 && node.children[0].type === "image";
      return h("p", { class: alone ? "ak-picture" : null }, inline(node.children));
    }
    case "rule":
      return h("hr");
    case "quote":
      return h("blockquote", null, blocks(node.children, options));
    case "code":
      if (node.lang === "chart") return chartBlock(node, options);
      if (node.lang === "mermaid") return diagramBlock(node);
      return codeBlock(node);
    case "list": {
      const tasks = node.items.some((item) => item.task !== null);
      const list = h(node.ordered ? "ol" : "ul", { class: tasks ? "ak-tasks" : null, start: node.ordered && node.start !== 1 ? node.start : null });
      for (const item of node.items) {
        // A tight list has no paragraphs: its items are lines.
        const body = item.children.flatMap((child) => (node.tight && child.type === "paragraph" ? inline(child.children) : [block(child, options)]));
        const li = h("li", { class: item.task !== null ? "ak-task" : null });
        if (item.task !== null) li.append(h("input", { type: "checkbox", disabled: true, checked: item.task, "aria-label": item.task ? "Done" : "Not done" }));
        li.append(...body);
        list.append(li);
      }
      return list;
    }
    case "table": {
      const cell = (tag, nodes, c, scope) => h(tag, { scope, style: node.align[c] ? { "text-align": node.align[c] } : null }, inline(nodes));
      const table = h(
        "table",
        null,
        h("thead", null, h("tr", null, node.head.map((nodes, c) => cell("th", nodes, c, "col")))),
        h("tbody", null, node.rows.map((row) => h("tr", null, row.map((nodes, c) => cell("td", nodes, c, null))))),
      );
      // A wide table scrolls in its own box; the keyboard can reach the box.
      return h("div", { class: "ak-table", tabindex: "0", role: "region", "aria-label": "Table" }, table);
    }
    default:
      return document.createTextNode("");
  }
}

const blocks = (nodes, options) => nodes.map((n) => block(n, options));

/**
 * Markdown as DOM nodes.
 * @param {string} markdown
 * @param {{ ids?: boolean, fill?: boolean, zoom?: number }} options `ids` gives headings anchors; `fill` makes charts fill their box and `zoom` draws them larger (a slide)
 * @returns {{ nodes: Node[], headings: { level: number, id: string, text: string }[], tree: object }}
 */
export function render(markdown, options = {}) {
  const tree = parse(markdown);
  const headings = tree.children.filter((n) => n.type === "heading").map((n) => ({ level: n.level, id: n.id, text: plainText(n.children) }));
  return { nodes: blocks(tree.children, { ids: options.ids !== false, fill: Boolean(options.fill), zoom: options.zoom }), headings, tree };
}

/**
 * The Markdown a call was given: the text itself, an element that holds it,
 * or `"#id"` of one (a `<script type="text/markdown">`). With nothing, the
 * page's first such script.
 * @param {string|Element|null|undefined} source
 * @returns {string}
 */
export function sourceText(source) {
  let el = null;
  if (source instanceof Element) el = source;
  else if (source === undefined || source === null) el = document.querySelector('script[type="text/markdown"]');
  // "#notes" names an element; "# Notes" is a heading.
  else if (typeof source === "string" && /^#[\w-]+$/.test(source.trim())) {
    el = document.getElementById(source.trim().slice(1));
    if (!el) throw new Error(`no element with id "${source.trim().slice(1)}" holds the Markdown`);
  }
  if (el) return dedent(el.textContent ?? "");
  if (typeof source !== "string") throw new Error('the Markdown is a string, an element, or "#id" of a <script type="text/markdown">');
  return source;
}
