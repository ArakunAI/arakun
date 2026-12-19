#!/usr/bin/env python3
"""Write design/tokens.json into the Expo app, the Wear OS app and the home screen widget.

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
TS = ROOT / "mobile" / "src" / "theme" / "tokens.ts"
WEAR = ROOT / "mobile" / "wear" / "src" / "main" / "res" / "values" / "tokens.xml"
WIDGET = ROOT / "mobile" / "modules" / "widgets" / "android" / "src" / "main" / "res"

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


def rgb_text(value):
    """"#rrggbb", or "rgba(...)" when it has an alpha."""
    rgb, alpha = color(value)
    if alpha == 1:
        return f"#{rgb:06x}"
    r, g, b = rgb >> 16, (rgb >> 8) & 0xFF, rgb & 0xFF
    return f"rgba({r}, {g}, {b}, {num(alpha)})"


# --- The Expo app ----------------------------------------------------------


def ts_color(value):
    # React Native reads "#rrggbb" and "rgba(...)" on every platform.
    return f'"{rgb_text(value)}"'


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


# --- The Wear OS app and the home screen widget -----------------------------


def android_colors(colors, prefix=""):
    """`colors` as Android color resources, each name after `prefix`."""
    out = [
        '<?xml version="1.0" encoding="utf-8"?>',
        f"<!-- {NOTE} -->",
        "<resources>",
    ]
    for name, value in colors.items():
        if name.startswith("$"):
            continue
        rgb, alpha = color(value)
        out.append(f'  <color name="{prefix}{name.replace("-", "_")}">#{round(alpha * 255):02x}{rgb:06x}</color>')
    out.append("</resources>")
    return "\n".join(out) + "\n"


def widget_colors(t, mode):
    """The home screen widget's colors, which follow the phone's light and dark.
    Prefixed, since they merge into the app's own resources."""
    dark = t["color"]["dark"]
    # The full set, so a key light mode leaves out still has a value.
    colors = dark if mode == "dark" else {k: t["color"]["light"].get(k, v) for k, v in dark.items()}
    return android_colors(colors, "arakun_widget_")


def main():
    check = "--check" in sys.argv[1:]
    tokens = json.loads(SOURCE.read_text())
    stale = []
    outputs = (
        (TS, typescript(tokens)),
        # A watch is always dark.
        (WEAR, android_colors(tokens["color"]["dark"])),
        (WIDGET / "values" / "tokens.xml", widget_colors(tokens, "light")),
        (WIDGET / "values-night" / "tokens.xml", widget_colors(tokens, "dark")),
    )
    for path, text in outputs:
        if check:
            if not path.exists() or path.read_text() != text:
                stale.append(path.relative_to(ROOT))
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
    if stale:
        for p in stale:
            print(f"{p} differs from design/tokens.json", file=sys.stderr)
        print("Run tools/design-tokens.py and commit the result.", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
