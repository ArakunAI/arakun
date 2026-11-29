// SPDX-License-Identifier: AGPL-3.0-only
// The colors a chart tells its series apart with, per look. They reach the
// page as CSS variables on :root beside the look's own, so a look switch
// recolors every chart without drawing it again.

import { LOOKS, paletteOf } from "../looks.js";
import { mix, toHex } from "../palette.js";

/**
 * Slots 2 to 6 of each look; slot 1 is the look's accent. They are steps of
 * a tested chart palette, ordered so neighbors differ in lightness as well
 * as hue. Checked with the dataviz validator on each look's ground:
 * neighbors are at least 10.9 apart (arakun) and 16.3 (paper) in OKLab ×100
 * under simulated protanopia and deuteranopia, where 8 is the target. Two
 * marks that are not neighbors can be closer, so lines also differ in dash
 * and marker, and every chart has a legend and a table.
 */
const SLOTS = {
  arakun: ["#256abf", "#d55181", "#6da7ec", "#008300", "#9085e9"],
  paper: ["#6250d6", "#eb6834", "#184f95", "#eda100", "#e87ba4"],
};

/** How many series get a color of their own. More fall back to gray. */
export const SLOT_COUNT = 6;

/** A line's dash by slot: the first two are solid and differ in lightness and marker. */
export const DASHES = ["", "", "6 4", "2 4", "10 4 2 4", "1 5"];
/** A line's marker by slot. */
export const MARKERS = ["circle", "square", "diamond", "up", "down", "ring"];

/** The chart variables of a look, by name. */
export function chartVariables(name) {
  const look = Object.hasOwn(LOOKS, name) ? name : "arakun";
  const p = paletteOf(look);
  const over = (share) => toHex(mix(p.ink, p.ground, share));
  const out = { "--ak-s1": LOOKS[look].accent };
  SLOTS[look].forEach((hex, i) => (out[`--ak-s${i + 2}`] = hex));
  // Grays for what is not the point: the series beside an emphasized one.
  out["--ak-n1"] = over(p.dark ? 0.5 : 0.42);
  out["--ak-n2"] = over(p.dark ? 0.3 : 0.24);
  out["--ak-n3"] = over(p.dark ? 0.7 : 0.62);
  // Direction marks of a delta. Never the only sign: a triangle and a word go with them.
  out["--ak-good"] = p.dark ? "#3fb950" : "#0a7d0a";
  out["--ak-bad"] = p.dark ? "#f85149" : "#d03b3b";
  return out;
}

/**
 * The CSS color of each series. The accent goes to the first series, or to
 * the ones marked `emphasis`, and then the others turn gray. A series' own
 * `color` always wins.
 * @param {{ color?: string|null, emphasis?: boolean }[]} series
 * @returns {{ color: string, slot: number }[]} `slot` picks the dash and marker
 */
export function seriesColors(series) {
  const emphasized = series.some((s) => s.emphasis);
  let gray = 0;
  let slot = emphasized ? 1 : 0;
  return series.map((s, i) => {
    if (s.color) return { color: String(s.color), slot: i % SLOT_COUNT };
    if (emphasized) {
      if (s.emphasis) return { color: "var(--ak-s1)", slot: 0 };
      const n = gray++ % 3;
      return { color: `var(--ak-n${n + 1})`, slot: Math.min(slot++, SLOT_COUNT - 1) };
    }
    // Past the last slot there is no new hue to give: gray, told apart by dash.
    return i < SLOT_COUNT ? { color: `var(--ak-s${i + 1})`, slot: i } : { color: "var(--ak-n1)", slot: i % SLOT_COUNT };
  });
}
