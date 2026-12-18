// The Wear OS app (wear/) builds as a module of the generated Android
// project, with the phone app's version, which Play needs on both bundles.
const { withWearModule, wearProperties } = require("./wear");

// The end of what `expo prebuild` writes in android/settings.gradle for SDK 58.
const SETTINGS = `rootProject.name = 'Arakun'

expoAutolinking.useExpoVersionCatalog()

include ':app'
includeBuild(expoAutolinking.reactNativeGradlePlugin)
`;

describe("the wear module", () => {
  it("includes wear/ from beside the generated project", () => {
    const out = withWearModule(SETTINGS);
    expect(out).toContain("include ':wear'");
    expect(out).toContain("project(':wear').projectDir = new File(rootDir, '../wear')");
  });

  it("adds it once, also when prebuild runs again", () => {
    expect(withWearModule(withWearModule(SETTINGS))).toBe(withWearModule(SETTINGS));
  });

  it("stops prebuild when the template no longer includes the app", () => {
    expect(() => withWearModule("rootProject.name = 'Arakun'\n")).toThrow(/settings.gradle changed/);
  });
});

describe("the wear app's version", () => {
  it("is the phone app's name, with the code after the phone's", () => {
    expect(wearProperties({ version: "1.4.0", android: { versionCode: 1765900000 } })).toEqual([
      { type: "property", key: "arakunWearVersionName", value: "1.4.0" },
      { type: "property", key: "arakunWearVersionCode", value: "1765900001" },
    ]);
  });

  it("starts at 2 without a release's numbers", () => {
    expect(wearProperties({ version: "0.1.0" })[1].value).toBe("2");
  });
});
