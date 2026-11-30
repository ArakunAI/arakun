// SPDX-License-Identifier: AGPL-3.0-only
// The looks every artifact kind draws in, as CSS variables on :root.
// Nothing here knows about scenes.

import { mix, parseHex, toHex } from "./palette.js";

// Chart colors after the accent: the tested sets of arakun (dark grounds)
// and paper (light grounds).
const SERIES_DARK = ["#256abf", "#d55181", "#6da7ec", "#008300", "#9085e9"];
const SERIES_LIGHT = ["#6250d6", "#eb6834", "#184f95", "#eda100", "#e87ba4"];

// For a look that brings no chart colors, six to pick five from: the one
// nearest its accent drops out, so the accent is not a second series. In
// this order any five of the six pass the dataviz validator: neighbors at
// least 8 apart under simulated color blindness and 15 for normal vision.
const POOL_DARK = ["#256abf", "#6da7ec", "#008300", "#d9a400", "#9085e9", "#d55181"];
const POOL_LIGHT = ["#6250d6", "#eb6834", "#0f8f86", "#184f95", "#eda100", "#e87ba4"];

/**
 * The looks that ship with the kit. `arakun` is the app's Arakun Night theme
 * (background, text and accent of `core/src/theme.rs`); `paper` is for
 * documents and marketing. `series` are a chart's colors after the accent,
 * checked with the dataviz validator on the look's ground: neighbors stay
 * at least 8 apart in OKLab ×100 under simulated protanopia, deuteranopia
 * and tritanopia, and 15 for normal vision.
 */
const BUILT_IN = {
  arakun: { label: "Arakun", ink: "#e6e8ef", ground: "#10121c", accent: "#ffb547", dark: true, series: SERIES_DARK },
  midnight: { label: "Midnight", ink: "#dbe4ff", ground: "#0b1020", accent: "#5cc8ff", dark: true, series: SERIES_DARK },
  forest: { label: "Forest", ink: "#e3efe6", ground: "#0f1a14", accent: "#7bd88f", dark: true, series: SERIES_DARK },
  blueprint: {
    label: "Blueprint",
    ink: "#e8f1fb",
    ground: "#0d3b66",
    accent: "#ffd166",
    dark: true,
    // The ground is mid blue: the darker steps of the shared set sink into it.
    series: ["#6fb7ff", "#e85d8a", "#5fd8a4", "#b39cff", "#ff9e5e"],
  },
  contrast: { label: "High contrast", ink: "#ffffff", ground: "#000000", accent: "#ffd60a", dark: true, series: SERIES_DARK },
  paper: { label: "Paper", ink: "#2a2a2a", ground: "#ffffff", accent: "#1daf9c", dark: false, series: SERIES_LIGHT },
  sand: { label: "Sand", ink: "#3b2f24", ground: "#f6f1e7", accent: "#c2562b", dark: false, series: SERIES_LIGHT },
  mono: { label: "Mono", ink: "#111111", ground: "#fafafa", accent: "#111111", dark: false, series: SERIES_LIGHT },
};

/** Every look by name: the built-in ones, then the ones defined on this page. */
export const LOOKS = { ...BUILT_IN };

/** The name of the look a person makes from the menu. */
export const CUSTOM = "custom";

const STORE_KEY = "arakun.look";
const CUSTOM_KEY = "arakun.look.custom";
const NAME = /^[a-z][a-z0-9-]{0,31}$/;

export const isBuiltIn = (name) => Object.hasOwn(BUILT_IN, name);

const linear = (rgb) => rgb.map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));

/** Relative luminance (WCAG) of 0..1 sRGB channels. */
function luminance(rgb) {
  const [r, g, b] = linear(rgb);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** OKLab of 0..1 sRGB channels: distances in it follow how far apart colors look. */
function oklab(rgb) {
  const [r, g, b] = linear(rgb);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

/** Five chart colors from the pool for `dark`, without the one nearest `accent`. */
export function seriesFor(accent, dark) {
  const pool = dark ? POOL_DARK : POOL_LIGHT;
  const a = oklab(parseHex(accent));
  const far = pool.map((c) => Math.hypot(...oklab(parseHex(c)).map((v, i) => v - a[i])));
  const near = far.indexOf(Math.min(...far));
  return pool.filter((_, i) => i !== near);
}

/**
 * A look from colors: checked, written as lower-case `#rrggbb`, and filled
 * in. Whether it is dark follows the ground unless `dark` says.
 * @param {{ ink: string, ground: string, accent: string, dark?: boolean, series?: string[], label?: string }} colors
 */
export function makeLook(colors, label) {
  if (!colors || typeof colors !== "object") throw new Error("a look needs { ink, ground, accent }");
  const hex = (key) => {
    if (colors[key] === undefined) throw new Error(`a look needs ${key} ("#rrggbb")`);
    return toHex(parseHex(colors[key]));
  };
  const [ink, ground, accent] = [hex("ink"), hex("ground"), hex("accent")];
  const dark = typeof colors.dark === "boolean" ? colors.dark : luminance(parseHex(ground)) < 0.18;
  let series = seriesFor(accent, dark);
  if (colors.series !== undefined) {
    if (!Array.isArray(colors.series) || colors.series.length !== SERIES_DARK.length) {
      throw new Error(`a look's series are ${SERIES_DARK.length} colors ("#rrggbb")`);
    }
    series = colors.series.map((c) => toHex(parseHex(c)));
  }
  // Text on the accent: whichever of near-black and white stands out more.
  const lit = luminance(parseHex(accent));
  const onAccent = (lit + 0.05) / 0.0576 > 1.05 / (lit + 0.05) ? "#151515" : "#ffffff";
  return { label: String(colors.label ?? label), ink, ground, accent, dark, series, onAccent };
}

const registry = new Set();

/** Calls `f()` when a look is defined or removed. Returns the function that stops it. */
export function onLooks(f) {
  registry.add(f);
  return () => registry.delete(f);
}

/**
 * Adds a look the page can switch to, or replaces one this page defined.
 * The built-in looks stay as they are.
 */
export function defineLook(name, colors) {
  if (typeof name !== "string" || !NAME.test(name)) {
    throw new Error(`a look's name is lower-case letters, digits and "-": ${name}`);
  }
  if (isBuiltIn(name)) throw new Error(`"${name}" is a built-in look; give yours another name`);
  // The reader's own look: the Look menu changes and removes it.
  if (name === CUSTOM) throw new Error(`"${CUSTOM}" is the reader's own look; give yours another name`);
  return register(name, makeLook(colors, name[0].toUpperCase() + name.slice(1).replace(/-/g, " ")));
}

function register(name, made) {
  LOOKS[name] = made;
  for (const f of registry) f();
  if (name === current) applyLook(name);
  return name;
}

const lookOf = (name) => LOOKS[name] ?? LOOKS.arakun;

/** @returns {import("./palette.js").Palette} */
export function paletteOf(name) {
  const l = lookOf(name);
  return {
    ink: parseHex(l.ink),
    ground: parseHex(l.ground),
    accent: parseHex(l.accent),
    dark: l.dark,
  };
}

/** The CSS variables of a look, by name. */
export function variables(name) {
  const p = paletteOf(name);
  const over = (share) => toHex(mix(p.ink, p.ground, share));
  return {
    "--ink": toHex(p.ink),
    "--ground": toHex(p.ground),
    "--accent": toHex(p.accent),
    "--mute": over(0.45),
    // Surfaces and hairlines, for bars, cards and rules.
    "--raised": over(p.dark ? 0.07 : 0.03),
    "--line": over(p.dark ? 0.16 : 0.14),
    "--faint": over(0.3),
    // Text that sits on an accent fill.
    "--on-accent": lookOf(name).onAccent ?? (p.dark ? "#151515" : "#ffffff"),
  };
}

export function isLook(name) {
  return typeof name === "string" && Object.hasOwn(LOOKS, name);
}

/**
 * The look a page starts in: the URL's `?look=`, then the saved one, then
 * the artifact's own, then `arakun`.
 * @param {{ search?: string, saved?: string|null, wanted?: string|null }} from
 */
export function startLook({ search = "", saved = null, wanted = null }) {
  const asked = new URLSearchParams(search).get("look");
  for (const name of [asked, saved, wanted]) {
    if (isLook(name)) return name;
  }
  return "arakun";
}

let current = null;
const listeners = new Set();
let storeRead = false;

function store() {
  // A sandboxed frame or a data: page has no storage; that is not an error.
  try {
    return globalThis.localStorage ?? null;
  } catch {
    return null;
  }
}

function read(key) {
  try {
    return store()?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function write(key, value) {
  try {
    if (value === null) store()?.removeItem(key);
    else store()?.setItem(key, value);
  } catch {
    // No storage: the choice lasts for this page.
  }
}

/** The saved look's name, after defining the person's custom look if they made one. */
function saved() {
  if (!storeRead) {
    storeRead = true;
    const custom = read(CUSTOM_KEY);
    if (custom) {
      try {
        LOOKS[CUSTOM] = makeLook(JSON.parse(custom), "Custom");
      } catch {
        // Saved by a kit that wrote it differently, or edited by hand: drop it.
        write(CUSTOM_KEY, null);
      }
    }
  }
  return read(STORE_KEY);
}

/** The look in use, deciding it on first use. */
export function look() {
  if (!current) applyLook(startLook({ search: globalThis.location?.search ?? "", saved: saved() }));
  return current;
}

/**
 * The look an artifact asks for: a name (`look: "paper"`), or its own
 * colors (`look: { ink, ground, accent }`), which become the look `own`.
 * It wins only when neither the URL nor a saved choice says otherwise.
 */
export function preferLook(wanted) {
  let name = wanted;
  if (wanted && typeof wanted === "object") name = defineLook(wanted.name ?? "own", wanted);
  name = startLook({ search: globalThis.location?.search ?? "", saved: saved(), wanted: name });
  if (name !== current) applyLook(name);
  return current;
}

/**
 * Switches the look. `remember` keeps it for the next artifact too; a
 * capture switches without remembering.
 */
export function setLook(name, { remember = false } = {}) {
  saved();
  if (!isLook(name)) throw new Error(`no look "${name}": ${Object.keys(LOOKS).join(", ")}`);
  if (remember) write(STORE_KEY, name);
  if (name !== current) applyLook(name);
}

/**
 * Makes or changes the person's own look and switches to it. `remember`
 * keeps the colors and the choice for the next artifact; without it the
 * colors are a preview.
 */
export function setCustomLook(colors, { remember = false } = {}) {
  saved();
  register(CUSTOM, makeLook(colors, "Custom"));
  if (remember) {
    const { ink, ground, accent } = LOOKS[CUSTOM];
    write(CUSTOM_KEY, JSON.stringify({ ink, ground, accent }));
  }
  setLook(CUSTOM, { remember });
}

/** Forgets the person's own look and goes back to `to`. */
export function removeCustomLook(to = "arakun") {
  saved();
  write(CUSTOM_KEY, null);
  if (read(STORE_KEY) === CUSTOM) write(STORE_KEY, null);
  if (current === CUSTOM) setLook(isLook(to) && to !== CUSTOM ? to : "arakun");
  delete LOOKS[CUSTOM];
  for (const f of registry) f();
}

function applyLook(name) {
  current = name;
  const root = globalThis.document?.documentElement;
  if (root) {
    for (const [k, v] of Object.entries(variables(name))) root.style.setProperty(k, v);
    root.dataset.look = name;
    root.style.colorScheme = LOOKS[name].dark ? "dark" : "light";
  }
  for (const f of listeners) f(name);
}

/** Calls `f(name)` on every change. Returns the function that stops it. */
export function onLook(f) {
  listeners.add(f);
  return () => listeners.delete(f);
}
