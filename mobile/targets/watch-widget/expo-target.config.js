// The Apple Watch app's complication: how many sessions wait on you, on the
// watch face. @bacons/apple-targets embeds it in the watch app (targets/watch).
const tokens = require("../../../design/tokens.json");

/** @type {import('@bacons/apple-targets/app.plugin').ConfigFunction} */
module.exports = () => ({
  type: "watch-widget",
  name: "ArakunComplication",
  // com.arakun.ios.watchkitapp.widget: inside the watch app's id, as watchOS requires.
  // Not ".complication": Apple's portal says that id is taken.
  bundleIdentifier: ".watchkitapp.widget",
  deploymentTarget: "10.0",
  frameworks: ["SwiftUI", "WidgetKit"],
  colors: { $accent: tokens.color.dark.accent },
  // The watch app writes the count here (targets/watch/Kept.swift).
  entitlements: { "com.apple.security.application-groups": ["group.com.arakun.ios.watch"] },
});
