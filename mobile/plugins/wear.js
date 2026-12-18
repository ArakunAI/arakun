// Builds the Wear OS app (wear/) as a module of the Android project
// `expo prebuild` generates, so one Gradle run makes both bundles. Play takes
// the watch's bundle in the phone app's listing: same package, same key
// (wear/build.gradle signs it as the app is), its own version code.
const { withGradleProperties, withSettingsGradle } = require("expo/config-plugins");

const INCLUDE = `include ':wear'
project(':wear').projectDir = new File(rootDir, '../wear')`;

/** The template's settings with the wear module; throws when it no longer has what this follows. */
function withWearModule(settings) {
  if (settings.includes("include ':wear'")) return settings;
  if (!settings.includes("include ':app'\n")) {
    throw new Error("wear: prebuild's settings.gradle changed; update mobile/plugins/wear.js");
  }
  return settings.replace("include ':app'\n", `include ':app'\n${INCLUDE}\n`);
}

/**
 * The version wear/build.gradle reads: the phone app's name, and a code one
 * past the phone's, since Play wants every bundle's code different.
 */
function wearProperties(config) {
  const phone = Number(config.android?.versionCode ?? 1);
  return [
    { type: "property", key: "arakunWearVersionName", value: String(config.version) },
    { type: "property", key: "arakunWearVersionCode", value: String(phone + 1) },
  ];
}

module.exports = (config) => {
  config = withSettingsGradle(config, (c) => {
    c.modResults.contents = withWearModule(c.modResults.contents);
    return c;
  });
  return withGradleProperties(config, (c) => {
    const keys = new Set(["arakunWearVersionName", "arakunWearVersionCode"]);
    c.modResults = c.modResults.filter((p) => !(p.type === "property" && keys.has(p.key))).concat(wearProperties(c));
    return c;
  });
};
module.exports.withWearModule = withWearModule;
module.exports.wearProperties = wearProperties;
