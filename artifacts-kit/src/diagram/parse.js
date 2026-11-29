// SPDX-License-Identifier: AGPL-3.0-only
// Mermaid's `flowchart` subset, read into the graph a diagram is laid out
// from. No DOM and no dependency. A line that cannot be read is reported
// with its number and skipped, so one typo never costs the whole drawing.
//
// The text is not trusted: nothing here runs or interprets it beyond the
// grammar below, and `click` lines are dropped.

const DIRECTIONS = { TD: "TB", TB: "TB", BT: "BT", LR: "LR", RL: "RL" };

// Longest opener first: "([" must win over "(".
const SHAPES = [
  ["(((", [[")))", "circle"]]],
  ["([", [["])", "stadium"]]],
  ["[(", [[")]", "database"]]],
  ["((", [["))", "circle"]]],
  ["[[", [["]]", "subroutine"]]],
  ["{{", [["}}", "hexagon"]]],
  ["[/", [["/]", "parallelogram"], ["\\]", "trapezoid"]]],
  ["[\\", [["\\]", "parallelogram-alt"], ["/]", "trapezoid-alt"]]],
  ["[", [["]", "rect"]]],
  ["(", [[")", "round"]]],
  ["{", [["}", "diamond"]]],
  [">", [["]", "flag"]]],
];

const ID = /^[\p{L}\p{N}_](?:[\p{L}\p{N}_]|[.-](?=[\p{L}\p{N}_]))*/u;
const OTHER_KINDS = /^(sequenceDiagram|classDiagram|stateDiagram|erDiagram|gantt|pie|journey|gitGraph|mindmap|timeline|quadrantChart|sankey|xychart|block|C4)/i;
const ENTITIES = { quot: '"', amp: "&", lt: "<", gt: ">", nbsp: " ", apos: "'" };

class Fail extends Error {}

/**
 * Text between quotes or brackets, made plain: `<br>` and `\n` break the
 * line, `#quot;` and `#9829;` become their characters.
 */
export function cleanLabel(raw) {
  let s = String(raw).trim();
  if (s.length >= 2 && s.startsWith('"') && s.endsWith('"')) s = s.slice(1, -1);
  // A Mermaid "markdown string" wraps the text in backticks.
  if (s.length >= 2 && s.startsWith("`") && s.endsWith("`")) s = s.slice(1, -1);
  s = s
    .replace(/<br\s*\/?>/gi, "\n")
    .replace(/\\n/g, "\n")
    .replace(/[#&](\d+);/g, (_, n) => String.fromCodePoint(Math.min(Number(n), 0x10ffff)))
    .replace(/[#&]([a-z]+);/g, (all, name) => ENTITIES[name] ?? all);
  return s
    .split("\n")
    .map((l) => l.trim())
    .join("\n")
    .trim();
}

/** One statement's scanner: a position in a string. */
class Scanner {
  constructor(s) {
    this.s = s;
    this.i = 0;
  }
  ws() {
    while (this.i < this.s.length && /\s/.test(this.s[this.i])) this.i++;
  }
  get done() {
    this.ws();
    return this.i >= this.s.length;
  }
  rest() {
    return this.s.slice(this.i);
  }
  at(text) {
    return this.s.startsWith(text, this.i);
  }

  id() {
    this.ws();
    const m = ID.exec(this.rest());
    if (!m) throw new Fail(`expected a node id at "${this.rest().slice(0, 24)}"`);
    this.i += m[0].length;
    return m[0];
  }

  /** `[label]`, `((label))` and so on right after an id, or `null`. */
  shape() {
    for (const [open, closers] of SHAPES) {
      if (!this.at(open)) continue;
      const from = this.i + open.length;
      let j = from;
      while (j < this.s.length && /\s/.test(this.s[j])) j++;
      let raw;
      if (this.s[j] === '"') {
        const end = this.s.indexOf('"', j + 1);
        if (end < 0) throw new Fail("a quoted label is not closed");
        raw = this.s.slice(j, end + 1);
        j = end + 1;
        while (j < this.s.length && /\s/.test(this.s[j])) j++;
        const closer = closers.find(([c]) => this.s.startsWith(c, j));
        if (!closer) throw new Fail(`expected "${closers[0][0]}" after the label`);
        this.i = j + closer[0].length;
        return { shape: closer[1], label: cleanLabel(raw) };
      }
      let best = null;
      for (const closer of closers) {
        const end = this.s.indexOf(closer[0], from);
        if (end >= 0 && (!best || end < best.end)) best = { end, closer };
      }
      if (!best) throw new Fail(`"${open}" is not closed with "${closers[0][0]}"`);
      raw = this.s.slice(from, best.end);
      this.i = best.end + best.closer[0].length;
      return { shape: best.closer[1], label: cleanLabel(raw) };
    }
    return null;
  }

  /** A node as written: id, optional shape and label, optional `:::class`. */
  node() {
    const id = this.id();
    const shaped = this.shape();
    const classes = [];
    while (this.at(":::")) {
      this.i += 3;
      const m = /^[\w-]+/.exec(this.rest());
      if (!m) throw new Fail('expected a class name after ":::"');
      classes.push(m[0]);
      this.i += m[0].length;
    }
    return { id, ...(shaped ?? {}), classes };
  }

  /** A link between two nodes, or `null` when the next thing is not one. */
  link() {
    this.ws();
    const s = this.rest();
    let m;
    let out = null;
    const ends = (tail, head) => ({
      tail: tail === "<" ? "arrow" : tail === "o" ? "circle" : tail === "x" ? "cross" : "none",
      head: head === ">" ? "arrow" : head === "o" ? "circle" : head === "x" ? "cross" : "none",
    });
    if ((m = /^([<ox])?-(\.+)-([>ox])?/.exec(s))) {
      out = { style: "dashed", length: m[2].length, ...ends(m[1], m[3]) };
      this.i += m[0].length;
    } else if ((m = /^([<ox])?(-{2,}|={2,})([>ox])?/.exec(s))) {
      const n = m[2].length;
      const style = m[2][0] === "=" ? "thick" : "solid";
      if (!m[3] && n === 2) {
        // "-- text -->": the label sits inside the link.
        const c = m[2][0];
        const close = new RegExp(`(\\${c}{2,})([>ox])|(\\${c}{3,})`).exec(s.slice(m[0].length));
        if (!close) throw new Fail(`a link that starts with "${m[2]}" needs text and an end such as "${c}${c}>"`);
        const label = cleanLabel(s.slice(m[0].length, m[0].length + close.index));
        const dashes = (close[1] ?? close[3]).length;
        out = { style, length: Math.max(close[2] ? dashes - 1 : dashes - 2, 1), ...ends(m[1], close[2]), label };
        this.i += m[0].length + close.index + close[0].length;
      } else {
        out = { style, length: Math.max(m[3] ? n - 1 : n - 2, 1), ...ends(m[1], m[3]) };
        this.i += m[0].length;
      }
    } else if ((m = /^([<ox])?(-\.|=\.)/.exec(s)) && m[2] === "-.") {
      // "-. text .->"
      const close = /(\.+)-([>ox])?/.exec(s.slice(m[0].length));
      if (!close) throw new Fail('a link that starts with "-." needs text and an end such as ".->"');
      const label = cleanLabel(s.slice(m[0].length, m[0].length + close.index));
      out = { style: "dashed", length: close[1].length, ...ends(m[1], close[2]), label };
      this.i += m[0].length + close.index + close[0].length;
    } else {
      return null;
    }
    this.ws();
    if (this.at("|")) {
      // A quoted label may hold a pipe of its own.
      const quoted = /^\|\s*"[^"]*"\s*\|/.exec(this.rest());
      const end = quoted ? this.i + quoted[0].length - 1 : this.s.indexOf("|", this.i + 1);
      if (end < 0) throw new Fail('an edge label "|text|" is not closed');
      out.label = cleanLabel(this.s.slice(this.i + 1, end));
      this.i = end + 1;
    }
    return out;
  }
}

/** Splits a line at `;` outside quotes and brackets. */
function statements(line) {
  const out = [];
  let depth = 0;
  let quoted = false;
  let start = 0;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (c === '"') quoted = !quoted;
    else if (quoted) continue;
    else if ("([{".includes(c)) depth++;
    else if (")]}".includes(c)) depth = Math.max(depth - 1, 0);
    else if (c === ";" && depth === 0) {
      out.push(line.slice(start, i));
      start = i + 1;
    }
  }
  out.push(line.slice(start));
  return out.map((s) => s.trim()).filter(Boolean);
}

/**
 * Reads Mermaid flowchart text.
 * @param {string} text
 * @returns {{ graph: { direction: string, nodes: object[], edges: object[], groups: object[], steps: object[] }, errors: { line: number, message: string }[] }}
 */
export function parseMermaid(text) {
  const errors = [];
  const nodes = new Map();
  const edges = [];
  const groups = new Map();
  const open = [];
  const steps = new Map();
  const accent = new Set();
  let direction = null;
  let header = false;
  let auto = 0;

  const touch = (n) => {
    let node = nodes.get(n.id);
    if (!node) {
      node = { id: n.id, label: n.id, shape: "rect", group: null };
      nodes.set(n.id, node);
    }
    if (n.shape) {
      node.shape = n.shape;
      node.label = n.label === "" ? n.id : n.label;
    }
    if (n.classes.includes("accent")) accent.add(n.id);
    // The innermost subgraph that names a node first owns it.
    if (!node.group && open.length) node.group = open[open.length - 1].id;
    return node;
  };

  const chain = (s) => {
    const sc = new Scanner(s);
    const group = () => {
      const list = [sc.node()];
      for (sc.ws(); sc.at("&"); sc.ws()) {
        sc.i++;
        list.push(sc.node());
      }
      return list;
    };
    // Parse the whole statement before it changes anything: half a line
    // must not leave half its nodes behind.
    const parts = [group()];
    const links = [];
    while (!sc.done) {
      const link = sc.link();
      if (!link) throw new Fail(`expected a link such as "-->" at "${sc.rest().slice(0, 24)}"`);
      links.push(link);
      parts.push(group());
    }
    parts.forEach((list) => list.forEach(touch));
    links.forEach((link, i) => {
      for (const a of parts[i]) {
        for (const b of parts[i + 1]) edges.push({ from: a.id, to: b.id, label: "", ...link });
      }
    });
  };

  const directive = (body, line) => {
    let m;
    if ((m = /^step\s+(\d+)\s*:\s*(.*)$/i.exec(body))) {
      const ids = [];
      for (const item of m[2].split(",").map((s) => s.trim()).filter(Boolean)) {
        const sc = new Scanner(item);
        const from = sc.id();
        if (sc.done) {
          ids.push(from);
          continue;
        }
        if (!sc.link()) throw new Fail(`in a step, write a node id or an edge such as "a-->b", not "${item}"`);
        ids.push(`${from}->${sc.id()}`);
      }
      const n = Number(m[1]);
      if (n < 1 || n > 99) throw new Fail("steps are numbered from 1");
      const step = steps.get(n) ?? { ids: [], caption: "", line };
      step.ids.push(...ids);
      steps.set(n, step);
    } else if ((m = /^caption\s+(\d+)\s*:\s*(.*)$/i.exec(body))) {
      const n = Number(m[1]);
      const step = steps.get(n) ?? { ids: [], caption: "", line };
      step.caption = cleanLabel(m[2]);
      steps.set(n, step);
    }
    // Anything else after %% is a comment.
  };

  const lines = String(text).replace(/\r\n?/g, "\n").split("\n");
  let frontMatter = false;
  lines.forEach((raw, index) => {
    const line = index + 1;
    const trimmed = raw.trim();
    if (!trimmed) return;
    // A YAML block at the very top (Mermaid's title and config) is skipped.
    if (trimmed === "---" && (frontMatter || (!header && !nodes.size))) {
      frontMatter = !frontMatter;
      return;
    }
    if (frontMatter) return;
    try {
      if (trimmed.startsWith("%%")) {
        if (!trimmed.startsWith("%%{")) directive(trimmed.slice(2).trim(), line);
        return;
      }
      for (const s of statements(trimmed)) statement(s, line);
    } catch (e) {
      if (!(e instanceof Fail)) throw e;
      errors.push({ line, message: e.message });
    }
  });

  function statement(s, line) {
    let m;
    if (!header) {
      header = true;
      if ((m = /^(?:flowchart|graph)(?:\s+(\S+))?$/i.exec(s))) {
        if (m[1] && !DIRECTIONS[m[1].toUpperCase()]) throw new Fail(`no direction "${m[1]}": TD, TB, BT, LR, RL`);
        direction = DIRECTIONS[(m[1] ?? "TD").toUpperCase()];
        return;
      }
      if (OTHER_KINDS.test(s)) throw new Fail(`only Mermaid flowcharts are drawn, not "${s.split(/\s/)[0]}"`);
      errors.push({ line, message: 'the text should start with "flowchart TD" (or LR, RL, BT)' });
    }
    const word = /^[A-Za-z]+/.exec(s)?.[0] ?? "";
    const after = s.slice(word.length);
    const spaced = after === "" || /^\s/.test(after);
    if (word === "subgraph" && spaced) {
      const rest = after.trim();
      let id;
      let label;
      if ((m = /^([^\s[]+)\s*\[(.*)\]$/.exec(rest))) [id, label] = [m[1], cleanLabel(m[2])];
      else if (/^".*"$/.test(rest)) [id, label] = [`subgraph-${++auto}`, cleanLabel(rest)];
      else if (rest) [id, label] = [rest, rest];
      else [id, label] = [`subgraph-${++auto}`, ""];
      if (groups.has(id)) throw new Fail(`there are two subgraphs "${id}"`);
      const g = { id, label, parent: open.length ? open[open.length - 1].id : null, line };
      groups.set(id, g);
      open.push(g);
    } else if (word === "end" && after.trim() === "") {
      if (!open.pop()) throw new Fail('"end" without a subgraph to close');
    } else if (word === "direction" && spaced) {
      const d = DIRECTIONS[after.trim().toUpperCase()];
      if (!d) throw new Fail(`no direction "${after.trim()}": TD, TB, BT, LR, RL`);
      // Inside a subgraph it would turn only that part; one direction is drawn.
      if (!open.length) direction = d;
    } else if (word === "class" && spaced) {
      if (!(m = /^(\S+)\s+(\S+)$/.exec(after.trim()))) throw new Fail('write "class a,b name"');
      if (m[2].split(",").includes("accent")) m[1].split(",").forEach((id) => id && accent.add(id));
    } else if (["classDef", "style", "linkStyle", "click", "accTitle", "accDescr"].includes(word) && (spaced || after.startsWith(":"))) {
      // Read and dropped: the look styles the drawing, and a page that
      // came as text must not get links or scripts from it.
    } else {
      chain(s);
    }
  }

  for (const g of open) errors.push({ line: g.line, message: `subgraph "${g.id}" is not closed with "end"` });

  const seen = new Map();
  const outEdges = edges.map((e) => {
    const base = `${e.from}->${e.to}`;
    const n = (seen.get(base) ?? 0) + 1;
    seen.set(base, n);
    return { id: n === 1 ? base : `${base}#${n}`, ...e };
  });
  const outNodes = [...nodes.values()].map((n) => ({ ...n, accent: accent.has(n.id) }));
  const count = Math.max(0, ...steps.keys());
  const outSteps = Array.from({ length: count }, (_, i) => steps.get(i + 1) ?? { ids: [], caption: "" });
  return {
    graph: {
      direction: direction ?? "TB",
      nodes: outNodes,
      edges: outEdges,
      groups: [...groups.values()].map(({ id, label, parent }) => ({ id, label, parent })),
      steps: outSteps.map(({ ids, caption }) => ({ ids, caption })),
    },
    errors,
  };
}
