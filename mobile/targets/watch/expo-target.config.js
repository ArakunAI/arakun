// The Apple Watch app, which @bacons/apple-targets adds to the project
// `expo prebuild` generates and embeds in the iOS app. It only draws what the
// phone sends (src/watch/format.ts). Its colors are design/tokens.json's dark
// ones, read here at prebuild: a watch is always dark.
const tokens = require("../../../design/tokens.json");

const dark = tokens.color.dark;

/** "#rrggbb", or rgba() for ["#rrggbb", alpha], as the plugin's color sets read them. */
function css(value) {
  if (!Array.isArray(value)) return value;
  const [hex, alpha] = value;
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${n >> 16}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

/** The tokens the app uses, by the name Palette.swift reads. */
const COLORS = ["background", "raised", "border", "text", "text-subtle", "text-faint", "success", "error", "link", "accent", "on-accent"];
const camel = (name) => name.replace(/-(\w)/g, (_, c) => c.toUpperCase());

/** @type {import('@bacons/apple-targets/app.plugin').ConfigFunction} */
module.exports = (config) => ({
  type: "watch",
  name: "ArakunWatch",
  displayName: config.name,
  // com.arakun.ios.watchkitapp
  bundleIdentifier: ".watchkitapp",
  deploymentTarget: "10.0",
  icon: "../../../assets/brand/arakun-mobile.png",
  frameworks: ["WatchConnectivity", "WidgetKit"],
  colors: { $accent: css(dark.accent), ...Object.fromEntries(COLORS.map((n) => [camel(n), css(dark[n])])) },
  // The raccoon, on the screens with nothing else to show.
  images: { mascot: "../../../assets/brand/arakun-small.png" },
  // Shared with the complication (targets/watch-widget), which reads the waiting count (Kept.swift).
  entitlements: { "com.apple.security.application-groups": ["group.com.arakun.ios.watch"] },
});
