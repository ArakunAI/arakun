// The iPhone's Home and Lock Screen widgets, the sessions that need you and
// what they ask, and the Live Activity (LiveActivity.swift). @bacons/apple-targets adds the target to the project `expo
// prebuild` generates and embeds it in the iOS app. It draws the list the app
// keeps in their App Group (modules/widgets), which a notice changes with the
// app closed (modules/push, WidgetPatch.swift).
const colors = require("../colors");
const { images } = require("../images");
const share = require("../share");

// The format and what a widget says of it: the watch app's own files.
// The Live Activity opens its own updates: the push module's files.
const PUSH = ["Bytes", "JSON", "Keychain", "LiveAttributes", "LiveUpdate", "NoticeAsk", "WebPush", "WidgetPatch"];
share(__dirname, ["Format.swift", "WidgetModel.swift", ...PUSH.map((f) => `modules/push/ios/Shared/${f}.swift`)]);

// The Live Activity's logo: the bare raccoon on the island's black, the app
// icon on the Lock Screen, which can be light.
images(__dirname, { raccoon: ["raccoon.svg", 24], appIcon: ["arakun.svg", 20] });

/** The tokens the widgets use, in light and dark; Widgets.swift reads them by their camel-case names. */
const COLORS = ["background", "text", "text-subtle", "border", "error", "link", "accent"];

/** @type {import('@bacons/apple-targets/app.plugin').ConfigFunction} */
module.exports = (config) => ({
  type: "widget",
  name: "ArakunHome",
  displayName: config.name,
  // com.arakun.ios.widget
  bundleIdentifier: ".widget",
  deploymentTarget: "17.0",
  frameworks: ["SwiftUI", "WidgetKit", "ActivityKit"],
  colors: { $accent: colors.both(["accent"]).accent, $widgetBackground: colors.both(["background"]).background, ...colors.both(COLORS) },
  // The app's group, where it keeps the list (app.config.ts).
  entitlements: { "com.apple.security.application-groups": config.ios.entitlements["com.apple.security.application-groups"] },
});
