// SPDX-License-Identifier: AGPL-3.0-only
// A small Markdown parser: the CommonMark subset a report or a deck needs,
// with GitHub's tables, task lists and strikethrough. Pure: text in, a tree
// of plain objects out.
//
// The text may come from anywhere, so the tree has no way to carry markup:
// there is no raw HTML node, every piece of text is a string that the
// renderer sets as text, and a link or image keeps its address only when
// `safeUrl` lets it through. Not here: reference links, setext headings
// (a line of `---` is always a rule, which is also what splits slides) and
// HTML blocks, which come out as the text they are.

/** @typedef {{ type: string, [key: string]: unknown }} Node */

const ENTITIES = {
  amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " ", copy: "©", reg: "®", trade: "™",
  mdash: "—", ndash: "–", hellip: "…", lsquo: "‘", rsquo: "’", ldquo: "“", rdquo: "”", laquo: "«", raquo: "»",
  larr: "←", rarr: "→", uarr: "↑", darr: "↓", harr: "↔", times: "×", divide: "÷", middot: "·", bull: "•",
  deg: "°", plusmn: "±", micro: "µ", euro: "€", pound: "£", yen: "¥", cent: "¢", sect: "§", para: "¶",
  le: "≤", ge: "≥", ne: "≠", asymp: "≈", infin: "∞", check: "✓", cross: "✗",
  // The ones that can spell a scheme: decoded here, so `safeUrl` sees what a browser would.
  colon: ":", Tab: "\t", NewLine: "\n", sol: "/", bsol: "\\", lpar: "(", rpar: ")",
};
const ENTITY = /^&(?:#(\d{1,7})|#[xX]([0-9a-fA-F]{1,6})|([a-zA-Z][a-zA-Z0-9]{1,31}));/;

function entityAt(text) {
  const m = ENTITY.exec(text);
  if (!m) return null;
  if (m[3]) return Object.hasOwn(ENTITIES, m[3]) ? { length: m[0].length, value: ENTITIES[m[3]] } : null;
  const code = m[1] ? Number(m[1]) : parseInt(m[2], 16);
  const ok = code > 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff);
  return { length: m[0].length, value: ok ? String.fromCodePoint(code) : "�" };
}

const PUNCT = /[!-/:-@[-`{-~]/;
// Unicode punctuation and symbols count for emphasis, as CommonMark says.
const PUNCT_WIDE = /[\p{P}\p{S}]/u;

/** Backslash escapes and entities, resolved: for addresses and titles. */
function unescape(text) {
  let out = "";
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "\\" && i + 1 < text.length && PUNCT.test(text[i + 1])) out += text[++i];
    else if (text[i] === "&") {
      const e = entityAt(text.slice(i));
      if (e) {
        out += e.value;
        i += e.length - 1;
      } else out += "&";
    } else out += text[i];
  }
  return out;
}

/**
 * An address a link or an image may carry, or `null`. Allowed: `http:`,
 * `https:`, `mailto:` and addresses without a scheme (relative ones); for an
 * image also `data:image/…`. Browsers skip tabs, newlines and leading
 * control characters when they read a scheme, so they are removed first.
 * @param {string} url
 * @param {{ image?: boolean }} options
 * @returns {string|null}
 */
export function safeUrl(url, { image = false } = {}) {
  if (typeof url !== "string") return null;
  const clean = url.replace(/[\u0000-\u001f\u007f]/g, "").trim();
  if (!clean) return null;
  const scheme = /^([a-zA-Z][a-zA-Z0-9+.-]*):/.exec(clean);
  if (!scheme) {
    // No scheme: relative. A browser reads a backslash as a slash, so one at
    // the front could name another host; no honest address starts that way.
    return /^\/?\\/.test(clean) ? null : clean;
  }
  const name = scheme[1].toLowerCase();
  if (name === "http" || name === "https") return clean;
  if (name === "mailto" && !image) return clean;
  if (name === "data" && image && /^data:image\/(?:png|jpeg|jpg|gif|webp|avif|svg\+xml)[;,]/i.test(clean)) return clean;
  return null;
}

// ---- inline ------------------------------------------------------------------------------

const isSpace = (c) => c === undefined || /\s/.test(c);
const isPunct = (c) => c !== undefined && PUNCT_WIDE.test(c);

/** The plain text of inline nodes: for a heading's anchor and an image's alt. */
export function plainText(nodes) {
  return nodes
    .map((n) => (n.type === "text" || n.type === "code" ? n.value : n.type === "image" ? n.alt : n.type === "br" ? " " : plainText(n.children ?? [])))
    .join("");
}

/**
 * The address and title after a `]`: `(dest "title")`.
 * @returns {{ dest: string, title: string, end: number }|null} `end` is the index after `)`
 */
function linkTail(src, at) {
  if (src[at] !== "(") return null;
  let i = at + 1;
  const skip = () => {
    while (i < src.length && /\s/.test(src[i])) i++;
  };
  skip();
  let dest = "";
  if (src[i] === "<") {
    const close = src.indexOf(">", i + 1);
    if (close < 0 || src.slice(i + 1, close).includes("\n")) return null;
    dest = src.slice(i + 1, close);
    i = close + 1;
  } else {
    let depth = 0;
    const start = i;
    for (; i < src.length; i++) {
      const c = src[i];
      if (c === "\\" && i + 1 < src.length) i++;
      else if (c === "(") depth++;
      else if (c === ")") {
        if (depth === 0) break;
        depth--;
      } else if (/\s/.test(c)) break;
    }
    dest = src.slice(start, i);
  }
  skip();
  let title = "";
  const quote = src[i];
  if (quote === '"' || quote === "'" || quote === "(") {
    const closer = quote === "(" ? ")" : quote;
    let j = i + 1;
    for (; j < src.length && src[j] !== closer; j++) if (src[j] === "\\") j++;
    if (j >= src.length) return null;
    title = src.slice(i + 1, j);
    i = j + 1;
    skip();
  }
  if (src[i] !== ")") return null;
  return { dest: unescape(dest), title: unescape(title), end: i + 1 };
}

/** Turns what is left of delimiter and bracket marks into the text they were. */
function settle(nodes) {
  const out = [];
  for (const n of nodes) {
    const node = n.type === "delim" ? { type: "text", value: n.ch.repeat(n.n) } : n.type === "bracket" ? { type: "text", value: n.image ? "![" : "[" } : n;
    const last = out[out.length - 1];
    if (node.type === "text" && last?.type === "text") last.value += node.value;
    else if (node.type !== "text" || node.value) out.push(node);
  }
  return out;
}

/** Pairs delimiter runs into emphasis, strong and strikethrough, in place. */
function emphasize(nodes) {
  for (let ci = 0; ci < nodes.length; ci++) {
    const closer = nodes[ci];
    if (closer.type !== "delim" || !closer.close) continue;
    let oi = ci - 1;
    for (; oi >= 0; oi--) {
      const o = nodes[oi];
      if (o.type !== "delim" || o.ch !== closer.ch || !o.open) continue;
      // CommonMark's rule of three: `*a**b*` does not close on the inner pair.
      if ((o.close || closer.open) && (o.n + closer.n) % 3 === 0 && !(o.n % 3 === 0 && closer.n % 3 === 0)) continue;
      if (closer.ch === "~" && (o.n < 2 || closer.n < 2)) continue;
      break;
    }
    if (oi < 0) continue;
    const opener = nodes[oi];
    const use = closer.ch === "~" ? 2 : opener.n >= 2 && closer.n >= 2 ? 2 : 1;
    const inner = settle(nodes.splice(oi + 1, ci - oi - 1));
    const type = closer.ch === "~" ? "del" : use === 2 ? "strong" : "em";
    nodes.splice(oi + 1, 0, { type, children: inner });
    opener.n -= use;
    closer.n -= use;
    // After the splice: opener at oi, the new node at oi + 1, the closer at oi + 2.
    let at = oi + 2;
    if (opener.n === 0) {
      nodes.splice(oi, 1);
      at -= 1;
    }
    if (closer.n === 0) {
      nodes.splice(at, 1);
      ci = at - 1;
    } else {
      // What is left of the closer may close an earlier opener too.
      ci = at - 1;
    }
  }
  return settle(nodes);
}

/**
 * Inline Markdown to nodes: `text`, `code`, `em`, `strong`, `del`, `link`,
 * `image`, `br`.
 * @param {string} src
 * @returns {Node[]}
 */
export function parseInline(src) {
  const nodes = [];
  let buf = "";
  const flush = () => {
    if (buf) nodes.push({ type: "text", value: buf });
    buf = "";
  };
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (c === "\\") {
      if (src[i + 1] === "\n") {
        flush();
        nodes.push({ type: "br" });
        i += 2;
        while (src[i] === " ") i++;
      } else if (i + 1 < src.length && PUNCT.test(src[i + 1])) {
        buf += src[i + 1];
        i += 2;
      } else {
        buf += c;
        i++;
      }
    } else if (c === "`") {
      let n = 1;
      while (src[i + n] === "`") n++;
      // The closing run is exactly as long as the opening one.
      let close = -1;
      for (let j = i + n; j < src.length; j++) {
        if (src[j] !== "`") continue;
        let run = 1;
        while (src[j + run] === "`") run++;
        if (run === n) {
          close = j;
          break;
        }
        j += run - 1;
      }
      if (close < 0) {
        buf += src.slice(i, i + n);
        i += n;
      } else {
        let value = src.slice(i + n, close).replace(/\n/g, " ");
        if (value.length > 1 && value.startsWith(" ") && value.endsWith(" ") && value.trim()) value = value.slice(1, -1);
        flush();
        nodes.push({ type: "code", value });
        i = close + n;
      }
    } else if (c === "&") {
      const e = entityAt(src.slice(i, i + 40));
      buf += e ? e.value : "&";
      i += e ? e.length : 1;
    } else if (c === "<") {
      // An autolink. Any other `<` is a letter like the rest: no HTML passes.
      const m = /^<([a-zA-Z][a-zA-Z0-9+.-]{1,31}:[^\s<>]*|[^\s<>@]+@[^\s<>@]+\.[^\s<>@]+)>/.exec(src.slice(i));
      const href = m && safeUrl(m[1].includes(":") ? m[1] : `mailto:${m[1]}`);
      if (href) {
        flush();
        nodes.push({ type: "link", href, title: "", children: [{ type: "text", value: m[1] }] });
        i += m[0].length;
      } else {
        buf += c;
        i++;
      }
    } else if (c === "[" || (c === "!" && src[i + 1] === "[")) {
      flush();
      nodes.push({ type: "bracket", image: c === "!", active: true });
      i += c === "!" ? 2 : 1;
    } else if (c === "]") {
      flush();
      let bi = nodes.length - 1;
      while (bi >= 0 && nodes[bi].type !== "bracket") bi--;
      const open = nodes[bi];
      const tail = open?.active ? linkTail(src, i + 1) : null;
      if (!open) {
        buf += c;
        i++;
      } else if (!tail) {
        // Not a link after all: the bracket was text.
        nodes.splice(bi, 1, { type: "text", value: open.image ? "![" : "[" });
        buf += c;
        i++;
      } else {
        const children = emphasize(nodes.splice(bi + 1));
        nodes.pop();
        if (open.image) {
          const url = safeUrl(tail.dest, { image: true });
          const alt = plainText(children);
          // An address that may not load leaves the words it stood for.
          nodes.push(url ? { type: "image", src: url, alt, title: tail.title } : { type: "text", value: alt });
        } else {
          const href = safeUrl(tail.dest);
          if (href) {
            nodes.push({ type: "link", href, title: tail.title, children });
            // A link holds no link: brackets opened before it can no longer close.
            for (const n of nodes) if (n.type === "bracket" && !n.image) n.active = false;
          } else nodes.push(...children);
        }
        i = tail.end;
      }
    } else if (c === "*" || c === "_" || c === "~") {
      let n = 1;
      while (src[i + n] === c) n++;
      const before = buf ? buf[buf.length - 1] : i > 0 ? src[i - 1] : undefined;
      const after = src[i + n];
      const left = !isSpace(after) && (!isPunct(after) || isSpace(before) || isPunct(before));
      const right = !isSpace(before) && (!isPunct(before) || isSpace(after) || isPunct(after));
      // An underscore inside a word is a letter: snake_case stays whole.
      const open = c === "_" ? left && (!right || isPunct(before)) : left;
      const close = c === "_" ? right && (!left || isPunct(after)) : right;
      flush();
      nodes.push({ type: "delim", ch: c, n, open, close });
      i += n;
    } else if (c === "\n") {
      const hard = / {2,}$/.test(buf);
      buf = buf.replace(/ +$/, "");
      if (hard) {
        flush();
        nodes.push({ type: "br" });
      } else buf += "\n";
      i++;
      while (src[i] === " ") i++;
    } else {
      buf += c;
      i++;
    }
  }
  flush();
  return emphasize(nodes);
}

// ---- blocks ------------------------------------------------------------------------------

const FENCE = /^( {0,3})(`{3,}|~{3,})\s*([^`]*)$/;
const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}>/;
const ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])( +|$)(.*)$/;
const TABLE_RULE = /^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/;
const blank = (line) => line.trim() === "";

/** The cells of a table row; `\|` is a bar inside a cell. */
export function cells(line) {
  let row = line.trim();
  if (row.startsWith("|")) row = row.slice(1);
  if (row.endsWith("|") && !row.endsWith("\\|")) row = row.slice(0, -1);
  const out = [];
  let cell = "";
  for (let i = 0; i < row.length; i++) {
    if (row[i] === "\\" && row[i + 1] === "|") {
      cell += "|";
      i++;
    } else if (row[i] === "|") {
      out.push(cell.trim());
      cell = "";
    } else cell += row[i];
  }
  out.push(cell.trim());
  return out;
}

/** Whether a line starts something that ends the paragraph before it. */
function interrupts(line) {
  if (HEADING.test(line) || FENCE.test(line) || RULE.test(line) || QUOTE.test(line)) return true;
  const item = ITEM.exec(line);
  // Only a list that starts at 1 and says something: "2020. A year" stays prose.
  return Boolean(item && item[4] && (/^[-*+]$/.test(item[2]) || /^1[.)]$/.test(item[2])));
}

/**
 * @param {string[]} lines
 * @returns {Node[]}
 */
function parseBlocks(lines) {
  const out = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (blank(line)) {
      i++;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      const [, indent, marks, info] = fence;
      const closer = new RegExp(`^ {0,3}${marks[0]}{${marks.length},}[ \\t]*$`);
      const body = [];
      i++;
      while (i < lines.length && !closer.test(lines[i])) {
        // The fence's own indent comes off its lines.
        body.push(lines[i].replace(new RegExp(`^ {0,${indent.length}}`), ""));
        i++;
      }
      i++;
      out.push({ type: "code", lang: unescape(info.trim().split(/\s+/)[0] ?? ""), text: body.join("\n") });
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      out.push({ type: "heading", level: heading[1].length, children: parseInline((heading[2] ?? "").trim()) });
      i++;
      continue;
    }
    if (RULE.test(line)) {
      out.push({ type: "rule" });
      i++;
      continue;
    }
    if (QUOTE.test(line)) {
      const body = [];
      while (i < lines.length && !blank(lines[i])) {
        if (QUOTE.test(lines[i])) body.push(lines[i].replace(/^ {0,3}> ?/, ""));
        // A paragraph inside the quote may go on without its `>`.
        else if (body.length && !blank(body[body.length - 1]) && !interrupts(lines[i])) body.push(lines[i]);
        else break;
        i++;
      }
      out.push({ type: "quote", children: parseBlocks(body) });
      continue;
    }
    const item = ITEM.exec(line);
    if (item) {
      const [list, next] = parseList(lines, i);
      out.push(list);
      i = next;
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && TABLE_RULE.test(lines[i + 1]) && lines[i + 1].includes("-")) {
      const head = cells(line);
      const rule = cells(lines[i + 1]);
      if (head.length === rule.length) {
        const align = rule.map((r) => (r.startsWith(":") && r.endsWith(":") ? "center" : r.endsWith(":") ? "right" : r.startsWith(":") ? "left" : null));
        const rows = [];
        i += 2;
        while (i < lines.length && !blank(lines[i]) && !interrupts(lines[i])) {
          const row = cells(lines[i]);
          // Every row as wide as the head: extra cells go, missing ones are empty.
          rows.push(head.map((_, c) => parseInline(row[c] ?? "")));
          i++;
        }
        out.push({ type: "table", align, head: head.map((c) => parseInline(c)), rows });
        continue;
      }
    }
    if (/^ {4,}\S/.test(line)) {
      const body = [];
      while (i < lines.length && (/^ {4}/.test(lines[i]) || blank(lines[i]))) {
        body.push(lines[i].replace(/^ {4}/, ""));
        i++;
      }
      while (body.length && blank(body[body.length - 1])) body.pop();
      out.push({ type: "code", lang: "", text: body.join("\n") });
      continue;
    }
    const para = [line.trimStart()];
    i++;
    while (i < lines.length && !blank(lines[i]) && !interrupts(lines[i])) {
      // Trailing spaces stay: two of them before a line end are a line break.
      para.push(lines[i].trimStart());
      i++;
    }
    out.push({ type: "paragraph", children: parseInline(para.join("\n")) });
  }
  return out;
}

/**
 * A list starting at `lines[start]`.
 * @returns {[Node, number]} the list and the index after it
 */
function parseList(lines, start) {
  const first = ITEM.exec(lines[start]);
  const ordered = /\d/.test(first[2]);
  const mark = ordered ? first[2].slice(-1) : first[2];
  const same = (m) => m && /\d/.test(m[2]) === ordered && (ordered ? m[2].slice(-1) : m[2]) === mark;
  const items = [];
  let loose = false;
  let i = start;
  while (i < lines.length) {
    const m = ITEM.exec(lines[i]);
    if (!same(m) || RULE.test(lines[i])) break;
    // What belongs to the item is indented to where its text starts.
    const pad = m[3].length >= 1 && m[3].length <= 4 && m[4] ? m[3].length : 1;
    const indent = m[1].length + m[2].length + pad;
    const body = [m[4] ? " ".repeat(Math.max(m[3].length - pad, 0)) + m[4] : ""];
    i++;
    let gap = false;
    while (i < lines.length) {
      const line = lines[i];
      if (blank(line)) {
        gap = true;
        body.push("");
        i++;
        continue;
      }
      const lead = line.length - line.trimStart().length;
      if (lead >= indent) {
        if (gap) loose = true;
        body.push(line.slice(indent));
      } else if (!gap && !interrupts(line) && !ITEM.test(line)) {
        // A paragraph that runs on without its indent.
        body.push(line.trimStart());
      } else break;
      gap = false;
      i++;
    }
    // A blank line between two items makes the list loose; one after the last does not.
    while (body.length && body[body.length - 1] === "") body.pop();
    const after = ITEM.exec(lines[i] ?? "");
    if (gap && same(after)) loose = true;
    let task = null;
    const box = /^\[([ xX])\](?:\s+|$)/.exec(body[0] ?? "");
    if (box) {
      task = box[1] !== " ";
      body[0] = body[0].slice(box[0].length);
    }
    items.push({ task, children: parseBlocks(body) });
  }
  return [{ type: "list", ordered, start: ordered ? Number(first[2].slice(0, -1)) : null, tight: !loose, items }, i];
}

/** An anchor from a heading's text: lower case, words joined by hyphens. */
export function slug(text) {
  return text
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-|-$/g, "");
}

/** Text as lines: one kind of line end, tabs as spaces. */
export function toLines(src) {
  return String(src ?? "")
    .replace(/\r\n?/g, "\n")
    .replace(/\t/g, "    ")
    .split("\n");
}

/**
 * Markdown to a tree. Blocks: `heading` (with an `id`), `paragraph`, `list`,
 * `quote`, `code`, `table`, `rule`.
 * @param {string} src
 * @returns {{ type: "root", children: Node[] }}
 */
export function parse(src) {
  const children = parseBlocks(toLines(src));
  // Anchors are unique in the document, in reading order.
  const seen = new Map();
  const visit = (nodes) => {
    for (const n of nodes) {
      if (n.type === "heading") {
        const base = slug(plainText(n.children)) || "section";
        const count = seen.get(base) ?? 0;
        seen.set(base, count + 1);
        n.id = count ? `${base}-${count + 1}` : base;
      } else if (n.type === "quote") visit(n.children);
      else if (n.type === "list") n.items.forEach((item) => visit(item.children));
    }
  };
  visit(children);
  return { type: "root", children };
}

/**
 * The common indent of the lines comes off, so Markdown can be indented in
 * the HTML that holds it.
 */
export function dedent(text) {
  const lines = toLines(text);
  while (lines.length && blank(lines[0])) lines.shift();
  while (lines.length && blank(lines[lines.length - 1])) lines.pop();
  const lead = Math.min(...lines.filter((l) => !blank(l)).map((l) => l.length - l.trimStart().length));
  return lines.map((l) => l.slice(Number.isFinite(lead) ? lead : 0)).join("\n");
}
