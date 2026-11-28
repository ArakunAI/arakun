// SPDX-License-Identifier: AGPL-3.0-only
// The looks every artifact kind draws in, as CSS variables on :root.
// Nothing here knows about scenes.

import { mix, parseHex, toHex } from "./palette.js";

/**
 * `arakun` is the app's Arakun Night theme (background, text and accent of
 * `core/src/theme.rs`); `paper` is for documents and marketing.
 */
export const LOOKS = {
  arakun: { ink: "#e6e8ef", ground: "#10121c", accent: "#ffb547", dark: true },
  paper: { ink: "#2a2a2a", ground: "#ffffff", accent: "#1daf9c", dark: false },
};

const STORE_KEY = "arakun.look";

/** @returns {import("./palette.js").Palette} */
export function paletteOf(name) {
  const l = LOOKS[name] ?? LOOKS.arakun;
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
    "--on-accent": p.dark ? "#151515" : "#ffffff",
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

function saved() {
  // A sandboxed frame or a data: page has no storage; that is not an error.
  try {
    return globalThis.localStorage?.getItem(STORE_KEY) ?? null;
  } catch {
    return null;
  }
}

/** The look in use, deciding it on first use. */
export function look() {
  if (!current) applyLook(startLook({ search: globalThis.location?.search ?? "", saved: saved() }));
  return current;
}

/**
 * What an artifact asks for (`look: "paper"`): it wins only when neither
 * the URL nor a saved choice says otherwise.
 */
export function preferLook(wanted) {
  const name = startLook({ search: globalThis.location?.search ?? "", saved: saved(), wanted });
  if (name !== current) applyLook(name);
  return current;
}

/**
 * Switches the look. `remember` keeps it for the next artifact too; a
 * capture switches without remembering.
 */
export function setLook(name, { remember = false } = {}) {
  if (!isLook(name)) throw new Error(`no look "${name}": ${Object.keys(LOOKS).join(", ")}`);
  if (remember) {
    try {
      globalThis.localStorage?.setItem(STORE_KEY, name);
    } catch {
      // No storage: the choice lasts for this page.
    }
  }
  if (name !== current) applyLook(name);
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
