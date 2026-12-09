// Signs the Android release build with the upload key, as android/app does:
// prebuild's template signs it with the debug key. The key comes in as the
// Gradle properties android-release.yml and mobile-release.yml pass
// (ORG_GRADLE_PROJECT_upload*), so no password is in a file. Without them, a
// local release build keeps the debug key, to try on a phone.
const { withAppBuildGradle } = require("expo/config-plugins");

const RELEASE_CONFIG = `
        release {
            if (findProperty('uploadStoreFile')) {
                storeFile file(findProperty('uploadStoreFile'))
                storePassword findProperty('uploadStorePassword')
                keyAlias findProperty('uploadKeyAlias')
                keyPassword findProperty('uploadKeyPassword')
            }
        }`;

/** The template's text with the release signing in it; throws when the template no longer has what it replaces. */
function withUploadKey(gradle) {
  if (gradle.includes("findProperty('uploadStoreFile')")) return gradle;
  const debugConfig = /(signingConfigs \{\n\s+debug \{[^}]*\})/;
  const releaseUse = /(release \{\n(?:\s*\/\/[^\n]*\n)*\s*)signingConfig signingConfigs\.debug/;
  if (!debugConfig.test(gradle) || !releaseUse.test(gradle)) {
    // A template that changed must not ship a bundle signed with the debug key.
    throw new Error("release-signing: prebuild's app/build.gradle changed; update mobile/plugins/release-signing.js");
  }
  return gradle
    .replace(debugConfig, `$1${RELEASE_CONFIG}`)
    .replace(releaseUse, "$1signingConfig findProperty('uploadStoreFile') ? signingConfigs.release : signingConfigs.debug");
}

module.exports = (config) =>
  withAppBuildGradle(config, (c) => {
    c.modResults.contents = withUploadKey(c.modResults.contents);
    return c;
  });
module.exports.withUploadKey = withUploadKey;
