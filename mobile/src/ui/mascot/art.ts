// The raccoon's drawing, read from the repository's assets/brand/mascot.json,
// which the desktop (core/src/mascot.rs) and the iOS and Android apps read
// too. Metro bundles it at build time (metro.config.js); it is not copied.
import json from "../../../../assets/brand/mascot.json";

interface D {
  d: string;
}
interface Eye {
  cx: number;
  cy: number;
  w: number;
  h: number;
}
type Json = Record<string, D | D[] | Eye[]>;

const data = json as unknown as Json;

function paths(key: string): string[] {
  const v = data[key];
  if (!v) return [];
  return (Array.isArray(v) ? (v as D[]) : [v as D]).map((p) => p.d);
}

/** An absolute SVG path of M, L, C and Z, moved by (dx, dy). */
function shift(d: string, dx: number, dy: number): string {
  let i = 0;
  return d.replace(/-?\d*\.?\d+/g, (n) => (+n + (i++ % 2 === 0 ? dx : dy)).toFixed(2));
}

// The nose, which mascot.json leaves out: the brand SVG's, moved by the same
// (10.73, 10.68) as the rest, as ios/Arakun/Mascot.swift draws it.
const NOSE = shift(
  "M99.89 96.42C99.89 99.69 95.14 105.06 89.27 105.06C83.40 105.06 78.65 99.70 78.65 96.42C78.65 93.14 83.40 90.49 89.27 90.49C95.14 90.49 99.89 93.14 99.89 96.42Z",
  10.73,
  10.68,
);

export interface Art {
  /** The dark of the mask, the ear insides, the stripe and the nose. */
  ink: string;
  /** The head with the ink parts as holes, for an even-odd fill. */
  body: string;
  eyes: Eye[];
}

function art(small: boolean): Art {
  const head = paths(small ? "head_small" : "head").join(" ");
  const ink = ["band", "ear_in", "stripe"]
    .flatMap((key) => {
      const own = small ? paths(`${key}_small`) : [];
      return own.length ? own : paths(key);
    })
    .concat(NOSE)
    .join(" ");
  return { ink, body: `${head} ${ink}`, eyes: data.eyes as Eye[] };
}

/** The full drawing, and the simpler one for a raccoon under 48 points wide. */
export const FULL = art(false);
export const SMALL = art(true);

/**
 * The box in mascot.json's units, which put the brand SVG's head (178.54
 * wide) at (10.73, 10.68): room for hops; symbols float up to about 50 units
 * above it.
 */
export const BOX = { x: 5.73, y: 2.68, w: 188.54, h: 152 };
export const PROP_ROOM = 52;
/** The head's centre line and chin; it squashes and turns about the chin. */
export const CX = 100;
export const FLOOR = 147.84;
