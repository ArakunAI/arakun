import fs from "fs";
import path from "path";

import config from "../app.config";

const push = require("./push/plugin") as { entitlements(bundleId: string): string };

// The list the iPhone's widgets draw is kept in one App Group, which four
// places name: the app's entitlement, the module that writes it, the
// notification service extension that changes it, and the widget target that
// reads it. One that disagrees reads an empty store without a word.
const read = (file: string) => fs.readFileSync(path.join(__dirname, "..", file), "utf8");
const named = (text: string, pattern: RegExp) => pattern.exec(text)?.[1];

describe("the widgets' App Group", () => {
  const groups = (config.ios?.entitlements as Record<string, string[]> | undefined)?.["com.apple.security.application-groups"];

  it("is the app's own", () => {
    expect(groups).toEqual([`group.${config.ios?.bundleIdentifier}`]);
  });

  it.each([
    ["modules/widgets/ios/ArakunWidgetsModule.swift", /static let group = "([^"]+)"/],
    ["modules/push/ios/Shared/WidgetPatch.swift", /public static let group = "([^"]+)"/],
    ["targets/widget/Widgets.swift", /private let group = "([^"]+)"/],
  ])("is what %s names", (file, pattern) => {
    expect(named(read(file), pattern)).toBe(groups?.[0]);
  });

  it.each([
    ["modules/widgets/ios/ArakunWidgetsModule.swift", /static let key = "([^"]+)"/],
    ["modules/push/ios/Shared/WidgetPatch.swift", /public static let key = "([^"]+)"/],
    ["targets/widget/Widgets.swift", /private let key = "([^"]+)"/],
  ])("holds the list under the key %s names", (file, pattern) => {
    expect(named(read(file), pattern)).toBe("snapshot");
  });

  it("is given to the notification service extension", () => {
    expect(push.entitlements(config.ios!.bundleIdentifier!)).toContain(`<string>${groups?.[0]}</string>`);
  });

  it("holds the Live Activity's keys, which its views read as they draw", () => {
    expect(read("modules/push/ios/Shared/LiveUpdate.swift")).toContain("containerURL(forSecurityApplicationGroupIdentifier: WidgetPatch.group)");
  });

  it("is given to the widget target, and not to the watch's", () => {
    const widget = require("../targets/widget/expo-target.config.js")(config);
    expect(widget.entitlements["com.apple.security.application-groups"]).toEqual(groups);
    const watch = require("../targets/watch/expo-target.config.js")(config);
    expect(watch.entitlements["com.apple.security.application-groups"]).toEqual(["group.com.arakun.ios.watch"]);
  });
});
