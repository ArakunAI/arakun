// The Apple Watch app's widgets: the session that waits on you and what it
// asks, in the Smart Stack and on the watch face. @bacons/apple-targets embeds
// them in the watch app (targets/watch).
const tokens = require("../../../design/tokens.json");
const share = require("../share");

// The format, what the watch kept and what a widget says of it: the watch app's own files.
share(__dirname, ["Format.swift", "Kept.swift", "WidgetModel.swift"]);

/** @type {import('@bacons/apple-targets/app.plugin').ConfigFunction} */
module.exports = () => ({
  type: "watch-widget",
  name: "ArakunComplication",
  // com.arakun.ios.watchkitapp.widget: inside the watch app's id, as watchOS requires.
  // Not ".complication": Apple's portal says that id is taken.
  bundleIdentifier: ".watchkitapp.widget",
  deploymentTarget: "10.0",
  frameworks: ["SwiftUI", "WidgetKit"],
  colors: { $accent: tokens.color.dark.accent, link: tokens.color.dark.link },
  // The watch app keeps the phone's last list here (targets/watch/Kept.swift).
  entitlements: { "com.apple.security.application-groups": ["group.com.arakun.ios.watch"] },
});
