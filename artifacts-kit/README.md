# The artifact kit

An artifact is one HTML page. The kit is the script such a page loads:
`dist/kit.js`, one classic script that sets `globalThis.arakun`. It bundles
three.js and the Geist fonts, asks for nothing over the network, and never
calls back into Arakun, so a page works from any static host and when the kit
is inlined in it.

The kit has the shared parts (looks, fonts, the control bar, the host
hooks), scenes, and the kinds that are ordinary pages: charts and
dashboards, documents and slides. Each kind is a folder beside `src/scene/`.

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
there. `tools/serve.mjs` does the same for the repository's own artifacts,
the pages in `../artifacts/`: the scenes that ship with Arakun and the ones
the website's illustrations are made from.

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

Every shape, modifier and helper is in
`.claude/skills/arakun-artifacts/reference.md`, and how to draw a good scene
in `scenes.md` beside it. `arakun artifact docs` prints both.

The scenes in `../artifacts/` were first written in Rhai for an engine that
painted shapes back to front, in push order. The kit keeps that vocabulary,
so a few things in them are there for history:

- **`.layer(n)` does nothing.** It made a fading object fade as one picture.
  A fading solid now writes its depth before its color, so it never shows
  its own far side.
- **`tube_back` draws the whole tube** and a `tube_front` with the same
  numbers only passes on its outline. `tube` is the plain name.
- **Things must be where they look.** A scene that drew a wheel "in front"
  while it stood inside the floor now hides it. `../artifacts/raccoon.html`
  has that: its wheels are in the floor slab.
- **Flat things still layer in push order.** Plates, discs, lines and decals
  never write depth: a filled plate covers the lines pushed before it on its
  face, and a solid's own outline shows over all of them.

## Charts, stats and dashboards

```html
<script src="/_kit/kit.js"></script>
<script type="module">
arakun.chart({
  type: "line",
  title: "Weekly active teams",
  labels: ["Jul 7", "Jul 14", "Jul 21", "Jul 28"],
  series: [
    { name: "Desktop", data: [1840, 1910, 1985, 2040] },
    { name: "Cloud", data: [420, 465, 520, 610] },
  ],
});
</script>
```

`chart(spec)` returns the chart's element. Without `mount` it goes into the
page: the first chart, stat or dashboard makes the page (a root, the bar
with the look and the export menu). The chart is SVG, follows the width of
what holds it, and is drawn in the look's CSS variables, so a look switch
recolors it without drawing it again.

| option | |
|---|---|
| `type` | `"bar"` (default), `"line"`, `"area"`, `"pie"`; `"donut"` is a pie with `donut: true`. |
| `labels` | The categories, one per value. |
| `series` | `[{ name, data: [...] }]`. A `null` value is a gap. `data: [...]` at the top is one series. |
| `series[i].emphasis`, `series[i].color` | The emphasized series takes the accent and the others turn gray. `color` is any CSS color. |
| `title`, `subtitle` | Drawn above the chart. A long title wraps to two lines. |
| `unit` | `"$"` leads the number, `"%"` follows it, a word (`"ms"`) follows after a space and is said once on the axis. `{ prefix, suffix }` for anything else. |
| `stacked` | Bars and areas on each other; negative values stack downward. |
| `horizontal` | Bars left to right, one row per label: the form for long labels. |
| `highlight` | A label, or its index: that bar or slice keeps the accent, the rest turn gray. |
| `values` | `false` hides the values on the marks; `true` shows them even when they are tight. Default: where they fit. |
| `legend` | Default: shown for two or more series. |
| `zero` | `false` lets a line chart's axis start near its lowest value. Bars and areas always start at zero. |
| `height`, `fill` | A height in pixels, or `fill: true` to take the height of what holds it. Default: from the width. |
| `zoom` | Draws everything this many times larger. Slides use 1.5. |
| `mount` | An element or a selector to put it in. `null`: nowhere, you place the returned element. |
| `span` | Columns it takes in a dashboard. |

What a chart does by itself: round axis ticks, thousands separators and
`12.5K` above 10,000, a legend, values on the marks where they fit, labels
that turn, shorten or skip when they are long or many, and a pie that folds
everything past its five largest parts into "Other". Pointing at it shows
the exact values of every series. Tab reaches the chart, the arrow keys
move between points (Home and End jump, Escape leaves), and each point has
a name like "Jul 21, Cloud: 520". A table of the numbers is in the page for
screen readers. A wrong spec (an unknown `type` or option, a value that is
not a number) shows an error panel where the chart would be, adds to
`arakun.errors`, and the rest of the page goes on.

The series colors come from the look: the accent first, then five more per
look (`--ak-s1` … `--ak-s6`), picked so that neighbors stay apart for
common color blindness. Lines also differ in dash and marker, so nothing
depends on hue alone. A seventh series is gray: use fewer, or several charts.

The element has `update(spec)`, `svg()` (the chart as an SVG document that
needs no style sheet) and `png({ width })` (a promise of a `data:` URL,
with the fonts in it).

```js
const { chart, stat, dashboard } = arakun;
dashboard({ title: "Product pulse", columns: 4 }, [
  stat({ label: "Active teams", value: 4170, delta: { value: 8.4, label: "vs August" }, spark: [3120, 3390, 3700, 4170] }),
  stat({ label: "Median first reply", value: 182, unit: "ms", delta: { value: -12, good: "down" } }),
  chart({ type: "bar", title: "Revenue by plan", unit: "$", labels: months, series: plans, stacked: true }),
]);
```

| `stat` option | |
|---|---|
| `label`, `value`, `unit` | The name, and a number (written short: `$312K`) or a text. |
| `delta` | A number is a percent change. `{ value, unit, label, good }`: `label` is what it compares with, `good: "down"` when falling is good. A text (`"+0.4 pts"`) is shown as written. Drawn as a triangle, a signed number and, for screen readers, the word. |
| `spark` | Numbers for a small line under the value. |
| `mount`, `span` | As for a chart. |

`dashboard(options, items)` lays the items out in a grid of `columns`
(default 4): a stat takes one column and a chart half of them, unless its
`span` says otherwise. Items are what `chart` and `stat` returned, or their
specs as plain objects. A narrow page gets two columns with the charts
across, a phone one. Options: `title`, `subtitle`, `columns`, `look`, `mount`.

## Documents

Write the Markdown in a `<script type="text/markdown">`. The browser does
not run it and you escape nothing. This is the form to use for anything
longer than a few lines:

```html
<script src="/_kit/kit.js"></script>
<script type="text/markdown" id="report">
# Cold start report

The app took **2.4 seconds** to open. Now it takes 0.9.

| Phase | Before | After |
|:--|--:|--:|
| Start browser | 1,240 ms | 0 ms |
</script>
<script type="module">
arakun.doc("#report", { toc: true });
</script>
```

One thing cannot appear inside that script: the text `</script`, in any
case, because the browser ends the element there. A document that must show
it keeps its Markdown in a JavaScript string instead (`"<\/script>"`).
Common indentation is removed, so the Markdown may be indented with the HTML.

`doc(markdown, options)` takes `"#id"` of such a script, the element, or
the Markdown itself. With no argument it takes the page's first
`<script type="text/markdown">`.

| option | |
|---|---|
| `toc` | A table of contents from the headings: beside the text on a wide page, above it on a narrow one. |
| `look` | `"arakun"` or `"paper"`, as for a scene. |
| `mount` | As for a chart. |

The Markdown is a CommonMark subset with GitHub's tables, task lists and
`~~strikethrough~~`: headings (`#` to `######`), paragraphs, `*emphasis*`,
`**strong**`, `` `code` ``, links (they open in a new tab), images, ordered,
unordered and nested lists, `- [x]` tasks, blockquotes, fenced code blocks,
and rules. Not there: reference links (`[text][ref]`), headings underlined
with `===` or `---`, footnotes and syntax highlighting.

**HTML in the Markdown is shown as text, never run.** The parser has no way
to pass markup on, and the page is built with `createElement` and text. A
link keeps its address only when it is `http:`, `https:`, `mailto:` or
relative; an image the same without `mailto:`, plus `data:image/…`. A link
to anything else keeps its words and loses the address.

Two fenced blocks are drawn by the kit:

````markdown
```chart
{ "type": "bar", "title": "Cold start by phase", "unit": "ms",
  "labels": ["Before", "After"], "series": [{ "data": [2410, 890] }] }
```

```chart
title: Where the time went
unit: ms
horizontal: true
Browser on first use: 1240
Sessions in background: 140
```
````

A `chart` block is the JSON of a chart spec, or lines of `label: value` for
a bar chart, with optional `title:`, `subtitle:`, `type:`, `unit:`,
`stacked:`, `horizontal:` and `donut:` lines. Bad JSON shows an error panel
in its place. A `mermaid` block is drawn by `arakun.diagram` when the kit
has it, and is shown as code otherwise.

Printing a document (the bar's export menu, or the browser's own Print)
gives a light page without the bar, whatever look is on screen: headings
stay with their text, and code, tables and charts are not cut in two.

## Slides

```html
<script type="text/markdown" id="deck">
# Q3 review

Growth, speed, and what comes next.

---

## The quarter in three lines

- Weekly active teams grew **49%**
- Cold start fell to **0.9** seconds
</script>
<script type="module">
arakun.slides("#deck");
</script>
```

`slides(markdown, options)` is the same Markdown, cut into slides at lines
that are exactly `---` (so a rule inside a slide is `***` or `___`). A
slide is a 1280 × 720 stage scaled to the window, with the page color
around it. A slide with only a `#` heading, or that and one paragraph, is a
title slide. A `chart` or `mermaid` block takes the room the text leaves.
Text that does not fit gets smaller, down to a limit. The only option is
`look`.

→, Page Down and Space go on; ←, Page Up and Shift+Space go back; Home and
End jump. A click or tap on the left or right third does the same, and so
does a swipe. `f` is full screen. The bar has the same buttons and says
"3 / 12". The address keeps the place (`#3`), so a reload or a shared link
opens on the same slide. Printing gives one slide per landscape page, light.

`slides()` returns `{ count, index, go(n), next(), prev() }`; `go(1)` is the
first slide.

## The bar, the looks, the hooks

The kit draws a slim bar at the bottom: play and pause, the timeline, Video
and Guide with the step buttons, the look, line or lit, camera reset, and an
export menu (PNG, SVG and animated SVG for the line rendering, WebM of one
loop). Space plays or pauses, ← and → move through the loop or the steps.
`?chrome=0` hides it. With `prefers-reduced-motion` a scene starts paused.

**Without WebGL** (no GPU, some virtual machines, a blocked driver) a scene
draws itself with the SVG export's paths on a 2D canvas instead of showing
an error: the line rendering, at up to 30 frames a second and fewer when a
frame takes long. The bar, the loop, Guide, the camera, `arakun.capture`
and the exports work the same; lit does not, and the Rendering button says
so in its tooltip. `?render=svg` asks for this drawing where WebGL works, to
test it; `SHOOT_WEBGL=0` runs `tools/shoot.mjs` in a browser without WebGL.
`arakun.current.drawing` is `"webgl"` or `"vector"`.

A chart, a dashboard or a document has the look and an export menu in its
bar (PNG, SVG of a single chart, Print); a deck has previous and next, the
slide number, the look, full screen and the export menu (PNG of the slide,
Print). With `prefers-reduced-motion` charts appear without their entrance
and slides change without a fade.

Looks are CSS variables on `:root`: `--ink` `--ground` `--accent` `--mute`,
and `--raised` `--line` `--faint` `--on-accent` for surfaces and rules.

A host reads four things, through the browser:

| | |
|---|---|
| `arakun.ready` | A promise: fonts loaded, first frame drawn. |
| `arakun.capture({ width, height, t, tau, look, render, orbit, zoom })` | A promise of a PNG `data:` URL without the bar. The same arguments give the same picture. With no `height` it is as tall as the scene needs; with no `orbit` it is the isometric view. `view: "current"` takes the camera as the viewer left it. |
| `arakun.errors` | Messages of what failed. A frame that throws shows a panel in the page and the loop goes on. |
| `arakun.kind`, `arakun.version` | `"scene"`, `"chart"`, `"dashboard"`, `"doc"` or `"slides"`, and the kit's version. |

For the page kinds `ready` means the fonts are loaded and everything is laid
out in them, and `capture` takes other arguments:

| | |
|---|---|
| chart, dashboard, doc | `capture({ width, height, look })`: the whole page without the bar. It is laid out at `width`, at most 1200 CSS pixels and then scaled up, so a window of any size gives the same picture. `height` cuts it off. |
| slides | `capture({ width, slide, look })`: one slide, 16:9. `slide` counts from 1; the default is the one on screen. |

`arakun.current` is the page's scene: `play()`, `pause()`, `seek(t)`,
`setRender(mode)`, `orbit(azimuth, elevation)`, `resetCamera()`, `svg()`,
`animatedSvg(options)` and `drawing`.

## The animated SVG

`arakun.current.animatedSvg({ fps, width, look, ground, tolerance })`, or
Animated SVG in the export menu, gives one loop of the line rendering as ONE
SVG document for a web page, from the isometric view. Every path is written
once and only what changes carries an `<animate>` (SMIL, `calcMode="linear"`
with `keyTimes`), so the browser tweens it at the screen's own rate and the
loop has no seam. This is where the website's animated illustrations come
from: open the scene, export, and commit the file there.

| option | |
|---|---|
| `fps` | Samples of the loop per second, default 30. At each sample the picture is exactly the scene's. Between two it is their tween, except where a thing appears, leaves or changes its outline: that is a cut at the sample. |
| `width` | Pixels across, default 1000. The height is what the scene needs. The file scales: it has a `viewBox`. |
| `look` | `"arakun"` or `"paper"`, default the one on screen: the colors the file falls back to. |
| `ground` | `true` paints the page color behind the drawing. Default: transparent. |
| `tolerance` | Pixels a tween may stray from a sample before the sample is kept, default 0.05. |

The colors are classes over four CSS variables, the ones the old engine's
SVGs used, so a page restyles the file without touching its paths:
`--iso-ink`, `--iso-ground`, `--iso-accent`, and `--iso-dark` (0 or 1: which
set of tone shares to mix with). A scene's own `.color()` stays as written.

A loop of a few seconds comes to a few hundred kilobytes. A scene whose
`camera()` moves animates every path for the whole loop: the guided tour in
`../artifacts/ec2.html` is 19 MB. Use WebM for those.

## Working on the kit

```sh
npm ci
npm run build     # dist/kit.js
npm run check     # fails when dist/kit.js is not what the sources build to
npm test          # the pure parts, with node --test
npm run serve     # http://127.0.0.1:4173/ : the pages of ../artifacts
```

`dist/kit.js` is committed: the app embeds it, so `cargo build` needs no
Node. The build is deterministic. It escapes `</script` so the file can be
inlined in a `<script>` element.

To look at the artifacts without a window, `tools/shoot.mjs` runs jobs in
headless Chromium (WebGL through SwiftShader) and writes PNGs; its header
says how. `tests/pages/broken.html` throws on purpose, to see the error panel.
`tests/pages/charts.html` has the charts that are hard to draw (no data, one
point, negatives, sixty categories, two wrong specs) and
`tests/pages/hostile.html` is Markdown that tries to run script.

| | |
|---|---|
| `src/looks.js` `palette.js` `fonts.js` `chrome.js` `host.js` `clock.js` `motion.js` | Shared by every artifact kind. None of them imports three.js or a scene. |
| `src/dom.js` `page.js` `raster.js` | Shared by the page kinds: element helpers and the inline error panel, the page with its bar and capture, and pictures (an SVG into a PNG, a piece of the page through `foreignObject`). No three.js. |
| `src/chart/scale.js` `layout.js` `model.js` `colors.js` | Pure: ticks and number formats, label fitting and outlines, the spec made regular, the series colors. |
| `src/chart/draw.js` `index.js` `tiles.js` | The SVG of each chart type; `arakun.chart` with its tooltip, keys and table; `arakun.stat` and `arakun.dashboard`. |
| `src/doc/markdown.js` `blocks.js` | Pure: the Markdown parser with its address check, `chart` blocks and the split into slides. |
| `src/doc/render.js` `index.js` | The tree as DOM, and `arakun.doc`. |
| `src/slides/index.js` | `arakun.slides`: the stage, the keys, the address, print and capture. |
| `src/scene/shapes.js` | The vocabulary: plain values, no drawing. |
| `src/scene/prepare.js` `resolve.js` `outline.js` | A frame made ready: clips applied, each shape's ink lines for the view. |
| `src/scene/render.js` `geometry.js` | three.js: meshes from a cache, lines as one instanced draw, the two renderings. |
| `src/scene/overlay.js` `text.js` | Text, labels and cards, on a 2D canvas over the 3D one. |
| `src/scene/camera.js` | The isometric rest, orbit, zoom and pan, the scene's `camera()`. |
| `src/scene/svg.js` `animate.js` `export.js` | The vector paths (the SVG export and the drawing without WebGL), the animated SVG, PNG and WebM. |
| `src/scene/index.js` | `arakun.scene`: the loop and the glue. |

## What is not right yet

- **SVG, and the drawing without WebGL,** paint shapes back to front by
  their boxes. Shapes that pass through each other, or a ring of overlaps,
  can come out in the wrong order (the raccoon's bin shows its wheels). They
  have no soft-style gradients or shadows, and an SVG's text names the Geist
  Mono font without embedding it.
- **A solid's outline shows through a filled plate** that stands in front
  of it, because flat things write no depth. Put a thin slab there instead.
- **The animated SVG** follows a thing from sample to sample by how it is
  painted and where it is. Two things painted alike that swap places within
  one sample would be taken for each other; none of the scenes here do that.
- **Lit** fading solids cast a shadow only above half opacity, so a shadow
  appears part-way through a fade.
- **Geometry** that changes size every frame (a plate that grows, a rounded
  box that changes width) makes a new small mesh each frame. The cache
  frees the old ones; heights and positions cost nothing.
- **Clips** do not cut ellipsoids or decals, as in the old engine.
- **A chart's SVG export** names the Geist fonts without embedding them, so
  it is drawn in a fallback font where Geist is not installed. The PNG has
  the fonts.
- **A picture in a document** that sits beside the page (`![](shot.png)`) is
  not written into the page by Export HTML: the address is made by the
  script, and Export only reads the HTML. Keep the picture beside the
  exported file, or give it as a `data:image/…` address.
- **Captures of the page kinds** go through an SVG `foreignObject`. That is
  reliable in Chromium, which is what the Artifacts tab is; other browsers
  may leave out pictures or refuse the canvas.
- **Bold** is Geist Medium and italic is slanted by the browser: the kit
  embeds two weights of Geist and no italic.

## Licenses

The kit's own code is AGPL-3.0-only, like the rest of the repository. The
bundle contains three.js (MIT) and Geist and Geist Mono (OFL-1.1,
`assets/fonts/Geist-OFL.txt`).
