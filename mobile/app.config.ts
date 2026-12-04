import type { ExpoConfig } from "expo/config";

// The one app for the web page, iOS and Android (docs/adr/0007). The native
// projects are generated from this by `expo prebuild` and not committed.
//
// The ids are the store apps' own, so the switch reaches people as an update.
// The store icons and the rest of ios/project.yml and android/app come over
// when the stores switch (ARAKUN-1046).
const config: ExpoConfig = {
  name: "Arakun",
  slug: "arakun",
  version: "0.1.0",
  // arakun://pair?link=…, as the current apps take it.
  scheme: "arakun",
  orientation: "default",
  userInterfaceStyle: "automatic",
  // Read from the brand folder, not copied, so the app and the desktop never drift.
  icon: "../assets/brand/arakun.png",
  ios: {
    bundleIdentifier: "com.arakun.ios",
    supportsTablet: true,
  },
  android: {
    package: "com.arakun.app",
  },
  web: {
    // One page: the desktop app and the Worker serve it as files.
    output: "single",
    favicon: "../assets/brand/arakun-small.png",
  },
  plugins: ["expo-router", "expo-font"],
  experiments: {
    typedRoutes: true,
  },
};

export default config;
