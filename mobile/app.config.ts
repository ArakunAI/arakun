import type { ExpoConfig } from "expo/config";

// The one app for the web page, iOS and Android (docs/adr/0007). The native
// projects are generated from this by `expo prebuild` and not committed.
//
// The ids are the store apps' own, so the switch reaches people as an update.
// What only the store apps do (notices with the app closed, the photo picker)
// comes over with ARAKUN-1045, before the stores switch (ARAKUN-1046).
//
// mobile-release.yml sets the version and the build numbers, as
// ios-release.yml and android-release.yml do for the current apps: the tag's
// version, and a number from the time that only goes up, so one app's build
// never repeats the other's.
const env = process.env;

const config: ExpoConfig = {
  name: "Arakun",
  slug: "arakun",
  version: env.ARAKUN_VERSION ?? "0.1.0",
  // arakun://pair?link=…, as the current apps take it.
  scheme: "arakun",
  orientation: "default",
  userInterfaceStyle: "automatic",
  // Read from the brand folder, not copied, so the app and the desktop never drift.
  icon: "../assets/brand/arakun.png",
  ios: {
    bundleIdentifier: "com.arakun.ios",
    buildNumber: env.ARAKUN_BUILD ?? "1",
    // Xcode signs with this team, as ios/project.yml has it.
    appleTeamId: "V9JGU28UV7",
    supportsTablet: true,
  },
  android: {
    package: "com.arakun.app",
    versionCode: Number(env.ARAKUN_VERSION_CODE ?? 1),
  },
  web: {
    // One page: the desktop app and the Worker serve it as files.
    output: "single",
    favicon: "../assets/brand/arakun-small.png",
  },
  plugins: ["expo-router", "expo-font", "./plugins/release-signing"],
  experiments: {
    typedRoutes: true,
  },
};

export default config;
