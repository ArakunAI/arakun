import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

import { themeFor, tokens } from "./index";

// Screens take colors, corners and text sizes from the theme, as the desktop
// takes them from theme and ui (src/design_lint.rs). This fails on one
// written anywhere else.

const SRC = join(__dirname, "..");

/** Every .ts and .tsx under src/, but the generated tokens and the tests. */
function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    if (!/\.tsx?$/.test(name) || /\.test\.tsx?$/.test(name) || path.endsWith(join("theme", "tokens.ts"))) return [];
    return [path];
  });
}

// Comments may name a color to say why; only code counts.
function code(text: string): string {
  return text.replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, " ")).replace(/^\s*\/\/.*$/gm, "");
}

const HEX = /(?<![\w&-])#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})(?![\w-])/g;
const FUNC = /\b(?:rgba?|hsla?)\(/g;
// A color by name, such as "white", given to a style key or a prop that ends in
// color. "transparent" is no color, so it may be written.
const NAMED = /\b(\w*[cC]olor\s*[:=]\s*(["'])(?!transparent\2)[a-zA-Z]+\2)/g;
// A number written for a corner or a text size. 0 is allowed: it is no corner.
const SIZE = /\b((?:border(?:[A-Z][a-z]+)*Radius|fontSize|lineHeight)\s*:\s*(?!0\b)\d[\d.]*)/g;

/** What is hand-written in one file, as "line: text". */
export function lint(text: string): string[] {
  const out: string[] = [];
  code(text)
    .split("\n")
    .forEach((line, i) => {
      const at = `${i + 1}: `;
      for (const m of line.matchAll(HEX)) out.push(at + m[0]);
      for (const m of line.matchAll(FUNC)) out.push(at + m[0]);
      for (const m of line.matchAll(NAMED)) out.push(at + m[1]);
      for (const m of line.matchAll(SIZE)) out.push(at + m[1]);
    });
  return out;
}

describe("the theme", () => {
  it("is dark unless the system asks for light", () => {
    expect(themeFor(null).color.background).toBe(tokens.dark.background);
    expect(themeFor("dark").dark).toBe(true);
    expect(themeFor("light").color.background).toBe(tokens.light.background);
  });

  it("catches a hand-written color, color name, corner or text size", () => {
    expect(lint('const s = { color: "#fff", backgroundColor: "rgba(0, 0, 0, 0.5)", borderRadius: 6 };')).toEqual([
      "1: #fff",
      "1: rgba(",
      "1: borderRadius: 6",
    ]);
    expect(lint("{ borderTopLeftRadius: 4, fontSize: 13, lineHeight: 18 }")).toEqual([
      "1: borderTopLeftRadius: 4",
      "1: fontSize: 13",
      "1: lineHeight: 18",
    ]);
    expect(lint('const s = { color: "white", backgroundColor: \'black\' };')).toEqual(["1: color: \"white\"", "1: backgroundColor: 'black'"]);
    expect(lint('<ActivityIndicator color="red" />')).toEqual(['1: color="red"']);
    expect(lint('{ borderColor: "transparent", shadowColor: theme.color.text }')).toEqual([]);
    expect(lint("{ borderRadius: 0, fontSize: theme.type.body.fontSize, color: theme.color.text }")).toEqual([]);
    expect(lint("// amber on white is #995C00\n/* rgb( in a comment */")).toEqual([]);
  });

  it("is the only place colors, corners and text sizes are written", () => {
    const files = sources(SRC);
    // A walk that finds nothing would pass: make sure it sees the app.
    expect(files.map((f) => relative(SRC, f))).toContain(join("app", "_layout.tsx"));
    const found = files.flatMap((f) => lint(readFileSync(f, "utf8")).map((x) => `${relative(SRC, f)}:${x}`));
    expect(found).toEqual([]);
  });
});
