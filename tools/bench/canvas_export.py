#!/usr/bin/env python3
"""Writes a synthetic saved canvas for the Canvas benchmarks.

    tools/bench/canvas_export.py OUT [--frames 300] [--seed 1]

OUT becomes a folder as `arakun canvas <folder>` reads it: `canvas.json`, one HTML file
per frame in `frames/` and the images they show in `assets/`. The frames are shaped
like the design proposals that make the largest real canvases (phone screens, desktop
pages, long landing pages, components and share cards, in about the proportions of a
297-frame one): flex and grid sections, web text, gradients, shadows, inline SVG and
photos. The same seed writes the same files.
"""

import argparse
import json
import random
import struct
import zlib
from pathlib import Path

# (kind, width, height, share of the frames)
KINDS = [
    ("phone", 390, 844, 0.40),
    ("desktop", 1440, 900, 0.25),
    ("landing", 1440, 3200, 0.12),
    ("component", 360, 120, 0.13),
    ("card", 1200, 630, 0.10),
]
COLUMNS = 20
GAP = 160
PHOTOS = 6
PALETTES = [
    ("#16181D", "#F2EFE9", "#C8693A"),
    ("#0B0F0D", "#E8F1EC", "#2F9E6B"),
    ("#1B1530", "#F4F0FF", "#7B5CFF"),
    ("#201A14", "#FBF6EE", "#E0A526"),
]
WORDS = [
    "casa", "departamento", "recámaras", "jardín", "terraza", "luz", "vista", "ciudad", "barrio",
    "precio", "cita", "visita", "asesor", "propuesta", "plano", "metros", "cocina", "estudio",
    "escuela", "parque", "renta", "venta", "crédito", "agenda", "ficha", "zona", "amenidades",
    "seguridad", "estacionamiento", "alberca", "nuevo",
]  # fmt: skip

ICON = (
    '<svg width="{s}" height="{s}" viewBox="0 0 24 24" fill="none" stroke="currentColor" '
    'stroke-width="2"><path d="M3 11l9-8 9 8v9a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z"/></svg>'
)


def png(path, w, h, rnd):
    """A photo-like PNG: soft gradients with grain, so it compresses as poorly as one."""
    base = [rnd.randrange(40, 200) for _ in range(3)]
    rows = bytearray()
    for y in range(h):
        rows.append(0)
        for x in range(w):
            g = rnd.randrange(-12, 13)
            rows += bytes(
                max(0, min(255, base[c] + (x * (c + 1) * 60) // w - (y * 40) // h + g)) for c in range(3)
            )

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(rows), 6))
        + chunk(b"IEND", b"")
    )


def text(rnd, n):
    return " ".join(rnd.choice(WORDS) for _ in range(n)).capitalize()


def head(pal):
    ink, paper, accent = pal
    return f"""<!doctype html>
<html><head><style>
:root{{--ink:{ink};--paper:{paper};--accent:{accent}}}
*{{box-sizing:border-box}}
body{{margin:0;font-family:Inter,system-ui,sans-serif;color:var(--ink);background:var(--paper)}}
h1{{font-size:44px;line-height:1.05;letter-spacing:-0.02em;margin:0}}
h2{{font-size:26px;margin:0 0 8px}}
p{{font-size:15px;line-height:1.5;margin:0;opacity:.8}}
.row{{display:flex;gap:16px;align-items:center}}
.btn{{display:inline-flex;align-items:center;gap:8px;padding:12px 20px;border-radius:999px;
background:var(--accent);color:#fff;font-weight:600;box-shadow:0 6px 18px rgba(0,0,0,.18)}}
.card{{background:#fff;border-radius:16px;padding:20px;box-shadow:0 1px 2px rgba(0,0,0,.08),0 8px 24px rgba(0,0,0,.06)}}
.photo{{width:100%;height:100%;object-fit:cover;border-radius:12px;display:block}}
.tag{{font-size:12px;padding:4px 10px;border-radius:6px;border:1px solid rgba(0,0,0,.15)}}
.hero{{background:linear-gradient(135deg,var(--accent),var(--ink));color:#fff}}
</style></head><body>"""


def cards(rnd, n, cols, photo_h):
    items = []
    for _ in range(n):
        photo = rnd.randrange(PHOTOS)
        items.append(
            f'<div class="card"><div style="height:{photo_h}px"><img class="photo" '
            f'src="../assets/photo{photo}.png"></div><div style="padding-top:12px">'
            f"<h2>{text(rnd, 3)}</h2><p>{text(rnd, 14)}</p>"
            f'<div class="row" style="margin-top:12px"><span class="tag">{text(rnd, 1)}</span>'
            f'<span class="tag">{rnd.randrange(60, 400)} m²</span></div></div></div>'
        )
    return (
        f'<div style="display:grid;grid-template-columns:repeat({cols},1fr);gap:20px">'
        + "".join(items)
        + "</div>"
    )


def nav(rnd):
    links = "".join(f"<span>{text(rnd, 1)}</span>" for _ in range(5))
    return (
        f'<div class="row" style="justify-content:space-between;padding:20px 48px">'
        f'<div class="row" style="gap:8px">{ICON.format(s=24)}<b>{text(rnd, 1)}</b></div>'
        f'<div class="row" style="gap:28px">{links}</div><span class="btn">{text(rnd, 2)}</span></div>'
    )


def frame_html(kind, rnd, pal):
    out = [head(pal)]
    if kind == "phone":
        out.append(
            f'<div style="padding:56px 20px 24px"><div class="row" style="justify-content:space-between">'
            f'{ICON.format(s=22)}<span class="tag">{text(rnd, 1)}</span></div>'
            f'<h1 style="font-size:32px;margin-top:24px">{text(rnd, 5)}</h1>'
            f'<p style="margin-top:12px">{text(rnd, 22)}</p></div>'
            f'<div style="padding:0 20px">{cards(rnd, 2, 1, 160)}</div>'
            f'<div class="row" style="position:absolute;left:0;right:0;bottom:0;height:72px;'
            f'justify-content:space-around;background:#fff;box-shadow:0 -1px 0 rgba(0,0,0,.08)">'
            + ICON.format(s=22) * 4
            + "</div>"
        )
    elif kind in ("desktop", "landing"):
        out.append(nav(rnd))
        out.append(
            f'<div class="hero" style="display:grid;grid-template-columns:1.1fr 1fr;gap:48px;padding:72px 48px">'
            f"<div><h1>{text(rnd, 7)}</h1><p style=\"margin:20px 0 28px;color:#fff\">{text(rnd, 30)}</p>"
            f'<span class="btn">{text(rnd, 2)}</span></div>'
            f'<div style="height:420px"><img class="photo" src="../assets/photo{rnd.randrange(PHOTOS)}.png"></div></div>'
        )
        sections = 1 if kind == "desktop" else 5
        for _ in range(sections):
            out.append(
                f'<div style="padding:56px 48px"><h2 style="font-size:32px">{text(rnd, 4)}</h2>'
                f'<p style="max-width:640px;margin-bottom:28px">{text(rnd, 40)}</p>'
                f"{cards(rnd, 3, 3, 200)}</div>"
            )
        if kind == "landing":
            out.append(
                '<div style="padding:48px;background:var(--ink);color:var(--paper)">'
                '<div style="display:grid;grid-template-columns:repeat(4,1fr);gap:24px">'
                + "".join(f"<div><b>{text(rnd, 2)}</b><p>{text(rnd, 18)}</p></div>" for _ in range(4))
                + "</div></div>"
            )
    elif kind == "component":
        out.append(
            f'<div class="card row" style="margin:16px;justify-content:space-between">'
            f'<div class="row" style="gap:12px">{ICON.format(s=28)}<div><b>{text(rnd, 3)}</b>'
            f"<p>{text(rnd, 6)}</p></div></div><span class=\"btn\">{text(rnd, 1)}</span></div>"
        )
    else:  # card
        out.append(
            f'<div class="hero" style="height:630px;display:grid;grid-template-columns:1fr 1fr">'
            f'<div style="padding:64px;display:flex;flex-direction:column;justify-content:space-between">'
            f'<div class="row" style="gap:8px">{ICON.format(s=32)}<b>{text(rnd, 1)}</b></div>'
            f"<h1>{text(rnd, 6)}</h1><p style=\"color:#fff\">{text(rnd, 12)}</p></div>"
            f'<img class="photo" style="border-radius:0" src="../assets/photo{rnd.randrange(PHOTOS)}.png"></div>'
        )
    out.append("</body></html>\n")
    return "".join(out)


def kinds_for(n):
    """The frame kinds, `n` in all, in KINDS' proportions."""
    out = []
    for kind, w, h, share in KINDS:
        out += [(kind, w, h)] * round(n * share)
    while len(out) < n:
        out.append(KINDS[0][:3])
    return out[:n]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("out")
    p.add_argument("--frames", type=int, default=300)
    p.add_argument("--seed", type=int, default=1)
    args = p.parse_args()
    write(Path(args.out), args.frames, args.seed)


def write(out, n, seed=1):
    """Writes the canvas to `out` and returns the path of its `canvas.json`."""
    rnd = random.Random(seed)
    (out / "frames").mkdir(parents=True, exist_ok=True)
    (out / "assets").mkdir(exist_ok=True)
    for i in range(PHOTOS):
        photo = out / "assets" / f"photo{i}.png"
        if not photo.exists():
            png(photo, 800, 540, random.Random(seed * 100 + i))
    kinds = kinds_for(n)
    rnd.shuffle(kinds)
    frames = []
    x = y = row_h = 0
    for i, (kind, w, h) in enumerate(kinds):
        if i and i % COLUMNS == 0:
            x, y, row_h = 0, y + row_h + GAP, 0
        fid = f"bench{i:04d}"
        html = frame_html(kind, rnd, PALETTES[i % len(PALETTES)])
        (out / "frames" / f"{fid}.html").write_text(html)
        frames.append(
            {
                "id": fid,
                "name": f"{kind} {i + 1}",
                "x": x,
                "y": y,
                "width": w,
                "height": h,
                "html_path": f"frames/{fid}.html",
            }
        )
        x += w + GAP
        row_h = max(row_h, h)
    canvas = {"name": f"Bench · {n} frames", "frames": frames}
    path = out / "canvas.json"
    path.write_text(json.dumps(canvas, indent=1))
    return path


if __name__ == "__main__":
    main()
