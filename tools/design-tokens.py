#!/usr/bin/env python3
"""Write design/tokens.json into the phone page, the Expo app, iOS and Android.

    tools/design-tokens.py           write the generated files
    tools/design-tokens.py --check   fail if one differs from what it would write

The desktop app is not generated: a test in core/src/theme.rs checks it
against the same file. Nothing is written into cloud/, which is under
another license.
"""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "design" / "tokens.json"
CSS = ROOT / "phone" / "src" / "styles" / "tokens.css"
SWIFT = ROOT / "ios" / "Arakun" / "Tokens.swift"
TS = ROOT / "mobile" / "src" / "theme" / "tokens.ts"
KOTLIN = ROOT / "android" / "app" / "src" / "main" / "java" / "com" / "arakun" / "android" / "ui" / "Tokens.kt"

NOTE = "Generated from design/tokens.json by tools/design-tokens.py; do not edit."


def color(value):
    """(0xRRGGBB, alpha) from "#rrggbb" or ["#rrggbb", alpha]."""
    hex_, alpha = (value[0], value[1]) if isinstance(value, list) else (value, 1)
    if not (isinstance(hex_, str) and len(hex_) == 7 and hex_.startswith("#")):
        sys.exit(f"design/tokens.json: {value!r} is not #rrggbb")
    return int(hex_[1:], 16), float(alpha)


def num(n):
    """12 rather than 12.0."""
    return str(int(n)) if float(n).is_integer() else repr(float(n))


def camel(name):
    head, *rest = name.split("-")
    return head + "".join(p[:1].upper() + p[1:] for p in rest)


def pascal(name):
    c = camel(name)
    return c[:1].upper() + c[1:]


# --- The phone page --------------------------------------------------------


def css_color(value):
    rgb, alpha = color(value)
    if alpha == 1:
        return f"#{rgb:06x}"
    r, g, b = rgb >> 16, (rgb >> 8) & 0xFF, rgb & 0xFF
    return f"rgba({r}, {g}, {b}, {num(alpha)})"


def rem(px):
    # Against the browser's 16 px, so the page follows its text size.
    return f"{num(px / 16)}rem"


def css(t):
    dark, light = t["color"]["dark"], t["color"]["light"]
    out = [
        f"/* {NOTE}",
        "   The default theme is dark; its light one follows the phone's setting,",
        "   and its high contrast grays the phone's contrast setting.",
        "   The only file with colors and corners written out: tokens.test.ts",
        "   fails on one anywhere else. Text sizes are in rem, so they follow the",
        "   browser's text size. */",
        ":root {",
        "  color-scheme: dark;",
    ]
    out += [f"  --color-{k}: {css_color(v)};" for k, v in dark.items()]
    out.append("")
    out += [f"  --status-{k}: var(--color-{v});" for k, v in t["status"].items()]
    out.append("")
    out.append(f'  --font-sans: "{t["font"]["sans"]}", system-ui, sans-serif;')
    out.append(f'  --font-mono: "{t["font"]["mono"]}", ui-monospace, monospace;')
    out.append("")
    out += [f"  --radius-{k}: {num(v)}px;" for k, v in t["radius"].items()]
    out.append("")
    out += [f"  --space-{k}: {num(v)}px;" for k, v in t["space"].items()]
    out.append("")
    out += [f"  --text-{k}: {rem(v)};" for k, v in t["text"].items()]
    out.append("")
    for k, v in t["type"].items():
        out.append(f"  --type-{k}-size: {rem(v['size'])};")
        out.append(f"  --type-{k}-line: {rem(v['line'])};")
        out.append(f"  --type-{k}-weight: {num(v['weight'])};")
    out.append("")
    out += [f"  --size-{k}: {num(v)}px;" for k, v in t["size"].items()]
    out.append("")
    out += [f"  --motion-{k}: {num(v)}ms;" for k, v in t["motion"].items()]
    out += [
        "}",
        "",
        "@media (prefers-color-scheme: light) {",
        "  :root {",
        "    color-scheme: light;",
    ]
    # Only what light mode changes.
    out += [f"    --color-{k}: {css_color(v)};" for k, v in light.items() if v != dark.get(k)]
    out += ["  }", "}", ""]
    # High contrast after both schemes, so its grays win in either. Each
    # scheme lists all of them: the light block above would otherwise leave
    # dark grays in place.
    for mode, query in (("dark", ""), ("light", " and (prefers-color-scheme: light)")):
        out += [f"@media (prefers-contrast: more){query} {{", "  :root {"]
        out += [f"    --color-{k}: {css_color(v)};" for k, v in t["high-contrast"][mode].items()]
        out += ["  }", "}", ""]
    return "\n".join(out[:-1]) + "\n"


# --- The Expo app ----------------------------------------------------------


def ts_color(value):
    # React Native reads "#rrggbb" and "rgba(...)" on every platform.
    return f'"{css_color(value)}"'


def ts_map(name, items, doc=None):
    out = [f"/** {doc} */"] if doc else []
    out.append(f"export const {name} = {{")
    out += [f"  {camel(k)}: {v}," for k, v in items]
    out += ["} as const;", ""]
    return out


def typescript(t):
    dark, light = t["color"]["dark"], t["color"]["light"]
    out = [
        f"// {NOTE}",
        "// src/theme/index.ts is where screens get their colors and type; it",
        "// reads these. theme.test.ts fails on a color or size written elsewhere.",
        "",
    ]
    out += ts_map("dark", [(k, ts_color(v)) for k, v in dark.items()])
    # The full set, so a key light mode leaves out still has a value.
    out += ts_map("light", [(k, ts_color(light.get(k, v))) for k, v in dark.items()])
    brand = {k: v for k, v in t["brand"].items() if not k.startswith("$")}
    out += ts_map("brand", [(k, ts_color(v)) for k, v in brand.items()], "The raccoon's fur and ink, the same in dark and light.")
    out += ts_map("status", [(k, f'"{camel(v)}"') for k, v in t["status"].items()], "Which color each state takes, by name in dark and light.")
    out += ts_map("family", [(k, f'"{v}"') for k, v in t["font"].items()])
    for group in ("radius", "space", "text", "size"):
        out += ts_map(group, [(k, num(v)) for k, v in t[group].items()])
    out += ts_map(
        "type",
        [
            (k, f"{{ fontSize: {num(v['size'])}, lineHeight: {num(v['line'])}, fontWeight: \"{num(v['weight'])}\" }}")
            for k, v in t["type"].items()
        ],
        "Size and line height in points; React Native scales them with the system text size.",
    )
    out += ts_map("motion", [(k, num(v)) for k, v in t["motion"].items()], "Durations in milliseconds.")
    return "\n".join(out)


# --- iOS -------------------------------------------------------------------


def swift_color(value):
    rgb, alpha = color(value)
    return f"Tokens.Rgba(hex: 0x{rgb:06X}, alpha: {num(alpha)})"


def swift(t):
    out = [
        f"// {NOTE}",
        "// Theme.swift is where views get their colors and type; it reads these.",
        "import CoreGraphics",
        "",
        "enum Tokens {",
        "    struct Rgba {",
        "        let hex: UInt32",
        "        let alpha: CGFloat",
        "    }",
        "",
        "    struct TypeStyle {",
        "        let size: CGFloat",
        "        let line: CGFloat",
        "        let weight: Int",
        "    }",
        "",
    ]
    for mode in ("dark", "light"):
        out.append(f"    enum {pascal(mode)} {{")
        out += [f"        static let {camel(k)} = {swift_color(v)}" for k, v in t["color"][mode].items()]
        out += ["    }", ""]
    out.append("    /// The grays in place of Dark's and Light's when the system asks for more contrast.")
    out.append("    enum HighContrast {")
    for mode in ("dark", "light"):
        out.append(f"        enum {pascal(mode)} {{")
        out += [f"            static let {camel(k)} = {swift_color(v)}" for k, v in t["high-contrast"][mode].items()]
        out.append("        }")
    out += ["    }", ""]
    out.append("    /// Which color each state takes, by name in Dark and Light.")
    out.append("    enum Status {")
    out += [f'        static let {camel(k)} = "{camel(v)}"' for k, v in t["status"].items()]
    out += ["    }", "", "    enum Family {"]
    out += [f'        static let {camel(k)} = "{v}"' for k, v in t["font"].items()]
    out += ["    }", ""]
    for group, unit in (("radius", "CGFloat"), ("space", "CGFloat"), ("text", "CGFloat"), ("size", "CGFloat")):
        out.append(f"    enum {pascal(group)} {{")
        out += [f"        static let {camel(k)}: {unit} = {num(v)}" for k, v in t[group].items()]
        out += ["    }", ""]
    out.append("    enum Style {")
    for k, v in t["type"].items():
        out.append(
            f"        static let {camel(k)} = TypeStyle(size: {num(v['size'])}, line: {num(v['line'])}, weight: {num(v['weight'])})"
        )
    out += ["    }", "", "    /// Durations in seconds.", "    enum Motion {"]
    out += [f"        static let {camel(k)}: Double = {num(v / 1000)}" for k, v in t["motion"].items()]
    out += ["    }", "}", ""]
    return "\n".join(out)


# --- Android ---------------------------------------------------------------


def kotlin_color(value):
    rgb, alpha = color(value)
    return f"Color(0x{round(alpha * 255):02X}{rgb:06X})"


def kotlin(t):
    out = [
        f"// {NOTE}",
        "// Theme.kt is where screens get their colors and type; it reads these.",
        "package com.arakun.android.ui",
        "",
        "import androidx.compose.ui.graphics.Color",
        "import androidx.compose.ui.unit.dp",
        "import androidx.compose.ui.unit.sp",
        "",
        "object Tokens {",
        "    data class TypeStyle(val size: Int, val line: Int, val weight: Int)",
        "",
    ]
    for mode in ("dark", "light"):
        out.append(f"    object {pascal(mode)} {{")
        out += [f"        val {camel(k)} = {kotlin_color(v)}" for k, v in t["color"][mode].items()]
        out += ["    }", ""]
    out.append("    /** The grays in place of Dark's and Light's when the system asks for more contrast. */")
    out.append("    object HighContrast {")
    for mode in ("dark", "light"):
        out.append(f"        object {pascal(mode)} {{")
        out += [f"            val {camel(k)} = {kotlin_color(v)}" for k, v in t["high-contrast"][mode].items()]
        out.append("        }")
    out += ["    }", ""]
    out.append("    /** Which color each state takes, by name in Dark and Light. */")
    out.append("    object Status {")
    out += [f'        val {camel(k)} = "{camel(v)}"' for k, v in t["status"].items()]
    out += ["    }", "", "    object Family {"]
    out += [f'        val {camel(k)} = "{v}"' for k, v in t["font"].items()]
    out += ["    }", ""]
    for group in ("radius", "space", "size"):
        out.append(f"    object {pascal(group)} {{")
        out += [f"        val {camel(k)} = {num(v)}.dp" for k, v in t[group].items()]
        out += ["    }", ""]
    out.append("    object Text {")
    out += [f"        val {camel(k)} = {num(v)}.sp" for k, v in t["text"].items()]
    out += ["    }", "", "    /** Size and line height in sp. */", "    object Style {"]
    for k, v in t["type"].items():
        out.append(f"        val {camel(k)} = TypeStyle({num(v['size'])}, {num(v['line'])}, {num(v['weight'])})")
    out += ["    }", "", "    /** Durations in milliseconds. */", "    object Motion {"]
    out += [f"        val {camel(k)} = {num(v)}" for k, v in t["motion"].items()]
    out += ["    }", "}", ""]
    return "\n".join(out)


def main():
    check = "--check" in sys.argv[1:]
    tokens = json.loads(SOURCE.read_text())
    stale = []
    for path, text in ((CSS, css(tokens)), (TS, typescript(tokens)), (SWIFT, swift(tokens)), (KOTLIN, kotlin(tokens))):
        if check:
            if not path.exists() or path.read_text() != text:
                stale.append(path.relative_to(ROOT))
        else:
            path.write_text(text)
    if stale:
        for p in stale:
            print(f"{p} differs from design/tokens.json", file=sys.stderr)
        print("Run tools/design-tokens.py and commit the result.", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
