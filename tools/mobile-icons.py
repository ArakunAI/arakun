#!/usr/bin/env python3
"""Write assets/icons/*.svg into the Expo app's icon table.

    tools/mobile-icons.py           write mobile/src/ui/icon-data.ts
    tools/mobile-icons.py --check   fail if it differs from what this would write

Each icon keeps its drawing as the designer made it. Black becomes
currentColor, so an icon takes the color around it; inside a mask black and
white stay, since there they mean "hide" and "show", not colors.
"""

import json
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "assets" / "icons"
OUT = ROOT / "mobile" / "src" / "ui" / "icon-data.ts"

NS = "{http://www.w3.org/2000/svg}"
# What src/ui/Icon.tsx can draw. A new icon with anything else fails here,
# not on a phone.
TAGS = {"path", "circle", "rect", "ellipse", "defs", "mask"}
ATTRS = {
    "d", "cx", "cy", "r", "rx", "ry", "x", "y", "width", "height", "transform", "id", "mask",
    "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-dasharray",
    "fill-rule", "clip-rule", "maskUnits",
}
PAINT = {"#000": "currentColor", "#000000": "currentColor", "none": "none"}
# In a mask, white shows what it covers and black hides it.
MASK_PAINT = {"#000": "black", "#000000": "black", "#fff": "white", "#ffffff": "white", "none": "none"}


def camel(name):
    head, *rest = name.split("-")
    return head + "".join(p[:1].upper() + p[1:] for p in rest)


def fail(path, why):
    sys.exit(f"{path.relative_to(ROOT)}: {why}")


def node(path, el, in_mask=False):
    tag = el.tag.removeprefix(NS)
    in_mask = in_mask or tag == "mask"
    paint = MASK_PAINT if in_mask else PAINT
    if tag not in TAGS:
        fail(path, f"<{tag}> is not drawn by src/ui/Icon.tsx; add it there and here")
    attrs = {}
    for key, value in el.attrib.items():
        if key not in ATTRS:
            fail(path, f"{key}= on <{tag}> is not drawn by src/ui/Icon.tsx")
        if key in ("fill", "stroke"):
            if value.lower() not in paint:
                fail(path, f"{key}={value!r}: icons are drawn in black (and white in a mask)")
            value = paint[value.lower()]
        attrs[camel(key)] = value
    kids = [node(path, k, in_mask) for k in el if k.tag.removeprefix(NS) != "title"]
    return [tag, attrs, kids] if kids else [tag, attrs]


def icon(path):
    root = ET.parse(path).getroot()
    box = root.get("viewBox", "")
    parts = box.split()
    if len(parts) != 4 or parts[:2] != ["0", "0"] or parts[2] != parts[3]:
        fail(path, f"viewBox {box!r} is not a square from 0 0")
    # An svg without fill="none" fills its shapes, as github.svg does.
    filled = root.get("fill", "black") != "none"
    body = [node(path, el) for el in root if el.tag.removeprefix(NS) != "title"]
    return {"box": int(float(parts[2])), "filled": filled, "body": body}


def typescript():
    out = [
        "// Generated from assets/icons by tools/mobile-icons.py; do not edit.",
        "// src/ui/Icon.tsx draws these; src/ui/icons.test.ts fails when this is stale.",
        "",
        "export type IconNode = [tag: string, attrs: Record<string, string>, kids?: IconNode[]];",
        "",
        "export interface IconData {",
        "  /** The side of the square viewBox. */",
        "  box: number;",
        "  /** Shapes are filled, not stroked, unless they say. */",
        "  filled: boolean;",
        "  body: IconNode[];",
        "}",
        "",
        "export const ICONS = {",
    ]
    for path in sorted(ICONS.glob("*.svg")):
        out.append(f"  {json.dumps(path.stem)}: {json.dumps(icon(path), separators=(',', ':'))},")
    out += ["} satisfies Record<string, IconData>;", "", "export type IconName = keyof typeof ICONS;", ""]
    return "\n".join(out)


def main():
    text = typescript()
    if "--check" in sys.argv[1:]:
        if not OUT.exists() or OUT.read_text() != text:
            print(f"{OUT.relative_to(ROOT)} differs from assets/icons", file=sys.stderr)
            print("Run tools/mobile-icons.py and commit the result.", file=sys.stderr)
            sys.exit(1)
    else:
        OUT.write_text(text)


if __name__ == "__main__":
    main()
