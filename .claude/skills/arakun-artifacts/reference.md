# Scene reference

Everything a scene is written with is on `arakun`, the global the kit sets.
Take what you use out of it at the top of the page's module script:

```html
<script src="/_kit/kit.js"></script>
<script type="module">
const { scene, slab, cylinder, plate, top, keyed } = arakun;

scene({ seconds: 4, look: "paper" }, ({ t, tau }) => {
  const n = [];
  n.push(slab([0, 0, 0], [120, 80, 8], 10));
  n.push(cylinder([60, 40, 8], 14, 20 + 10 * t).accent());
  return n;
});
</script>
```

`scene(options, frame)` fills the page; a page holds one scene. `frame` runs
every frame and returns the shapes to draw: an array, arrays in arrays are
flattened, `null` is skipped. It gets two clocks: `t` (0..1), the story,
which the Guide mode stops at each step; and `tau` (seconds), the ambient
clock, which never stops. Drive what must stay alive at a stop with `tau`
(flows, lights, pulses, a repeating cycle of what the step shows), and give
each `tau` cycle a period that divides `seconds`, so the video still loops
cleanly. A capture at `t` uses `tau = t * seconds` unless told otherwise.

The frame function is plain JavaScript. Keep it pure: the same `t` and `tau`
must give the same shapes, or captures and exports stop matching what plays.
No `Math.random()`, no `Date`, no state kept between frames. A frame that
throws shows a panel in the page with the message and the line, and the loop
goes on. An endless loop freezes the page: bound every `while`.

The page's title (`<title>`) is the scene's name and
`<meta name="description">` its one line; `scene()` takes neither.

## World

- x runs down-right on screen, y down-left, z up. 1 unit is 1 screen unit
  vertically before the scene is fitted to the stage.
- At rest the camera is the isometric view. Visible faces there: the top,
  the **left** wall (the face at the largest y, facing down-left) and the
  **right** wall (largest x, facing down-right). The reader can turn the
  camera, so the other walls exist too.
- **Depth is real.** Solids hide what is behind them, whatever order you
  push them in. A thing drawn inside another, or under a floor, does not
  show: put things where they look.
- **Flat things layer in push order.** Plates, discs, lines and decals on
  the same face draw in the order you push them: a filled plate covers the
  lines and fills pushed before it, and the lines pushed after it draw on
  it. A solid's own outline always shows over flat things on its faces.
  Text, labels and cards always draw on top of the 3D picture.

## Scene options

| option | |
|---|---|
| `seconds` | Loop length, default 4. |
| `look` | `"arakun"` (night blue, amber; the default), `"paper"` (white, near-black ink, teal), `"midnight"`, `"forest"`, `"blueprint"`, `"contrast"`, `"sand"` or `"mono"`; or the artifact's own colors, `{ ink, ground, accent }` (`"#rrggbb"`; `series` for five chart colors). `arakun.defineLook(name, colors)` adds a named one to the Look menu. `?look=` in the URL and the reader's saved choice win over it. |
| `style: "soft"` | The game-like finish: organic bodies (and their decals) lit with gradients and a sheen, walls darkening toward the ground, soft contact shadows (`shadow`), quieter outlines. Without it, the flat line-iso style. |
| `steps`, `hold` | A guided scene: the loop is `steps` equal steps, and the bar gets a **Guide** mode (beside Video) with ← → buttons and keys. → hurries through the rest of the step and plays the next one in full; ← starts the previous step over and plays it to its stop (never in reverse); each stop is `hold` (default 0.85) into its step. Time every step so its story has played and its caption and labels are up at the stop, and nothing important is caught mid-flight there. |
| `render` | `"line"` (default) or `"lit"`: shaded, with soft shadows. `?render=` in the URL wins; the reader switches in the bar. |

## Solids

| call | |
|---|---|
| `slab(min, size)` / `slab(min, size, r)` | Box from corner `min` `[x, y, z]` with `size` `[w, d, h]`; `r` rounds its vertical edges. |
| `cylinder(base, r, h)` | Upright cylinder standing on `base` (center of its bottom). |
| `tube(base, r, inner, h)` | Open-topped tube: rim, hollow, floor, walls. What stands in it shows through the opening and is hidden by the near wall. |
| `tube_back(…)` / `tube_front(…)` | Names from the old engine, kept so its scenes run: `tube_back` draws the whole tube, and a `tube_front` with the same numbers only passes on its outline. Write `tube`. |

## Organic bodies

For animals, people, plants, anything soft: ellipsoids, shaded by the light
(a lit tone and the crescent the light misses), with an exact outline.

| call | |
|---|---|
| `ellipsoid(c, [rx, ry, rz])` / `sphere(c, r)` | A body centered on `c`. Its own axes start as the world's: local +y is its front (it faces down-left on screen), +z its top. |
| `.yaw(deg)` | Turns it about the world's up axis through its center: a head looking around. |
| `.orient(dir)` | Tilts it so its own z axis runs along `dir`: limbs, a tilted ear. Build a limb from A to B as `ellipsoid(mid, [r, r, len / 2]).orient(B - A)` (subtract the points yourself: `[b[0] - a[0], …]`). |
| `body.at([x, y, z])` | The world point at that spot of the body in its own axes (1 = its radius): attach ears, a snout, arms there and they follow every turn. |
| `body.decal(dir, [lon0, lat0, lon1, lat1], r)` | A patch painted on the surface around local direction `dir`, in degrees of longitude and latitude, rounded `r` degrees: masks, eyes, stripes, a nose bridge. It turns with the body and stops at its outline. |
| `.merge(id)` | Shapes pushed with the same id draw as one body: a single outer outline, no seams where head, cheeks and snout meet. |
| `.color("#rrggbb")` | A color of its own for solids, bodies, decals and plates; its lit, mid and shaded tones are derived from it. Use a small palette of constants at the top. |
| `shadow(c, [rx, ry], alpha)` | A soft contact shadow on the ground under `c` (soft style only; the lit rendering casts real ones): put one under everything that stands on something. |
| `.mid()` / `.dark()` | Gray and dark tones (fur, rubber) for bodies, solids and decals; decals are white by default. |

`arakun artifact example raccoon` is the full example: a merged head and
body, decals for the mask and eyes, a tail as a chain of merged balls, arms
made with `orient`, and a head that turns with `yaw`.

## Flat things on a face

Faces: `top(z)` (a = x, b = y), `left(y)` (a = x, b = z), `right(x)` (a = y, b = z).

| call | |
|---|---|
| `plate(face, [a0, b0, a1, b1])` / `plate(face, rect, r)` | Rounded rectangle; outline only unless filled. |
| `disc(face, [a, b], r)` | Circle; outline only unless filled. |
| `line([[x, y, z], …])` | Polyline in the world (traces, ticks, rails). Muted by default. |

## Text

Text faces the viewer and keeps its size when the camera zooms.

| call | |
|---|---|
| `label(from, length, "TEXT")` / `label(from, length, "TEXT", size)` | Callout: a dot at the world point `from`, a level leader `length` long, then the text (Geist Mono, size 9 default). A negative `length` puts the text on the left. |
| `.reveal(x)` | On a label: 0..1 of the leader drawn, growing from the text toward the thing; the dot lands at the end. Animate it after the text fades in so the eye follows the line. |
| `text(at, "TEXT", size)` / `text(at, "TEXT", size, align)` | Text vertically centered on `at`; `align` 0 left, 0.5 center, 1 right. |
| `text_width("TEXT", size)` | Width it sets at, for layout. |
| `at_screen(sx, sy)` | The ground point that shows at screen (sx, sy) in the resting view: place captions and legends by where they appear. |
| `card(at, [w, h], r)` | A rounded panel flat on the screen from its top-left `at` (use `at_screen`), in the page color with a muted edge: what captions sit on so the drawing can pass behind them. |

Capitals get letter spacing; text with lowercase sets tight. Geist Mono has
accents, `¡ ¿ ñ`, `● ○ • · —` and box blocks, but not `■ ◆ ▪`.

## Camera

| call | |
|---|---|
| `camera(focus, zoom)` | Where the frame looks. At zoom 1 the view is the scene's resting view (whatever the focus); closer than that, `focus` moves toward the middle (fully by 1.4×). The world scales; labels and text keep their size and ride on their point; labels shorten their leader, or turn to the other side, to stay in frame. Push one per frame; the last one wins. |
| `.fixed()` | Keeps a shape still on screen when the camera moves: captions, cards, legends. |

The resting view is the bounds of the world, captions and labels (at their
shortest) over the loop. Blend camera shots between steps with weights that
crossfade slower than the captions, and make the first and last shot zoom 1.

The reader has a camera too: drag turns it, shift-drag or the right button
pans, the wheel or a pinch zooms, and the bar has a reset. It stacks on the
scene's own `camera()`.

## Look (chain them: `slab(…).accent().alpha(a)`)

Every modifier returns a changed copy, so a shape can be pushed twice with
different looks.

| call | |
|---|---|
| `.accent()` | Accent tones (solids, plates) or solid accent (discs, text); outline turns accent. |
| `.dark()` | Dark tones with volume for solids (fur, rubber, a mask), and a dark fill for plates and discs. Works in both looks. |
| `.fill(name)` | `top` `left` `right` `recess` `accent_top` `accent_left` `accent_right` `ink` `mute` `accent`. Plates and discs only fill when given one (or `.accent()`). |
| `.ink(name)` | Outline: `edge` (full ink) `mute` `accent` `accent_mute` `none`. |
| `.side_ink(name)` | Outline of side and bottom edges only (a coin with a bright top and soft sides). `"none"` hides them. |
| `.dashed()` | Dashed outline. |
| `.flow(x)` | Dashed outline whose dashes have travelled `x` dash periods along the line: `.flow(tau * 2)` makes them run the way the line was drawn (negative runs back). |
| `.alpha(a)` | Opacity 0..1; 0 draws nothing. A fading solid fades as one picture and never shows its own far side. |
| `.layer(n)` | Does nothing; kept so scenes of the old engine run. It made a fading object fade as one picture, which `.alpha` now does alone. |
| `.clip_above(z)` / `.clip(min, max)` | Cut away what lies outside a world box: sinking, rising, sliding out of slots. Discs and text vanish whole; ellipsoids and decals are not cut. |

`sideInk` and `clipAbove` are the same as `side_ink` and `clip_above`.

## Motion

| call | |
|---|---|
| `keyed(t, [[t0, v0, "ease"], [t1, v1], …])` | Holds `v0` before `t0` and the last value after; between keys eases by the leaving key's easing (`"out"`, `"in_out"`, `"linear"` default). |
| `progress(t, a, b)` | 0 before `a`, 1 after `b`, linear between. |
| `ease(name, x)` | An easing at `x` (0..1). |
| `lerp(a, b, x)`, `clamp(x, lo, hi)` | |
| `centered(count, size, step, total)` | Where a row of `count` things `size` wide and `step` apart starts so it sits centered in `total`. Place every row of details with it. |
| `along(points, u)` | The point `u` (0..1) of the way along a polyline, by length: packets on traces, parcels on belts. |
| `Math.sin`, `Math.cos`, `Math.PI`, `%` | JavaScript's own. A pulse: `keyed((t * 4) % 1, …)`. Division is never whole-number division: write `Math.floor(i / 4)` for a row. |

The easings: `"out"` is `cubic-bezier(0.23, 1, 0.32, 1)`, `"in_out"` is
`cubic-bezier(0.77, 0, 0.175, 1)`.

## Patterns

**Something drops in and sinks.** A `tube`, and the object with
`clip_above(floor)`. Move it with `keyed` from above to its rest and later
below the floor.

**A sheet prints out of a slot.** A recess `plate` on the top for the slot,
then the sheet (`slab` with depth ~1.2, `r` 0) rising from `z = top - height`
to `z = top` with `clip_above(top)`. Lines on its face ride along.

**Lighting in turn.** A loop over the parts with `on = start + i * step`;
each gets `keyed(t, [[on, 0, "out"], [on + 0.05, 1], [off, 1, "in_out"], [off + 0.08, 0]])`
and draws an accent copy with that alpha.

**A guided tour.** Split the loop into steps (`k / STEPS`), give each a
caption block (`text(at_screen(…))`, faded by a crossfading weight per step)
and labels that `reveal` inside their step; dim what a step is not about with
`.alpha(…)`. The last step must fade into the first so the loop is seamless.
`arakun artifact example ec2` is the full example.

**Packets on a bus.** Define each trace as a point list, draw it with
`line(…).ink("mute")`, and draw a small accent slab at
`along(trace, ease("in_out", progress(t, a, b)))` while 0 < u < 1, fading at
both ends.

**Something painted over something.** A screen that opens over a window, a
badge over a row of lines: push the window's lines first, then a filled
plate on the same face, then what is drawn on it.

## The page around the scene

The kit draws a slim bar at the bottom: play and pause, the timeline, Video
and Guide with the step buttons, the look, line or lit, camera reset, and an
export menu (PNG, SVG and animated SVG of the line rendering, WebM of one
loop). Space plays or pauses, ← and → move through the loop or the steps.
`?chrome=0` hides the bar. With `prefers-reduced-motion` a scene starts
paused.

Where the browser gives no WebGL (no GPU, some virtual machines) the scene
draws itself as flat paths on a 2D canvas instead: the line rendering only,
at up to 30 frames a second, with everything else working. `?render=svg`
asks for that drawing, to see it. Shapes that pass through each other can
come out in the wrong order there, and the soft style loses its gradients
and shadows.

`scene()` returns the page's scene, also at `arakun.current`:

| call | |
|---|---|
| `play()`, `pause()`, `seek(t)` | `seek` puts the story at `t` and holds it. |
| `setRender("line" \| "lit")` | |
| `orbit(azimuth, elevation)`, `resetCamera()` | Degrees; the isometric view is 45 and about 35.26. |
| `svg()` | The frame on screen as an SVG document (line rendering). |
| `animatedSvg({ fps })` | One loop as one animated SVG, from the isometric view (line rendering): see the kit's README. |
| `drawing` | `"webgl"` or `"vector"`. |

A host reads `arakun.ready` (a promise: fonts loaded, first frame drawn),
`arakun.capture({ width, height, t, tau, look, render, orbit, zoom })` (a
promise of a PNG `data:` URL without the bar; the same arguments give the
same picture) and `arakun.errors` (messages of what failed).
