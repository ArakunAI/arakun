// SPDX-License-Identifier: AGPL-3.0-only
// The pure parts of the kit: no browser, no WebGL.

import assert from "node:assert/strict";
import { test } from "node:test";

import { Clock } from "../src/clock.js";
import { defineLook, isBuiltIn, LOOKS, makeLook, seriesFor, startLook, variables } from "../src/looks.js";
import { along, centered, clamp, ease, keyed, lerp, progress } from "../src/motion.js";
import { bodyTones, custom, fill, mix, parseHex, solidTones, stroke, toHex } from "../src/palette.js";
import { ISO, fit, lens, makeView, mapping, projRest, zoomAbout } from "../src/scene/camera.js";
import { outline, roundedRect, silhouette } from "../src/scene/outline.js";
import { fitLabel, textExtent } from "../src/scene/overlay.js";
import { extent, inkFor, prepare } from "../src/scene/prepare.js";
import { resolve } from "../src/scene/resolve.js";
import * as s from "../src/scene/shapes.js";
import { keys, merge, pair } from "../src/scene/animate.js";
import { paintersOrder } from "../src/scene/svg.js";

const close = (a, b, e = 1e-6) => assert.ok(Math.abs(a - b) < e, `${a} is not ${b}`);
const paper = { ink: parseHex("#2a2a2a"), ground: [1, 1, 1], accent: [0.114, 0.686, 0.612], dark: false };
const night = { ink: parseHex("#e6e8ef"), ground: parseHex("#10121c"), accent: parseHex("#ffb547"), dark: true };

test("a snapping clock lands on a step's stop at once", () => {
  const clock = new Clock({ seconds: 8, steps: 4, snap: true });
  clock.setMode("guide");
  clock.stepBy(1);
  clock.tick(0.016);
  assert.equal(clock.step, 2);
  close(clock.t, 1.85 / 4);
  clock.stepBy(-1);
  clock.tick(0.016);
  close(clock.t, 0.85 / 4);
  // Past the last step it wraps to the first.
  for (let i = 0; i < 4; i++) clock.stepBy(1);
  clock.tick(0.016);
  assert.equal(clock.step, 1);
  close(clock.t, 0.85 / 4);
});

// ---- motion ------------------------------------------------------------------------

test("keyed holds before the first key and after the last", () => {
  const keys = [[0.2, 5, "out"], [0.4, 10], [0.8, 0]];
  assert.equal(keyed(0, keys), 5);
  assert.equal(keyed(0.2, keys), 5);
  assert.equal(keyed(0.4, keys), 10);
  assert.equal(keyed(1, keys), 0);
  // Linear between keys that name no easing.
  close(keyed(0.6, keys), 5);
  assert.equal(keyed(0.5, []), 0);
});

test("keyed eases by the key it leaves", () => {
  const out = keyed(0.3, [[0, 0, "out"], [1, 1]]);
  close(out, ease("out", 0.3));
  assert.ok(out > 0.3, "an ease-out is ahead of linear");
});

test("easings match the CSS curves", () => {
  // Reference values from bisecting the curves to 1e-15, as the Rust tests.
  close(ease("out", 0.3), 0.84301, 1e-3);
  close(ease("in_out", 0.5), 0.59597, 1e-3);
  assert.equal(ease("linear", 2), 1);
  close(ease("out", 0), 0);
  close(ease("out", 1), 1);
  assert.throws(() => ease("bounce", 0.5), /no easing "bounce"/);
});

test("progress, lerp and clamp", () => {
  assert.equal(progress(0.1, 0.2, 0.4), 0);
  close(progress(0.3, 0.2, 0.4), 0.5);
  assert.equal(progress(0.9, 0.2, 0.4), 1);
  // A window of no length is a step.
  assert.equal(progress(0.5, 0.5, 0.5), 1);
  assert.equal(lerp(10, 20, 0.25), 12.5);
  assert.equal(clamp(5, 0, 1), 1);
});

test("along walks a polyline by length", () => {
  const p = along([[0, 0, 0], [10, 0, 0], [10, 10, 0]], 0.75);
  close(p[0], 10);
  close(p[1], 5);
  assert.deepEqual(along([[1, 2, 3]], 0.5), [1, 2, 3]);
  assert.deepEqual(along([[0, 0, 0], [4, 0, 0]], 7), [4, 0, 0]);
});

test("centered leaves equal margins", () => {
  const start = centered(4, 10, 26, 120);
  close(start, 120 - (start + 3 * 26 + 10));
});

// ---- palette -----------------------------------------------------------------------

test("tones are the ink or the accent mixed into the ground", () => {
  assert.equal(toHex(fill(paper, "top")), "#ffffff");
  assert.equal(toHex(fill(paper, "right")), toHex(mix(paper.ink, paper.ground, 0.09)));
  // The colors the Isometric tab drew, sampled from its PNGs. It mixed
  // the theme's unrounded colors, so a channel may be one step off.
  const near = (tone, palette, hex) => {
    const [got, want] = [fill(palette, tone), parseHex(hex)];
    for (let i = 0; i < 3; i++) close(got[i], want[i], 1.5 / 255);
  };
  near("top", night, "#252831");
  near("accent_top", night, "#574329");
  near("accent_top", paper, "#e8f7f5");
  near("right", paper, "#ececec");
  assert.throws(() => fill(paper, "nope"));
});

test("strokes mute by mixing, and settle back in the soft style", () => {
  assert.deepEqual(stroke(paper, "edge"), paper.ink);
  assert.deepEqual(stroke(paper, "accent_mute"), mix(paper.accent, paper.ground, 0.45));
  assert.deepEqual(stroke({ ...paper, soft: true }, "edge"), mix(paper.ink, paper.ground, 0.55));
});

test("a solid has three tones and a body two", () => {
  assert.equal(solidTones(paper, { accent: true }).length, 3);
  assert.deepEqual(solidTones(night, {})[0], fill(night, "top"));
  assert.deepEqual(bodyTones(paper, { dark: true }), [fill(paper, "dark_top"), fill(paper, "dark_right")]);
  const c = parseHex("#808080");
  assert.ok(custom(paper, c, 0)[0] > custom(paper, c, 2)[0], "the lit face is lighter than the shade");
  assert.ok(custom(night, c, 0)[0] < custom(paper, c, 0)[0], "a dark look sinks the color");
});

test("hex colors parse or fail loudly", () => {
  assert.deepEqual(parseHex("#ff0080").map((v) => Math.round(v * 255)), [255, 0, 128]);
  assert.throws(() => parseHex("red"), /not a color/);
  assert.throws(() => parseHex("#fff"), /not a color/);
});

// ---- looks -------------------------------------------------------------------------

test("the start look: the URL, then the saved one, then the artifact's, then arakun", () => {
  assert.equal(startLook({ search: "?look=paper", saved: "arakun", wanted: "arakun" }), "paper");
  assert.equal(startLook({ search: "", saved: "paper", wanted: "arakun" }), "paper");
  assert.equal(startLook({ search: "?look=neon", saved: null, wanted: "paper" }), "paper");
  assert.equal(startLook({}), "arakun");
});

test("a look is CSS variables", () => {
  const v = variables("paper");
  assert.equal(v["--ink"], "#2a2a2a");
  assert.equal(v["--ground"], "#ffffff");
  assert.equal(v["--accent"], "#1daf9c");
  assert.match(v["--mute"], /^#[0-9a-f]{6}$/);
  assert.equal(variables("arakun")["--ground"], "#10121c");
});

test("every built-in look is whole and has a name of its own", () => {
  const names = Object.keys(LOOKS).filter(isBuiltIn);
  assert.ok(names.length >= 8);
  assert.equal(new Set(names.map((n) => LOOKS[n].label)).size, names.length);
  for (const n of names) {
    const l = LOOKS[n];
    for (const key of ["ink", "ground", "accent"]) assert.match(l[key], /^#[0-9a-f]{6}$/, `${n}.${key}`);
    assert.equal(typeof l.dark, "boolean");
    assert.equal(new Set([l.accent, ...l.series]).size, 6, `${n} repeats a chart color`);
  }
});

test("a look made from colors: checked, lower case, dark from its ground", () => {
  const night = makeLook({ ink: "#EEEEEE", ground: "#202020", accent: "#ff8800" }, "Night");
  assert.deepEqual([night.ink, night.ground, night.dark, night.label], ["#eeeeee", "#202020", true, "Night"]);
  assert.equal(night.series.length, 5);
  assert.equal(makeLook({ ink: "#222222", ground: "#f0f0f0", accent: "#0055ff" }).dark, false);
  assert.equal(makeLook({ ink: "#222222", ground: "#f0f0f0", accent: "#0055ff", dark: true }).dark, true);
  assert.throws(() => makeLook({ ink: "#222222", ground: "#f0f0f0" }), /accent/);
  assert.throws(() => makeLook({ ink: "red", ground: "#f0f0f0", accent: "#000000" }), /not a color/);
  assert.throws(() => makeLook({ ink: "#000000", ground: "#ffffff", accent: "#000000", series: ["#ff0000"] }), /series/);
});

test("a custom look's chart colors leave out the one nearest its accent", () => {
  const pink = seriesFor("#ff5fa2", true);
  assert.equal(pink.length, 5);
  assert.ok(!pink.includes("#d55181"));
  assert.ok(!seriesFor("#2f6fd0", true).includes("#256abf"));
  assert.ok(!seriesFor("#f07030", false).includes("#eb6834"));
  assert.deepEqual(makeLook({ ink: "#f3e9ff", ground: "#2b1d3a", accent: "#ff5fa2" }).series, pink);
});

test("text on a custom accent is whichever of black and white reads better", () => {
  assert.equal(makeLook({ ink: "#000000", ground: "#ffffff", accent: "#ffee00" }).onAccent, "#151515");
  assert.equal(makeLook({ ink: "#000000", ground: "#ffffff", accent: "#1a237e" }).onAccent, "#ffffff");
  // The built-in looks keep theirs.
  assert.equal(variables("paper")["--on-accent"], "#ffffff");
  assert.equal(variables("arakun")["--on-accent"], "#151515");
});

test("a page can define looks, but not replace a built-in one", () => {
  assert.equal(defineLook("brand-blue", { ink: "#101820", ground: "#f5f8fc", accent: "#0b5fff" }), "brand-blue");
  assert.equal(LOOKS["brand-blue"].label, "Brand blue");
  assert.equal(variables("brand-blue")["--accent"], "#0b5fff");
  assert.equal(startLook({ search: "?look=brand-blue" }), "brand-blue");
  assert.throws(() => defineLook("paper", { ink: "#000000", ground: "#ffffff", accent: "#ff0000" }), /built-in/);
  assert.throws(() => defineLook("custom", { ink: "#000000", ground: "#ffffff", accent: "#ff0000" }), /reader/);
  assert.throws(() => defineLook("Not OK", { ink: "#000000", ground: "#ffffff", accent: "#ff0000" }), /name/);
  delete LOOKS["brand-blue"];
});

// ---- the clocks ----------------------------------------------------------------------

test("options take their defaults and limits", () => {
  const c = new Clock();
  assert.deepEqual([c.seconds, c.steps, c.hold], [4, 0, 0.85]);
  assert.equal(new Clock({ seconds: 0 }).seconds, 4);
  assert.equal(new Clock({ seconds: 0.01 }).seconds, 0.2);
  assert.equal(new Clock({ hold: 2 }).hold, 0.98);
});

test("video loops t and runs tau", () => {
  const c = new Clock({ seconds: 2 });
  c.tick(1);
  close(c.t, 0.5);
  c.tick(1.5);
  close(c.t, 0.25);
  close(c.tau, 2.5);
  c.toggle();
  c.tick(1);
  close(c.t, 0.25);
  close(c.tau, 2.5);
  assert.equal(c.moving, false);
});

test("the guide stops part-way into each step while tau runs on", () => {
  const c = new Clock({ seconds: 10, steps: 5, hold: 0.8 });
  c.setMode("guide");
  assert.equal(c.step, 1);
  for (let i = 0; i < 100; i++) c.tick(0.1);
  close(c.t, 0.16);
  close(c.tau, 10);
  // On: the rest of the step goes by fast, the next plays to its stop.
  c.stepBy(1);
  assert.equal(c.step, 2);
  c.tick(0.1);
  close(c.t, 0.16 + (0.1 / 10) * 4);
  for (let i = 0; i < 100; i++) c.tick(0.1);
  close(c.t, 0.36);
  // Back: the previous step starts over, never in reverse.
  c.stepBy(-1);
  c.tick(0);
  close(c.t, 0);
  for (let i = 0; i < 100; i++) c.tick(0.1);
  close(c.t, 0.16);
  // Back from the first step wraps to the last.
  c.stepBy(-1);
  assert.equal(c.step, 5);
  c.tick(0);
  close(c.t, 0.8);
});

test("a scene without steps has no guide", () => {
  const c = new Clock({ seconds: 2 });
  c.setMode("guide");
  assert.equal(c.mode, "video");
});

// ---- shapes ------------------------------------------------------------------------

test("modifiers return a changed copy", () => {
  const a = s.slab([0, 0, 0], [10, 10, 4], 2);
  const b = a.accent().alpha(0.5);
  assert.equal(a._alpha, 1);
  assert.equal(a._accent, false);
  assert.equal(b._alpha, 0.5);
  assert.equal(b._ink, "accent");
  assert.equal(s.plate(s.top(0), [0, 0, 1, 1]).accent()._ink, "mute", "a detail's outline stays muted");
  assert.equal(a.ink("none")._ink, null);
  assert.equal(a.flow(0.5)._dashed, true);
  assert.equal(a.alpha(7)._alpha, 1);
});

test("flat things are muted and unfilled until told", () => {
  const p = s.plate(s.left(4), [0, 0, 10, 10], 2);
  assert.equal(p._ink, "mute");
  assert.equal(p._fill, null);
  assert.equal(p.dark()._fill, "dark_top");
  assert.equal(p.fill("recess").dark()._fill, "recess");
  assert.deepEqual(p.color("#ff0000")._fill, { custom: [1, 0, 0] });
});

test("wrong arguments say what was expected", () => {
  assert.throws(() => s.slab([0, 0], [1, 1, 1]), /takes 3 numbers/);
  assert.throws(() => s.plate([0, 0, 1, 1]), /top\(z\), left\(y\) or right\(x\)/);
  assert.throws(() => s.slab([0, 0, 0], [1, 1, 1]).fill("pink"), /no fill "pink"/);
  assert.throws(() => s.slab([0, 0, 0], [1, 1, 1]).reveal(1), /reveal\(\) is for labels/);
  assert.throws(() => s.slab([0, 0, 0], [1, 1, 1]).yaw(10), /ellipsoids/);
  assert.throws(() => s.flatten([1]), /a scene returns shapes, not 1/);
});

test("nested arrays flatten and nothing is skipped silently but null", () => {
  const a = s.slab([0, 0, 0], [1, 1, 1]);
  assert.equal(s.flatten([a, [a, [a]], null, undefined]).length, 3);
});

test("a body's points follow its turns", () => {
  const head = s.ellipsoid([0, 0, 10], [4, 6, 2]);
  assert.deepEqual(head.at([0, 1, 0]), [0, 6, 10]);
  const turned = head.yaw(90).at([0, 1, 0]);
  close(turned[0], -6);
  close(turned[1], 0);
  const tilted = head.orient([1, 0, 0]).at([0, 0, 1]);
  close(tilted[0], 2);
  close(tilted[2], 10);
  assert.equal(head.decal([0, 1, 0], [-10, -10, 10, 10], 4).kind, "decal");
});

test("at_screen is the ground point that shows there at rest", () => {
  const p = s.at_screen(-200, -64);
  const [x, y] = projRest(p);
  close(x, -200);
  close(y, -64);
  assert.equal(p[2], 0);
});

test("text width needs no font: capitals are tracked, running text is not", () => {
  close(s.text_width("abc", 10), 18);
  close(s.text_width("ABC", 10), 18 + 2 * 1.2);
  assert.equal(s.text_width("", 10), 0);
});

// ---- clipping ------------------------------------------------------------------------

test("clips cut boxes and drop what is left of nothing", () => {
  const box = s.slab([0, 0, -5], [10, 10, 10], 2);
  const cut = resolve(box.clip_above(0));
  assert.deepEqual([cut.lo[2], cut.hi[2]], [0, 5]);
  assert.equal(resolve(box.clip_above(5)), null, "sunk exactly to the clip: nothing lies on the surface");
  assert.equal(resolve(box.clip_above(6)), null);
  assert.equal(resolve(box.alpha(0)), null);
  assert.ok(resolve(s.slab([0, 0, 0], [10, 10, 0])).flat, "a box drawn flat on purpose keeps its top");
});

test("a disc shows whole or not at all; a plate is cut", () => {
  assert.equal(resolve(s.disc(s.top(2), [0, 0], 3).clip_above(5)), null);
  assert.equal(resolve(s.disc(s.left(0), [0, 4], 3).clip_above(2)), null);
  const plate = resolve(s.plate(s.left(0), [0, 0, 10, 10], 2).clip_above(5));
  assert.deepEqual(plate.rect, [0, 5, 10, 10]);
});

test("a line is cut where it crosses the clip", () => {
  const d = resolve(s.line([[0, 0, -4], [0, 0, 4], [8, 0, 4]]).clip_above(0));
  assert.deepEqual(d.parts, [[[0, 0, 0], [0, 0, 4], [8, 0, 4]]]);
  assert.equal(resolve(s.line([[0, 0, -4], [0, 0, -1]]).clip_above(0)), null);
});

// ---- the camera ----------------------------------------------------------------------

test("the resting view is the old isometric projection", () => {
  const view = makeView(ISO.az, ISO.el, [30, -20, 7]);
  for (const p of [[0, 0, 0], [10, 0, 0], [0, 10, 0], [0, 0, 10], [220, 160, 68]]) {
    const [a, b] = [view.su(p), projRest(p)];
    close(a[0], b[0]);
    close(a[1], b[1]);
  }
  // x runs down-right, y down-left, z up.
  assert.ok(projRest([1, 0, 0])[0] > 0 && projRest([1, 0, 0])[1] > 0);
  assert.ok(projRest([0, 1, 0])[0] < 0 && projRest([0, 1, 0])[1] > 0);
  assert.ok(projRest([0, 0, 1])[1] < 0);
});

test("orbiting keeps the pivot where it was", () => {
  const pivot = [30, -20, 7];
  const turned = makeView(2, 0.3, pivot).su(pivot);
  const rest = projRest(pivot);
  close(turned[0], rest[0]);
  close(turned[1], rest[1]);
});

test("the lens rests at zoom 1 and centers its focus by 1.4", () => {
  assert.deepEqual(lens([30, 40], 1, [0, 0]), { zoom: 1, off: [0, 0] });
  const l = lens([30, 40], 1.4, [5, 5]);
  close(l.off[0] + l.zoom * 30, 5);
  close(l.off[1] + l.zoom * 40, 5);
});

test("the frame's middle lands on the stage's center", () => {
  const frame = [-100, -50, 300, 150];
  const k = fit(frame, 1000, 600, 40);
  close(k, 2.3);
  const m = mapping({ center: [500, 300], k, middle: [100, 50] });
  close(m.a * 100 + m.b[0], 500);
  close(m.a * 50 + m.b[1], 300);
});

test("zooming about a pixel keeps it still", () => {
  const [center, p, pan, f] = [[400, 300], [520, 180], [10, -6], 1.7];
  // A point's pixel is center + pan + zoom · offset.
  const offset = [(p[0] - center[0] - pan[0]) / 1, (p[1] - center[1] - pan[1]) / 1];
  const next = zoomAbout(pan, p, center, f);
  close(center[0] + next[0] + f * offset[0], p[0]);
  close(center[1] + next[1] + f * offset[1], p[1]);
});

// ---- outlines --------------------------------------------------------------------------

function lines(shape, view = makeView(ISO.az, ISO.el, [0, 0, 0])) {
  const out = [];
  outline(resolve(shape), view, (pts, closed, side) => out.push({ pts, closed, side }));
  return out;
}

test("a rounded box has a rim, a foot and its two silhouette edges", () => {
  const l = lines(s.slab([0, 0, 0], [40, 30, 10], 6));
  assert.deepEqual(l.map((x) => [x.closed, x.side]), [[true, false], [true, true], [false, true], [false, true]]);
  // The silhouette edges stand at the far left and far right of the screen.
  const xs = l.slice(2).map((x) => projRest(x.pts.slice(0, 3))[0]);
  const rim = l[0].pts;
  let [lo, hi] = [Infinity, -Infinity];
  for (let i = 0; i < rim.length; i += 3) {
    const x = projRest(rim.slice(i, i + 3))[0];
    lo = Math.min(lo, x);
    hi = Math.max(hi, x);
  }
  close(Math.max(...xs), hi, 0.05);
  close(Math.min(...xs), lo, 0.05);
});

test("a sharp box has all four upright edges; a flat one only its top", () => {
  assert.equal(lines(s.slab([0, 0, 0], [40, 30, 10])).length, 6);
  assert.equal(lines(s.slab([0, 0, 0], [40, 30, 0], 4)).length, 1);
});

test("a rounded rectangle stays inside its box and touches its sides", () => {
  const loop = roundedRect([0, 0, 20, 10], 3);
  const xs = loop.filter((_, i) => i % 2 === 0);
  const ys = loop.filter((_, i) => i % 2 === 1);
  close(Math.min(...xs), 0);
  close(Math.max(...xs), 20);
  close(Math.min(...ys), 0);
  close(Math.max(...ys), 10);
  assert.equal(roundedRect([0, 0, 20, 10], 0).length, 8);
});

test("a body's outline is edge-on to the viewer", () => {
  const d = resolve(s.ellipsoid([0, 0, 0], [5, 9, 3]).yaw(20));
  const view = makeView(1.1, 0.4, [0, 0, 0]);
  for (const q of silhouette(d, view.back, 12)) {
    close(Math.hypot(...q), 1);
    // The normal at q is A⁻ᵀ q: it must be square to the view.
    const normal = [0, 1, 2].map((i) => d.inv[0][i] * q[0] + d.inv[1][i] * q[1] + d.inv[2][i] * q[2]);
    close(normal[0] * view.back[0] + normal[1] * view.back[1] + normal[2] * view.back[2], 0);
  }
});

test("merged bodies share one outline", () => {
  const view = makeView(ISO.az, ISO.el, [0, 0, 0]);
  const count = (shapes) => {
    let n = 0;
    for (const item of prepare(shapes).items) {
      outline(item.d, view, (pts) => (n += pts.length / 3), item.group);
    }
    return n;
  };
  const [a, b] = [s.sphere([0, 0, 0], 10), s.sphere([8, 0, 0], 10)];
  assert.ok(count([a.merge(1), b.merge(1)]) < count([a, b]), "what the other covers is dropped");
});

// ---- a frame, prepared ---------------------------------------------------------------

test("the two halves of an old tube are one tube", () => {
  const p = prepare([
    s.tube_back([0, 0, 0], 30, 22, 10),
    s.cylinder([0, 0, 0], 16, 4),
    s.tube_front([0, 0, 0], 30, 22, 10).side_ink("accent"),
  ]);
  assert.deepEqual(p.items.map((i) => i.d.kind), ["tube", "cylinder"]);
  const tube = p.items[0];
  assert.equal(inkFor(tube, false), "edge");
  assert.equal(inkFor(tube, "floor"), "mute");
  assert.equal(inkFor(tube, true), "accent", "the near half's outline comes from tube_front");
  assert.equal(inkFor(prepare([s.tube([0, 0, 0], 30, 22, 10)]).items[0], true), "edge");
});

test("text and the camera are set aside", () => {
  const p = prepare([
    s.slab([0, 0, 0], [10, 10, 10]),
    s.text([0, 0, 0], "A", 10),
    s.camera([1, 2, 3], 1.2),
    s.camera([4, 5, 6], 1.5),
  ]);
  assert.equal(p.items.length, 1);
  assert.equal(p.texts.length, 1);
  assert.deepEqual(p.camera.focus, [4, 5, 6], "the last camera wins");
});

test("the extent of a box is its projected corners", () => {
  const e = extent(prepare([s.slab([0, 0, 0], [10, 20, 5])]).items, makeView(ISO.az, ISO.el, [0, 0, 0]));
  close(e.screen[0], projRest([0, 20, 0])[0]);
  close(e.screen[2], projRest([10, 0, 0])[0]);
  close(e.screen[1], projRest([0, 0, 5])[1]);
  close(e.screen[3], projRest([10, 20, 0])[1]);
  assert.deepEqual(e.box, { min: [0, 0, 0], max: [10, 20, 5] });
});

// ---- text ------------------------------------------------------------------------------

test("a label shortens to stay in the frame, or turns around", () => {
  const frame = [0, 0, 1000, 600];
  assert.equal(fitLabel(100, 200, 150, frame, 1), 100);
  assert.equal(fitLabel(500, 600, 150, frame, 1), 1000 - 6 - 600 - 150);
  assert.ok(fitLabel(100, 950, 150, frame, 1) < 0, "no room on the right: the words go left");
  assert.equal(fitLabel(-100, 200, 150, frame, 2), -38, "sizes and margins scale with the picture");
});

test("labels count at their shortest in the resting view", () => {
  const short = textExtent(prepare([s.label([0, 0, 0], 40, "ABC")]).texts);
  const long = textExtent(prepare([s.label([0, 0, 0], 400, "ABC")]).texts);
  assert.deepEqual(short, long);
  assert.ok(textExtent(prepare([s.label([0, 0, 0], -40, "ABC")]).texts)[0] < -18);
});

// ---- the SVG's order ---------------------------------------------------------------------

test("parts paint back to front by what separates them", () => {
  const back = makeView(ISO.az, ISO.el, [0, 0, 0]).back;
  const box = (name, min, max, role = null) => ({ name, min, max, role, box2: [0, 0, 1, 1] });
  const floor = box("floor", [0, 0, 0], [100, 100, 5]);
  const far = box("far", [0, 0, 5], [10, 10, 20]);
  const near = box("near", [60, 60, 5], [80, 80, 20]);
  const plate = box("plate", [62, 62, 20], [70, 70, 20]);
  const order = (parts) => paintersOrder(parts, back).map((p) => p.name);
  const o = order([plate, near, far, floor]);
  assert.ok(o.indexOf("floor") < o.indexOf("far"));
  assert.ok(o.indexOf("floor") < o.indexOf("near"));
  assert.ok(o.indexOf("far") < o.indexOf("near"));
  assert.ok(o.indexOf("near") < o.indexOf("plate"));
  // From the other side the two boxes swap.
  const behind = makeView(ISO.az + Math.PI, ISO.el, [0, 0, 0]).back;
  const turned = paintersOrder([far, near], behind).map((p) => p.name);
  assert.deepEqual(turned, ["near", "far"]);
});

test("a tube's far half goes under what it holds, its near half over", () => {
  const back = makeView(ISO.az, ISO.el, [0, 0, 0]).back;
  const part = (name, role) => ({ name, role, min: [0, 0, 0], max: [10, 10, 10], box2: [0, 0, 1, 1] });
  const order = paintersOrder([part("near", "front"), part("coin", null), part("far", "back")], back).map((p) => p.name);
  assert.deepEqual(order, ["far", "coin", "near"]);
});

// ---- the animated SVG ------------------------------------------------------------

test("a thing in one sample is the nearest one painted the same in the next", () => {
  const node = (sig, x, y) => ({ sig, at: [x, y, 10, 10] });
  const prev = [node("a", 0, 0), node("a", 100, 0), node("b", 0, 0)];
  const next = [node("a", 98, 2), node("a", 1, 1), node("b", 500, 0), node("c", 0, 0)];
  // Nearest of its own kind; too far or never seen is a new thing.
  assert.deepEqual(pair(prev, next, 80), [1, 0, -1, -1]);
});

test("orders that differ merge into one list where a thing may stand twice", () => {
  const order = [];
  const make = (track) => ({ track });
  const first = merge(order, [1, 2, 3], make).map((at) => order[at]);
  assert.deepEqual(first.map((s) => s.track), [1, 2, 3]);
  // 3 passes behind 2: one of them gets a second place.
  const second = merge(order, [1, 3, 2], make).map((at) => order[at]);
  assert.deepEqual(second.map((s) => s.track), [1, 3, 2]);
  assert.equal(order.length, 4);
  // Both samples read off the one list in their own order.
  for (const sample of [first, second]) {
    const places = sample.map((s) => order.indexOf(s));
    assert.ok(places.every((at, k) => at >= 0 && (k === 0 || at > places[k - 1])));
  }
});

test("samples a straight tween gives are dropped", () => {
  // Still, then a straight run, then still: four keys.
  const rows = [0, 0, 0, 1, 2, 3, 3, 3].map((v) => [v, 2 * v]);
  assert.deepEqual(keys(rows, 0.01), [0, 2, 5, 7]);
  assert.deepEqual(keys([[1], [1], [1]], 0.01), [0, 2]);
  // A curve keeps what the tolerance cannot bridge.
  const curve = [0, 1, 4, 9, 16].map((v) => [v]);
  assert.deepEqual(keys(curve, 0.01), [0, 1, 2, 3, 4]);
  assert.deepEqual(keys(curve, 100), [0, 4]);
});
