// What `/` and `@` complete in the composer, as the desktop's composer does:
// `/name` as the draft's first word lists the session's commands, `@path` in
// any word the files of its project.

/** The most rows the list shows, as on the desktop. */
export const ROWS = 8;

export interface Command {
  name: string;
  description?: string | null;
}

export interface Item {
  label: string;
  detail?: string;
  /** What replaces the word, with a space after it. */
  insert: string;
}

/** What to complete: the word `start..end` of the draft, and the rows for it. */
export interface Completion {
  kind: "command" | "file";
  start: number;
  end: number;
  items: Item[];
  /** Files only: the computer sent part of them, so a file may be missing. */
  cut?: boolean;
}

/** The commands of a `commands` message, without the ones that make no sense. */
export function readCommands(list: unknown[]): Command[] {
  return list.flatMap((c) => {
    const o = c as { name?: unknown; description?: unknown };
    if (typeof o?.name !== "string" || !o.name) return [];
    return [{ name: o.name, description: typeof o.description === "string" ? o.description : null }];
  });
}

/** The word that ends at `caret`, and where it starts. */
export function wordAt(text: string, caret: number): { start: number; word: string } {
  let start = caret;
  while (start > 0 && !/\s/.test(text[start - 1])) start--;
  return { start, word: text.slice(start, caret) };
}

/** Whether the word at `caret` asks for completion, and which kind. */
export function wants(text: string, caret: number): { kind: "command" | "file"; start: number; query: string } | null {
  const { start, word } = wordAt(text, caret);
  if (start === 0 && word.startsWith("/")) return { kind: "command", start, query: word.slice(1).toLowerCase() };
  if (word.startsWith("@")) return { kind: "file", start, query: word.slice(1).toLowerCase() };
  return null;
}

/** The commands whose name starts with `query` (lower case). */
export function commandItems(commands: Command[], query: string): Item[] {
  const seen = new Set<string>();
  return commands
    .filter((c) => {
      const key = c.name.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return key.startsWith(query);
    })
    .slice(0, ROWS)
    .map((c) => ({ label: `/${c.name}`, detail: c.description || undefined, insert: `/${c.name} ` }));
}

/**
 * The files matching `query` (lower case): names that start with it first,
 * then paths that contain it, shorter ones first.
 */
export function fileItems(files: string[], query: string): Item[] {
  const scored: [number, string][] = [];
  for (const f of files) {
    if (!query) {
      scored.push([2, f]);
      continue;
    }
    const name = f.slice(f.lastIndexOf("/") + 1).toLowerCase();
    if (name.startsWith(query)) scored.push([0, f]);
    else if (f.toLowerCase().includes(query)) scored.push([1, f]);
  }
  scored.sort((a, b) => a[0] - b[0] || a[1].length - b[1].length || (a[1] < b[1] ? -1 : a[1] > b[1] ? 1 : 0));
  return scored.slice(0, ROWS).map(([, f]) => ({ label: f, insert: `@${f} ` }));
}

/**
 * The completion for the draft with the caret at `caret`, or null for none.
 * `cut`: the files are only part of the project's.
 */
export function complete(text: string, caret: number, commands: Command[], files: string[] | null, cut = false): Completion | null {
  const w = wants(text, caret);
  if (!w) return null;
  if (w.kind === "command") {
    // A command is one word: a space after it ends the list.
    const items = commandItems(commands, w.query);
    return items.length ? { kind: "command", start: w.start, end: caret, items } : null;
  }
  if (!files) return null;
  const items = fileItems(files, w.query);
  // With part of the files, no match is not "no such file": it is said.
  if (!items.length && !cut) return null;
  return { kind: "file", start: w.start, end: caret, items, cut };
}

/** The draft with `item` in place of the word, and where the caret goes after it. */
export function accept(text: string, c: Completion, item: Item): { text: string; caret: number } {
  const rest = text.slice(c.end);
  // Completing before a space: no second one.
  const insert = /^\s/.test(rest) ? item.insert.trimEnd() : item.insert;
  const before = text.slice(0, c.start) + insert;
  return { text: before + rest, caret: before.length };
}
