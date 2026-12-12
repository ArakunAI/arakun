import { useColorScheme } from "react-native";

import * as tokens from "./tokens";

export { tokens };

export type Colors = { [K in keyof typeof tokens.dark]: string };
export type TypeRole = keyof typeof tokens.type;

export interface Theme {
  dark: boolean;
  color: Colors;
  brand: typeof tokens.brand;
  type: typeof tokens.type;
  space: typeof tokens.space;
  radius: typeof tokens.radius;
  size: typeof tokens.size;
  text: typeof tokens.text;
  motion: typeof tokens.motion;
}

/** The theme for the system's setting. Dark unless it asks for light, as on the phone page. */
export function themeFor(scheme: string | null | undefined): Theme {
  const dark = scheme !== "light";
  return {
    dark,
    color: dark ? tokens.dark : tokens.light,
    brand: tokens.brand,
    type: tokens.type,
    space: tokens.space,
    radius: tokens.radius,
    size: tokens.size,
    text: tokens.text,
    motion: tokens.motion,
  };
}

export function useTheme(): Theme {
  return themeFor(useColorScheme());
}

/**
 * The name each Geist file is loaded under (src/ui/fonts.ts). One name per
 * weight: Android picks a custom font's weight by its name, not by
 * fontWeight, and the web would thicken a regular face asked for 600.
 */
export function fontName(family: keyof typeof tokens.family, weight: string): string {
  const base = tokens.family[family];
  if (weight === "400") return base;
  // Geist Mono has no semibold file; its medium is the heaviest.
  if (weight === "500" || family === "mono") return `${base} Medium`;
  return `${base} SemiBold`;
}

/** A type role as a text style: size, line height and the font for its weight. */
export function typeStyle(role: TypeRole, mono = role === "mono") {
  const t = tokens.type[role];
  return { fontSize: t.fontSize, lineHeight: t.lineHeight, fontFamily: fontName(mono ? "mono" : "sans", t.fontWeight) };
}

// Lines a little apart, as the phone page sets its text (1.45 there).
const LEADING = 1.4;

function role(size: number, weight: "400" | "500" | "600", family: keyof typeof tokens.family = "sans") {
  return { fontSize: size, lineHeight: Math.round(size * LEADING), fontFamily: fontName(family, weight) };
}

/**
 * The text styles of the mobile screens, on the mobile text sizes. Sizes are
 * in points, which React Native scales with the system text size.
 */
export const textStyles = {
  /** A top-level page's title, the size of iOS's large title. */
  largeTitle: role(tokens.text.mLarge, "600"),
  /** A page's title. */
  title: role(tokens.text.mTitle, "600"),
  /** A sheet's or a state's heading. */
  headline: role(tokens.text.mBody, "600"),
  /** What people read. */
  body: role(tokens.text.mSub, "400"),
  /** A row's or a button's own words. */
  bodyStrong: role(tokens.text.mSub, "500"),
  /** A button's label. */
  button: role(tokens.text.mSub, "600"),
  /** A small button's label. */
  buttonSmall: role(tokens.text.md, "600"),
  /** A hint, or the line under a row's title. */
  callout: role(tokens.text.md, "400"),
  /** Small print: counts, times. */
  caption: role(tokens.text.sm, "400"),
  /** The uppercase mono label over a group. */
  eyebrow: role(tokens.text.xs, "500", "mono"),
  /** Commands, paths and output. */
  code: typeStyle("mono"),
} as const;

export type TextVariant = keyof typeof textStyles;
