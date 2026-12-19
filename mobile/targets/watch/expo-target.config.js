// The Apple Watch app, which @bacons/apple-targets adds to the project
// `expo prebuild` generates and embeds in the iOS app. It only draws what the
// phone sends (src/watch/format.ts). Its colors are design/tokens.json's dark
// ones, read here at prebuild: a watch is always dark.
const colors = require("../colors");

/** The tokens the app uses; Palette.swift reads them by their camel-case names. */
const COLORS = ["background", "raised", "border", "text", "text-subtle", "text-faint", "success", "error", "link", "accent", "on-accent"];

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
  colors: { $accent: colors.tokens.color.dark.accent, ...colors.dark(COLORS) },
  // The raccoon, on the screens with nothing else to show.
  images: { mascot: "../../../assets/brand/arakun-small.png" },
  // Shared with the complication (targets/watch-widget), which reads the waiting count (Kept.swift).
  entitlements: { "com.apple.security.application-groups": ["group.com.arakun.ios.watch"] },
});
