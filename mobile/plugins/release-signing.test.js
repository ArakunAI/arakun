// The Android release build is signed with the upload key when the release
// workflow passes it, and a template that changed stops prebuild instead of
// shipping a bundle signed with the debug key.
const { withUploadKey } = require("./release-signing");

// What `expo prebuild` writes in android/app/build.gradle for SDK 58.
const TEMPLATE = `    signingConfigs {
        debug {
            storeFile file('debug.keystore')
            storePassword 'android'
            keyAlias 'androiddebugkey'
            keyPassword 'android'
        }
    }
    buildTypes {
        debug {
            signingConfig signingConfigs.debug
        }
        release {
            // Caution! In production, you need to generate your own keystore file.
            // see https://reactnative.dev/docs/signed-apk-android.
            signingConfig signingConfigs.debug
            minifyEnabled enableMinifyInReleaseBuilds
        }
    }`;

describe("release signing", () => {
  it("adds a release config from the upload key's properties and uses it for release builds", () => {
    const out = withUploadKey(TEMPLATE);
    expect(out).toContain("storeFile file(findProperty('uploadStoreFile'))");
    expect(out).toContain("keyAlias findProperty('uploadKeyAlias')");
    expect(out).toContain("signingConfig findProperty('uploadStoreFile') ? signingConfigs.release : signingConfigs.debug");
    // Debug builds keep the debug key.
    expect(out).toMatch(/debug \{\n\s+signingConfig signingConfigs\.debug/);
  });

  it("changes nothing a second time", () => {
    const once = withUploadKey(TEMPLATE);
    expect(withUploadKey(once)).toBe(once);
  });

  it("stops when the template no longer has what it replaces", () => {
    expect(() => withUploadKey(TEMPLATE.replace("signingConfigs {", "signing {"))).toThrow(/release-signing/);
  });
});
