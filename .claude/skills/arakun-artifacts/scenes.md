# Scenes: animated illustrations

A scene is an artifact that calls `arakun.scene`: an animated illustration
in Arakun's line-iso style (thin ink outlines, three-tone faces, one accent)
drawn in real 3D. It rests at the isometric view and the reader can turn it.
Use one when the user asks for an isometric illustration, an animated product
diagram, a hero or feature illustration "like illos", or something to look
at from all sides.

Read `reference.md` (next to this file, also printed by `arakun artifact
docs`) for every function before writing. Complete scenes ship with Arakun;
copy their structure:

- `arakun artifact example billing`: a coin meter, one loop.
- `arakun artifact example cpu`: a circuit board in the paper look.
- `arakun artifact example ec2`: a guided tour with captions, drawn-on
  labels and a camera that moves in.
- `arakun artifact example raccoon`: organic bodies, decals, the soft style.
- `arakun artifact example orrery`: tilted rings, made to be turned.

## How to work

1. **Pin down the story first.** One sentence of what the picture explains,
   then the loop as 2–4 beats ("the spreader lifts → work runs in on the bus →
   cores light in turn → all settles"). Each beat is a window of `t`. If the
   user gave no story, propose one and the beats before drawing.
2. **Lay it out in world units on paper.** x runs down-right, y down-left, z
   up. Pick the hero (the one big object) and place it near the middle; the
   supporting parts around it, never crowding it. Write the coordinates of the
   big blocks as constants at the top.
3. **Write the static scene**, still (`t` unused), and look at it (below).
   Fix composition before any motion: balance, empty areas, overlaps, things
   standing inside other things.
4. **Add motion** beat by beat with `keyed`. Look at the loop at eight or
   more moments, and at `t` 0 and 1: they must be the same picture.
5. **Review against the checklist below**, fix, look again. Repeat until a
   frame could sit next to an illos.dev illustration. Expect 3–6 rounds; say
   what you changed each round.
6. Tell the user the scene is in the Artifacts tab (it is already there if
   the tab is open on this project) and that its export menu saves a PNG, an
   SVG, an animated SVG or a WebM.

## Looking at a scene

In the running Arakun, with the project open:

```sh
arakun artifact check artifacts/<name>.html                     # must print ok
arakun page open "$(arakun artifact url artifacts/<name>.html)"
arakun page eval "arakun.current.seek(0.4)"                     # hold the story at t
arakun page screenshot                                          # prints the PNG's path; read it
arakun page eval "arakun.errors"                                # must be empty
arakun page console
```

`seek(t)` holds the story at `t`; step through the loop with it and take a
screenshot at each beat. Add `?look=paper` or `?look=arakun` to the address
to see the other look, and `?chrome=0` to hide the bar. Turn the camera with
`arakun page eval "arakun.current.orbit(120, 30)"` and look from two or
three other sides: nothing may float, stand inside something else or be
missing its back. `arakun.current.resetCamera()` goes back.

In a guided scene the stop of step `k` (from 0) is at `(k + hold) / steps`.
`seek` holds the story and the ambient clock both. To see what a stop does
while it waits, let the Guide mode stop there (the Guide button in the bar,
then →) and take two screenshots a few seconds apart: they must differ.

## The style

- **Line**: every solid gets a full-ink outline (`ink("edge")`, the default)
  on its silhouette and top. Details (insets, traces, ticks, pin rows) use
  `ink("mute")`. Never use thick or colored outlines on neutral parts.
- **Volume** comes from three flat tones (top, left wall, right wall) and
  nothing else: no gradients, shadows or glows. The reader can switch to the
  lit rendering; draw for the line one.
- **Accent**: one color, used for what *moves or matters* in the story (the
  coins, the lit cores, the LED). Keep it under ~10% of the picture. Lit
  parts: `.accent()` fill with `ink("accent")`; secondary accent lines
  `accent_mute`.
- **Living things are organic**: build creatures from merged ellipsoids
  with decals (see `reference.md`), never from boxes. Boxes and cylinders
  are for machines and buildings.
- **Radii**: big bodies 10–16, mid parts 4–8, small parts 0.6–3. Sharp boxes
  (`r` 0) only for sheets of paper, pins and fingers.
- **Detail density** sells it: repeat small honest parts (pin rows, dot
  grids, resistors, ticks, screws) with loops. Detail goes on surfaces the
  eye travels across, not on the hero's top.
- **Text** is rare in a loop: one or two `label` callouts in caps, outside
  the object, leader lines level. Never put text on a surface. When the user
  wants it *explained*, make a guided tour instead (see `reference.md`):
  captions per step on a `card`, labels that draw from the words to the
  thing, everything off-topic dimmed, and a `camera` that moves in on what
  each step is about.
- **Style**: the default is flat line-iso (docs, diagrams). When the user
  wants it to look 3D or "like a game", use `style: "soft"` with real colors
  (`.color()`), contact shadows under everything that stands, and props that
  tell the place's story (`arakun artifact example raccoon`).
- **Look**: `paper` (white, ink #2a2a2a, teal) for docs and marketing;
  `arakun` (night blue, amber) to match the app; or `midnight`, `forest`,
  `blueprint`, `contrast`, `sand`, `mono`. For a brand's colors pass
  `look: { ink, ground, accent }`. Set it in `scene()`; the reader can still
  pick another in the Look menu.
- **It is a real object.** The reader turns it. Give things a back, stand
  them on what holds them, and never fake depth by drawing one thing over
  another: the depth buffer shows where each thing really is.

## Motion

- Loops of 3–6 s. End every motion where it began: the frame at `t` 1 equals
  `t` 0.
- Easing: `"out"` (strong ease-out) for things arriving and lifting,
  `"in_out"` for travel and settling. Nothing linear except fades.
- Stagger repeated things (coins, cores, packets) by a fixed step; let the
  last ones take a little less (a smaller bounce, a shorter fade).
- Things that fade use `.alpha(a)` on each of their parts with the same `a`.
- Things that sink into or rise out of something: `clip_above(z)` at the
  surface. A `tube` hides what is in it behind its near wall by itself.
- Hold still moments: give each beat room (≥ 0.1 of the loop) before the next.

## Idle motion: nothing ever stands still

A guided stop (or any quiet moment) must keep moving, on `tau`. Blinking
lights alone are not motion. What motion designers use, from most to least
visible, and how to do it here:

- **The subject breathes**: the thing the step is about floats 1.5–2.5
  units up and down (`0.5 - 0.5 * Math.cos(tau / 3 * 2 * Math.PI)`), or
  opens like an exploded view (layers spread a few units and close).
- **Flows show direction**: cables and borders get `.flow(tau * 2)` so their
  dashes travel the way data goes; particles ride paths with `along`.
- **Mechanisms turn**: fans, disks, wheels rotate (lines from a center at
  angle `tau / period * 2π`, on the face they sit on).
- **Gauges live**: memory, levels and bars fill and drain, each on its own
  rhythm.
- **The camera drifts**: zoom ±1.5% over 9 s and a 2-unit sway over 13.5 s,
  so even a still frame is never a photograph.
- **Lights** come last, as seasoning.

Rules: give the biggest motion to the step's subject and keep the rest
small; give each motion its own period (3, 4.5, 5.4, 9 s...) so they never
beat together, all dividing `seconds` so the video loops; smooth (cos/sin)
curves, no snaps.

## Review checklist

Look at the loop at eight or more moments, and one large frame for each beat:

- [ ] Nothing stands inside something else, floats, or hides under a floor:
      turn the camera and look from the back.
- [ ] Flat things on one face are pushed in the order they lie: what covers
      comes after what it covers.
- [ ] No ghosts: parts that sank or left are gone, not peeking through walls.
- [ ] Nothing pops: things appear by fade, rise or slide, never by a cut.
- [ ] Tiny shapes do not degenerate (a bar thinner than 2·r becomes a dot;
      hide it below that).
- [ ] The accent is only on the story; the rest is ink and tones.
- [ ] The hero reads at thumbnail size.
- [ ] Labels sit off the object, text does not cross lines.
- [ ] Text never fades over text: a caption is gone before the next one
      comes in (crossfaded text turns to mush at the halfway frame). Check
      the frames right at each step change.
- [ ] Marks meant for the viewer (✕, ✓, numbers) are `text` facing the
      camera; a cross drawn in a world plane flattens into two dashes.
- [ ] Nothing important hides behind something that lines up with it on
      screen: in isometric a far object and a near one can share the same
      vertical. Move the far one, or stop it somewhere visible.
- [ ] Parts on a top keep a margin from its rounded corners, and rows of
      details sit centered on what holds them: place them with `centered()`,
      never with hand-picked offsets, and check equal margins on both sides.
- [ ] A guided scene (`steps`): look at each stop (`t = (k + hold) / steps`)
      and check each is a good still on its own: the step's point visible,
      caption and labels up, nothing frozen half-way. And no stop is dead:
      what the step is about keeps moving on `tau` (it repeats its little
      cycle, breathes or flows) so the reader sees what changes.
- [ ] With a camera: every label reads whole in every step (none cut at
      the frame, none sitting on the drawing), and the caption card is never
      crossed by the scene's lines.
- [ ] The frames at `t` 0 and `t` 1 are the same picture.
- [ ] `arakun.errors` is empty and the page plays smoothly: keep a frame to
      a few hundred shapes.
