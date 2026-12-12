// A small markdown: paragraphs, headings, lists, fenced and inline code, bold,
// italics, links, quotes, tables and pictures. Enough for what agents write.
// A port of phone/src/lib/markdown.tsx that builds a tree instead of
// elements, so the reader (Markdown.tsx) draws it with React Native's own
// parts and text from an agent is never markup.

export type Inline =
  | string
  | { t: "br" }
  | { t: "code"; text: string }
  | { t: "pic"; url: string; alt: string }
  | { t: "b" | "i"; kids: Inline[] }
  | { t: "a"; href: string; kids: Inline[] };

/** How a table cell lines up: figures on the right, long text with room to wrap. */
export type CellKind = "num" | "long" | undefined;

export interface Cell {
  kids: Inline[];
  kind: CellKind;
  /** The cell as written, for a reader that opens the table whole. */
  text: string;
}

export type Block =
  | { t: "h"; level: 1 | 2 | 3; kids: Inline[] }
  | { t: "ul" | "ol"; items: Inline[][] }
  | { t: "pre"; lang: string; text: string; closed: boolean }
  | { t: "quote"; blocks: Block[] }
  | { t: "table"; head: Cell[]; rows: Cell[][] }
  | { t: "p"; kids: Inline[] };

const BULLET = /^\s*[-*+]\s+/;
const NUMBER = /^\s*\d+[.)]\s+/;
const MARK = /^\s*([-*+]|\d+[.)])\s+/;

export function parse(src: string): Block[] {
  const lines = String(src ?? "").split("\n");
  const out: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const fence = line.match(/^\s*```(\w*)/);
    if (fence) {
      const code: string[] = [];
      i++;
      while (i < lines.length && !/^\s*```/.test(lines[i])) code.push(lines[i++]);
      const closed = i < lines.length;
      i++;
      out.push({ t: "pre", lang: fence[1], text: code.join("\n"), closed });
      continue;
    }
    const head = line.match(/^(#{1,6})\s+(.*)/);
    if (head) {
      out.push({ t: "h", level: Math.min(3, head[1].length) as 1 | 2 | 3, kids: inline(head[2]) });
      i++;
      continue;
    }
    if (BULLET.test(line) || NUMBER.test(line)) {
      const ordered = NUMBER.test(line);
      const items: Inline[][] = [];
      while (i < lines.length && (BULLET.test(lines[i]) || NUMBER.test(lines[i]))) {
        let item = lines[i].replace(MARK, "");
        i++;
        while (i < lines.length && /^\s{2,}\S/.test(lines[i]) && !MARK.test(lines[i])) {
          item += " " + lines[i].trim();
          i++;
        }
        items.push(inline(item));
      }
      out.push({ t: ordered ? "ol" : "ul", items });
      continue;
    }
    if (/^\s*>/.test(line)) {
      const q: string[] = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) q.push(lines[i++].replace(/^\s*>\s?/, ""));
      out.push({ t: "quote", blocks: parse(q.join("\n")) });
      continue;
    }
    if (/^\s*\|/.test(line) && i + 1 < lines.length && /^\s*\|?\s*:?-+/.test(lines[i + 1])) {
      const rows: string[] = [];
      while (i < lines.length && /^\s*\|/.test(lines[i])) rows.push(lines[i++]);
      out.push(table(rows));
      continue;
    }
    if (line.trim() === "") {
      i++;
      continue;
    }
    const para: string[] = [];
    while (i < lines.length && lines[i].trim() !== "" && !/^\s*(```|#{1,6}\s|[-*+]\s|\d+[.)]\s|>|\|)/.test(lines[i])) {
      para.push(lines[i++]);
    }
    if (para.length === 0) para.push(lines[i++]);
    out.push({ t: "p", kids: inline(para.join("\n")) });
  }
  return out;
}

const cells = (row: string) =>
  row
    .trim()
    .replace(/^\||\|$/g, "")
    .split("|")
    .map((c) => c.trim());

// Figures line up on the right, as in a spreadsheet.
const isFigure = (c: string) => /^[-+−]?[$€£]?\s?[\d.,]+\s?(%|ms|s|x|k|M|GB|MB|KB)?$/.test(c);

// Short cells stay on one line; long ones get room to wrap into a few.
const kindOf = (c: string): CellKind => (isFigure(c) ? "num" : c.length > 28 ? "long" : undefined);

function table(rows: string[]): Block {
  const cell = (c: string): Cell => ({ kids: inline(c), kind: kindOf(c), text: c });
  return { t: "table", head: cells(rows[0]).map((c) => ({ ...cell(c), kind: undefined })), rows: rows.slice(2).map((r) => cells(r).map(cell)) };
}

// Inline spans. Like the phone page's, this runs the same passes in the same
// order, but a match becomes a marker pair (\u0002 n ... \u0003 n), and the
// markers turn into a tree at the end. Codes and pictures leave first
// (\u0000 n, \u0001 n) so nothing inside them is touched.
interface Open {
  tag: "b" | "i" | "a";
  href?: string;
}

export function inline(raw: string): Inline[] {
  // The markers are control characters. Text that carries them would point at
  // spans that do not exist, so they go before anything else.
  const text = raw.replace(/[\u0000-\u0003]/g, "");
  const codes: string[] = [];
  const shots: { alt: string; url: string }[] = [];
  const opens: Open[] = [];
  const wrap = (tag: Open["tag"], inner: string, href?: string) => `\u0002${opens.push({ tag, href }) - 1}\u0002${inner}\u0003${opens.length - 1}\u0003`;

  let s = text.replace(/`([^`]+)`/g, (_, c: string) => `\u0000${codes.push(c) - 1}\u0000`);
  s = s.replace(/!\[([^\]]*)\]\(((?:\/|https?:\/\/|data:)[^\s)]+)\)/g, (_, alt: string, url: string) => `\u0001${shots.push({ alt, url }) - 1}\u0001`);
  s = s
    .replace(/\*\*(.+?)\*\*/g, (_, t: string) => wrap("b", t))
    .replace(/(^|\W)_(.+?)_(?=\W|$)/g, (_, pre: string, t: string) => pre + wrap("i", t))
    .replace(/(^|\W)\*(.+?)\*(?=\W|$)/g, (_, pre: string, t: string) => pre + wrap("i", t))
    // A link's address may hold no marker, or a code, a picture or bold put
    // back into it would end up in the address (GHSA-756p-frh7-w9cw).
    .replace(/\[([^\]]+)\]\((https?:\/\/[^\s)<\u0000-\u0003]+)\)/g, (_, t: string, url: string) => wrap("a", t, url));

  // Fold the markers into a tree. A close pops to its open, as a browser
  // would, so a crossing pair cannot leave a span open.
  type Frame = { open: number; kids: Inline[] };
  const stack: Frame[] = [{ open: -1, kids: [] }];
  const top = () => stack[stack.length - 1].kids;
  const close = () => {
    const f = stack.pop()!;
    const o = opens[f.open];
    top().push(o.tag === "a" ? { t: "a", href: o.href!, kids: f.kids } : { t: o.tag, kids: f.kids });
  };
  const plain = (t: string) => {
    t.split("\n").forEach((part, j) => {
      if (j) top().push({ t: "br" });
      if (part) top().push(part);
    });
  };
  let last = 0;
  for (const m of s.matchAll(/\u0000(\d+)\u0000|\u0001(\d+)\u0001|\u0002(\d+)\u0002|\u0003(\d+)\u0003/g)) {
    plain(s.slice(last, m.index));
    last = m.index + m[0].length;
    if (m[1] !== undefined) top().push({ t: "code", text: codes[+m[1]] });
    else if (m[2] !== undefined) top().push({ t: "pic", ...shots[+m[2]] });
    else if (m[3] !== undefined) stack.push({ open: +m[3], kids: [] });
    else {
      let at = stack.length - 1;
      while (at > 0 && stack[at].open !== +m[4]) at--;
      while (at > 0 && stack.length > at) close();
    }
  }
  plain(s.slice(last));
  while (stack.length > 1) close();
  return stack[0].kids;
}

/** The words of a span, for a screen reader's name or a test. */
export function plainText(kids: Inline[]): string {
  return kids
    .map((k) => {
      if (typeof k === "string") return k;
      if (k.t === "br") return "\n";
      if (k.t === "code") return k.text;
      if (k.t === "pic") return k.alt;
      return plainText(k.kids);
    })
    .join("");
}
