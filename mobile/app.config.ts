import type { ExpoConfig } from "expo/config";

import { writeGoogleServices } from "./plugins/google-services";

// The one app for the web page, iOS and Android (docs/adr/0007). The native
// projects are generated from this by `expo prebuild` and not committed.
//
// The ids are the store apps' own, so the switch reaches people as an update.
// Notices with the app closed come through modules/push on iOS and Firebase
// on Android (plugins/google-services.js). The Apple Watch app is in targets/.
//
// mobile-release.yml sets the version and the build numbers: the tag's
// version, and a number from the time that only goes up.
const env = process.env;
// One sentence for both plugins that ask for the camera: iOS shows only one.
const CAMERA =
  "Arakun scans the pairing code your computer shows, and takes the photos you send to an agent.";
const ANDROID_PACKAGE = "com.arakun.app";
const googleServicesFile = writeGoogleServices(env, ANDROID_PACKAGE);

const config: ExpoConfig = {
  name: "Arakun",
  slug: "arakun",
  version: env.ARAKUN_VERSION ?? "0.1.0",
  // arakun://pair?link=…, as the native apps before this one took it.
  scheme: "arakun",
  orientation: "default",
  userInterfaceStyle: "automatic",
  // Read from the brand folder, not copied, so the app and the desktop never drift.
  // tools/brand-logo.py draws these. iOS wants the square full and opaque; the
  // desktop's arakun.png is a rounded tile on clear ground.
  icon: "../assets/brand/arakun-mobile.png",
  ios: {
    bundleIdentifier: "com.arakun.ios",
    buildNumber: env.ARAKUN_BUILD ?? "1",
    // What modules/push and modules/crash need, as the SwiftUI app did.
    // Below it, CocoaPods leaves them out without a word.
    deploymentTarget: "17.0",
    // Xcode signs with this team.
    appleTeamId: "V9JGU28UV7",
    supportsTablet: true,
    // The list the Home and Lock Screen widgets draw is kept here
    // (modules/widgets); the notification service extension and the widget
    // target (targets/widget) share it. A person registers the group and each
    // id that uses it at developer.apple.com: CI's key cannot.
    entitlements: {
      "com.apple.security.application-groups": ["group.com.arakun.ios"],
    },
    infoPlist: {
      // The only encryption is HTTPS, the end-to-end encryption and the
      // opening of notices (RFC 8291), from Apple's CryptoKit and @noble,
      // which Apple counts as exempt; it spares each upload the question.
      ITSAppUsesNonExemptEncryption: false,
      // targets/widget/LiveActivity.swift.
      NSSupportsLiveActivities: true,
    },
  },
  android: {
    package: ANDROID_PACKAGE,
    versionCode: Number(env.ARAKUN_VERSION_CODE ?? 1),
    // Without it the launcher puts the icon on white.
    adaptiveIcon: {
      foregroundImage: "../assets/brand/arakun-mobile-foreground.png",
      monochromeImage: "../assets/brand/arakun-mobile-monochrome.png",
      backgroundColor: "#151515",
    },
    ...(googleServicesFile ? { googleServicesFile } : {}),
  },
  web: {
    // One page: the desktop app and the Worker serve it as files.
    output: "single",
    favicon: "../assets/brand/arakun-small.png",
  },
  plugins: [
    "expo-router",
    "expo-font",
    "./plugins/release-signing",
    // The Wear OS app (wear/), built and signed with the phone app.
    "./plugins/wear",
    // Before expo-notifications: mods run last to first, and it takes out a
    // notice icon it was not given.
    "./modules/push/plugin",
    // A development build's token comes from APNs's sandbox; exporting for the
    // App Store signs it for production (src/push/register.ts says which).
    ["expo-notifications", { mode: "development" }],
    // The system's photo picker runs outside the app and asks nothing; only
    // the camera asks.
    [
      "expo-image-picker",
      {
        photosPermission: false,
        microphonePermission: false,
        cameraPermission: CAMERA,
      },
    ],
    // The barcode scanner reads the pairing code; no video, so no microphone.
    [
      "expo-camera",
      {
        cameraPermission: CAMERA,
        microphonePermission: false,
        recordAudioAndroid: false,
        barcodeScannerEnabled: true,
      },
    ],
    // The Apple Watch app and its complication, from targets/ (their
    // expo-target.config.js); they talk to modules/watch.
    "@bacons/apple-targets",
  ],
  experiments: {
    typedRoutes: true,
  },
};

export default config;
