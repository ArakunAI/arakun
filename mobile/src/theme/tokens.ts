// Generated from design/tokens.json by tools/design-tokens.py; do not edit.
// src/theme/index.ts is where screens get their colors and type; it
// reads these. theme.test.ts fails on a color or size written elsewhere.

export const dark = {
  background: "#0b0b0b",
  sheet: "#131313",
  raised: "#1a1a1a",
  sunk: "#0e0e0e",
  text: "#ebebeb",
  textMuted: "rgba(235, 235, 235, 0.8)",
  textSubtle: "rgba(235, 235, 235, 0.6)",
  textFaint: "rgba(235, 235, 235, 0.42)",
  borderSubtle: "rgba(235, 235, 235, 0.08)",
  border: "rgba(235, 235, 235, 0.13)",
  borderStrong: "rgba(235, 235, 235, 0.2)",
  fillRaised: "rgba(235, 235, 235, 0.04)",
  fillHover: "rgba(235, 235, 235, 0.07)",
  fillSelected: "rgba(235, 235, 235, 0.12)",
  success: "#3fb950",
  error: "#f85149",
  attention: "#d29922",
  link: "#86a6f2",
  diffAdd: "#6ee7b7",
  diffDel: "#fda4af",
  diffAddBg: "rgba(16, 185, 129, 0.15)",
  diffDelBg: "rgba(244, 63, 94, 0.15)",
  accent: "#ffb547",
  onAccent: "#0b0b0b",
  accentInk: "#ffb547",
  agentClaude: "#d97757",
  scrim: "rgba(0, 0, 0, 0.55)",
} as const;

export const light = {
  background: "#ffffff",
  sheet: "#ffffff",
  raised: "#f9f9f9",
  sunk: "#f5f5f5",
  text: "#121212",
  textMuted: "rgba(18, 18, 18, 0.96)",
  textSubtle: "rgba(18, 18, 18, 0.72)",
  textFaint: "rgba(18, 18, 18, 0.5)",
  borderSubtle: "rgba(18, 18, 18, 0.08)",
  border: "rgba(18, 18, 18, 0.13)",
  borderStrong: "rgba(18, 18, 18, 0.2)",
  fillRaised: "rgba(18, 18, 18, 0.04)",
  fillHover: "rgba(18, 18, 18, 0.07)",
  fillSelected: "rgba(18, 18, 18, 0.12)",
  success: "#1a7f37",
  error: "#cf222e",
  attention: "#9a6700",
  link: "#3b5fc0",
  diffAdd: "#1a7f37",
  diffDel: "#cf222e",
  diffAddBg: "rgba(45, 164, 78, 0.12)",
  diffDelBg: "rgba(207, 34, 46, 0.12)",
  accent: "#d47f00",
  onAccent: "#121212",
  accentInk: "#995c00",
  agentClaude: "#d97757",
  scrim: "rgba(0, 0, 0, 0.4)",
} as const;

/** The raccoon's fur and ink, the same in dark and light. */
export const brand = {
  paper: "#f1efe8",
  ink: "#151515",
} as const;

/** Which color each state takes, by name in dark and light. */
export const status = {
  working: "link",
  needsYou: "accent",
  success: "success",
  failed: "error",
  attention: "attention",
} as const;

export const family = {
  sans: "Geist",
  mono: "Geist Mono",
} as const;

export const radius = {
  sm: 4,
  md: 8,
  lg: 12,
  xl: 16,
  mSheet: 28,
} as const;

export const space = {
  xxs: 2,
  xs: 4,
  sm: 6,
  md: 8,
  lg: 12,
  xl: 16,
  xxl: 24,
  xxxl: 32,
} as const;

export const text = {
  xs: 11,
  sm: 12,
  md: 13,
  lg: 14,
  title: 20,
  mSub: 15,
  mBody: 17,
  mTitle: 22,
  mLarge: 34,
  pageBody: 16,
  pageSection: 40,
} as const;

export const size = {
  iconButton: 24,
  control: 26,
  button: 28,
  menuRow: 30,
  input: 32,
  toolbar: 36,
  bar: 40,
  touch: 44,
} as const;

/** Size and line height in points; React Native scales them with the system text size. */
export const type = {
  display: { fontSize: 32, lineHeight: 38, fontWeight: "600" },
  title: { fontSize: 20, lineHeight: 26, fontWeight: "600" },
  subtitle: { fontSize: 16, lineHeight: 22, fontWeight: "600" },
  heading: { fontSize: 14, lineHeight: 20, fontWeight: "600" },
  body: { fontSize: 13, lineHeight: 18, fontWeight: "400" },
  label: { fontSize: 12, lineHeight: 16, fontWeight: "500" },
  caption: { fontSize: 11, lineHeight: 14, fontWeight: "400" },
  overline: { fontSize: 11, lineHeight: 14, fontWeight: "500" },
  mono: { fontSize: 12, lineHeight: 18, fontWeight: "400" },
} as const;

/** Durations in milliseconds. */
export const motion = {
  hover: 90,
  fast: 140,
  hoverOut: 150,
  base: 220,
  slow: 280,
  hold: 700,
  pulse: 1200,
} as const;
