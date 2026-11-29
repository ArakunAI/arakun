# The artifact kit

An artifact is one HTML page. The kit is the script such a page loads:
`dist/kit.js`, one classic script that sets `globalThis.arakun`. It bundles
three.js and the Geist fonts, asks for nothing over the network, and never
calls back into Arakun, so a page works from any static host and when the kit
is inlined in it.

Today the kit has the shared parts (looks, fonts, the control bar, the host
hooks) and scenes. Diagrams, charts, documents and slides come later as more
modules beside `src/scene/`.

## Writing a scene

```html
<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Usage billing</title>
<meta name="description" content="Usage drops into the meter and the meter prints the invoice.">
<script src="/_kit/kit.js"></script>
<script type="module">
const { scene, slab, cylinder, plate, top, keyed } = arakun;
scene({ seconds: 3.6 }, ({ t, tau }) => {
  const n = [];
  n.push(slab([0, 0, 0], [220, 160, 8], 16));
  n.push(cylinder([60, 40, 8], 14, 20 + 10 * t).accent());
  return n;
});
</script>
```

Use `<script type="module">` for the page's own script (or wrap it in a
block). In a classic script `const { top } = arakun` is a syntax error,
because `window.top` already exists.

Real artifacts load the kit from `/_kit/kit.js`; the Artifacts tab serves it
there. `tools/serve.mjs` does the same for the examples.

`scene(options, frame)` fills the page. `frame({ t, tau })` runs every frame
and returns the shapes to draw (arrays in arrays are fine). `t` is the story,
0..1 over `seconds`; `tau` is seconds that never stop.

| option | |
|---|---|
| `seconds` | Loop length, default 4. |
| `steps`, `hold` | A guided scene: the bar gets a Guide mode that stops `hold` (default 0.85) into each of `steps` equal steps. |
| `look` | `"arakun"` (default) or `"paper"`. `?look=` in the URL and a saved choice win over it. |
| `style` | `"soft"`: bodies lit with gradients, walls that deepen, contact shadows, quieter outlines. |
| `render` | `"line"` (default) or `"lit"`. `?render=` in the URL wins. |

The vocabulary is the Rhai one of the Isometric tab
(`.claude/skills/arakun-iso/reference.md`), with the same names and argument
shapes: `top` `left` `right`, `slab` `cylinder` `tube` `tube_back`
`tube_front` `plate` `disc` `line` `ellipsoid` `sphere` `shadow` `text`
`label` `card` `camera`, the modifiers `.accent()` `.color(hex)` `.mid()`
`.dark()` `.fill(name)` `.ink(name)` `.side_ink(name)` `.dashed()` `.flow(f)`
`.fixed()` `.reveal(r)` `.alpha(a)` `.layer(n)` `.clip_above(z)`
`.clip(min, max)` `.yaw(deg)` `.orient(dir)` `.at(local)` `.decal(…)`
`.merge(id)`, and the helpers `keyed` `ease` `progress` `lerp` `clamp`
`at_screen` `along` `centered` `text_width`.

What real 3D changes:

- **Push order no longer matters for solids.** The depth buffer sorts them.
  Flat things on the same face (plates, discs, decals) still layer in push
  order, and text always draws on top.
- **`.layer(n)` does nothing.** It made a fading object fade as one picture.
  A fading solid now writes its depth before its color, so it never shows
  its own far side.
- **`tube_back` draws the whole tube** and a `tube_front` with the same
  numbers only passes on its outline. `tube` is the plain name.
- **Things must be where they look.** A scene that drew a wheel "in front"
  while it stood inside the floor now hides it. `examples/raccoon.html` has
  that: its wheels are in the floor slab.
- **`.side_ink("none")`** hides the side edges. In Rhai it fell back to `.ink`.
- **The camera orbits.** It rests at the old isometric view, where ported
  scenes look as before. Drag turns it, shift-drag or the right button pans,
  the wheel or a pinch zooms, and the bar has a reset. Text keeps its size.

## The bar, the looks, the hooks

The kit draws a slim bar at the bottom: play and pause, the timeline, Video
and Guide with the step buttons, the look, line or lit, camera reset, and an
export menu (PNG, SVG for the line rendering, WebM of one loop). Space plays
or pauses, ← and → move through the loop or the steps. `?chrome=0` hides it.
With `prefers-reduced-motion` a scene starts paused.

Looks are CSS variables on `:root`: `--ink` `--ground` `--accent` `--mute`,
and `--raised` `--line` `--faint` `--on-accent` for surfaces and rules.

A host reads four things, through the browser:

| | |
|---|---|
| `arakun.ready` | A promise: fonts loaded, first frame drawn. |
| `arakun.capture({ width, height, t, tau, look, render, orbit, zoom })` | A promise of a PNG `data:` URL without the bar. The same arguments give the same picture. With no `height` it is as tall as the scene needs; with no `orbit` it is the isometric view. `view: "current"` takes the camera as the viewer left it. |
| `arakun.errors` | Messages of what failed. A frame that throws shows a panel in the page and the loop goes on. |
| `arakun.kind`, `arakun.version` | `"scene"`, and the kit's version. |

`arakun.current` is the page's scene: `play()`, `pause()`, `seek(t)`,
`setRender(mode)`, `orbit(azimuth, elevation)`, `resetCamera()`, `svg()`.

## Working on the kit

```sh
npm ci
npm run build     # dist/kit.js
npm run check     # fails when dist/kit.js is not what the sources build to
npm test          # the pure parts, with node --test
npm run serve     # http://127.0.0.1:4173/ : the examples
```

`dist/kit.js` is committed: the app embeds it, so `cargo build` needs no
Node. The build is deterministic. It escapes `</script` so the file can be
inlined in a `<script>` element.

To look at the examples without a window, `tools/shoot.mjs` runs jobs in
headless Chromium (WebGL through SwiftShader) and writes PNGs; its header
says how. `tests/pages/broken.html` throws on purpose, to see the error panel.

| | |
|---|---|
| `src/looks.js` `palette.js` `fonts.js` `chrome.js` `host.js` `clock.js` `motion.js` | Shared by every artifact kind. None of them imports three.js or a scene. |
| `src/scene/shapes.js` | The vocabulary: plain values, no drawing. |
| `src/scene/prepare.js` `resolve.js` `outline.js` | A frame made ready: clips applied, each shape's ink lines for the view. |
| `src/scene/render.js` `geometry.js` | three.js: meshes from a cache, lines as one instanced draw, the two renderings. |
| `src/scene/overlay.js` `text.js` | Text, labels and cards, on a 2D canvas over the 3D one. |
| `src/scene/camera.js` | The isometric rest, orbit, zoom and pan, the scene's `camera()`. |
| `src/scene/svg.js` `export.js` | The vector export, PNG and WebM. |
| `src/scene/index.js` | `arakun.scene`: the loop and the glue. |

## What is not right yet

- **SVG** paints shapes back to front by their boxes. Shapes that pass
  through each other, or a ring of overlaps, can come out in the wrong
  order. It has no soft-style gradients or shadows, and its text names the
  Geist Mono font without embedding it.
- **Lit** fading solids cast a shadow only above half opacity, so a shadow
  appears part-way through a fade.
- **Geometry** that changes size every frame (a plate that grows, a rounded
  box that changes width) makes a new small mesh each frame. The cache
  frees the old ones; heights and positions cost nothing.
- **Clips** do not cut ellipsoids or decals, as in the old engine.

## Licenses

The kit's own code is AGPL-3.0-only, like the rest of the repository. The
bundle contains three.js (MIT) and Geist and Geist Mono (OFL-1.1,
`assets/fonts/Geist-OFL.txt`).
