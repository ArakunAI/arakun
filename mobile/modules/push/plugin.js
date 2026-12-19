// Notices with the app closed on iOS: `expo prebuild` adds the notification
// service extension that opens them (ios/Notifications/NotificationService.swift),
// and the Keychain group the app and the extension share for the push keys.
// The extension also gets the App Group the widgets read, to change a
// session's row when its notice comes.
// What the SwiftUI app's project.yml did. Android opens a notice in
// JavaScript (src/push/task.android.ts) and only needs its icon here.
const fs = require("fs");
const path = require("path");
const { AndroidConfig, withAndroidManifest, withDangerousMod, withEntitlementsPlist, withInfoPlist, withXcodeProject } = require("expo/config-plugins");

const TARGET = "Notifications";
const GROUP_KEY = "ArakunKeychainGroup";
const SOURCES = path.join(__dirname, "ios");

/** `<team>.<bundle id>.shared`; the build fills in the team. */
const sharedGroup = (bundleId) => `$(AppIdentifierPrefix)${bundleId}.shared`;

/** The Swift files the extension compiles: its own, and what it shares with the app's module. */
function extensionFiles() {
  const shared = fs.readdirSync(path.join(SOURCES, "Shared")).filter((f) => f.endsWith(".swift"));
  return [
    { from: path.join(SOURCES, "Notifications", "NotificationService.swift"), name: "NotificationService.swift" },
    ...shared.sort().map((f) => ({ from: path.join(SOURCES, "Shared", f), name: f })),
  ];
}

const plist = (entries) =>
  `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyLists-1.0.dtd">
<plist version="1.0">
<dict>
${entries}
</dict>
</plist>
`;

/** The extension's Info.plist. Its versions must be the app's, or App Store Connect refuses the upload. */
function infoPlist(config) {
  const bundleId = config.ios.bundleIdentifier;
  return plist(`	<key>CFBundleDisplayName</key>
	<string>${config.name}</string>
	<key>CFBundleExecutable</key>
	<string>$(EXECUTABLE_NAME)</string>
	<key>CFBundleIdentifier</key>
	<string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>
	<key>CFBundleName</key>
	<string>$(PRODUCT_NAME)</string>
	<key>CFBundlePackageType</key>
	<string>$(PRODUCT_BUNDLE_PACKAGE_TYPE)</string>
	<key>CFBundleShortVersionString</key>
	<string>${config.version}</string>
	<key>CFBundleVersion</key>
	<string>${config.ios.buildNumber}</string>
	<key>${GROUP_KEY}</key>
	<string>${sharedGroup(bundleId)}</string>
	<key>NSExtension</key>
	<dict>
		<key>NSExtensionPointIdentifier</key>
		<string>com.apple.usernotifications.service</string>
		<key>NSExtensionPrincipalClass</key>
		<string>$(PRODUCT_MODULE_NAME).NotificationService</string>
	</dict>`);
}

/** The App Group the app, the extension and the widgets share: the list the widgets draw (Shared/WidgetPatch.swift). */
const appGroup = (bundleId) => `group.${bundleId}`;

function entitlements(bundleId) {
  return plist(`	<key>com.apple.security.application-groups</key>
	<array>
		<string>${appGroup(bundleId)}</string>
	</array>
	<key>keychain-access-groups</key>
	<array>
		<string>${sharedGroup(bundleId)}</string>
	</array>`);
}

/** The app reads the group's name from Info.plist, as the extension does. */
const withGroupName = (config) =>
  withInfoPlist(config, (c) => {
    c.modResults[GROUP_KEY] = sharedGroup(c.ios.bundleIdentifier);
    return c;
  });

/**
 * The app's own group first: a Keychain item written without a group (the
 * session, through expo-secure-store) goes in the first one, where builds
 * from before this kept it. Only the push keys are in the shared group.
 */
const withGroups = (config) =>
  withEntitlementsPlist(config, (c) => {
    const id = c.ios.bundleIdentifier;
    const groups = [`$(AppIdentifierPrefix)${id}`, sharedGroup(id)];
    const kept = (c.modResults["keychain-access-groups"] || []).filter((g) => !groups.includes(g));
    c.modResults["keychain-access-groups"] = [...groups, ...kept];
    return c;
  });

/** The extension's folder in the generated project: its sources, Info.plist and entitlements. */
const withExtensionFiles = (config) =>
  withDangerousMod(config, [
    "ios",
    (c) => {
      const dir = path.join(c.modRequest.platformProjectRoot, TARGET);
      fs.mkdirSync(dir, { recursive: true });
      for (const f of extensionFiles()) fs.copyFileSync(f.from, path.join(dir, f.name));
      fs.writeFileSync(path.join(dir, "Info.plist"), infoPlist(c));
      fs.writeFileSync(path.join(dir, `${TARGET}.entitlements`), entitlements(c.ios.bundleIdentifier));
      return c;
    },
  ]);

/** The extension target, built with the app and embedded in it. */
const withExtensionTarget = (config) =>
  withXcodeProject(config, (c) => {
    const project = c.modResults;
    if (project.pbxTargetByName(TARGET)) return c;
    const bundleId = `${c.ios.bundleIdentifier}.notifications`;
    const files = extensionFiles().map((f) => f.name);

    // A group of its own, at the project's top, so the files are found in ios/Notifications.
    const group = project.addPbxGroup(files, TARGET, TARGET);
    // Shown beside the sources, built by none of the phases.
    for (const f of ["Info.plist", `${TARGET}.entitlements`]) project.addFile(f, group.uuid);
    const main = project.getFirstProject().firstProject.mainGroup;
    project.getPBXGroupByKey(main).children.push({ value: group.uuid, comment: TARGET });

    // `addTarget` also embeds the product in the app; the app builds it first.
    const app = project.getFirstTarget().uuid;
    const target = project.addTarget(TARGET, "app_extension", TARGET, bundleId);
    // The template has no dependency yet, and `addTargetDependency` adds none without these sections.
    const objects = project.hash.project.objects;
    objects.PBXTargetDependency = objects.PBXTargetDependency || {};
    objects.PBXContainerItemProxy = objects.PBXContainerItemProxy || {};
    project.addTargetDependency(app, [target.uuid]);
    project.addBuildPhase(files, "PBXSourcesBuildPhase", "Sources", target.uuid);
    project.addBuildPhase([], "PBXResourcesBuildPhase", "Resources", target.uuid);
    project.addBuildPhase([], "PBXFrameworksBuildPhase", "Frameworks", target.uuid);

    const configs = project.pbxXCBuildConfigurationSection();
    const list = project.pbxXCConfigurationList()[target.pbxNativeTarget.buildConfigurationList];
    for (const { value } of list.buildConfigurations) {
      const settings = configs[value].buildSettings;
      Object.assign(settings, {
        CODE_SIGN_ENTITLEMENTS: `${TARGET}/${TARGET}.entitlements`,
        CODE_SIGN_STYLE: "Automatic",
        DEVELOPMENT_TEAM: c.ios.appleTeamId,
        INFOPLIST_FILE: `${TARGET}/Info.plist`,
        IPHONEOS_DEPLOYMENT_TARGET: "17.0",
        PRODUCT_BUNDLE_IDENTIFIER: bundleId,
        PRODUCT_NAME: `"$(TARGET_NAME)"`,
        SKIP_INSTALL: "YES",
        SUPPORTED_PLATFORMS: `"iphoneos iphonesimulator"`,
        SWIFT_VERSION: "6.0",
        TARGETED_DEVICE_FAMILY: `"1,2"`,
      });
    }
    return c;
  });

/** The raccoon in the status bar, for notices Firebase shows and those the app shows. */
const withNoticeIcon = (config) =>
  withAndroidManifest(
    withDangerousMod(config, [
      "android",
      (c) => {
        const dir = path.join(c.modRequest.platformProjectRoot, "app", "src", "main", "res", "drawable");
        fs.mkdirSync(dir, { recursive: true });
        fs.copyFileSync(path.join(__dirname, "android", "ic_notification.xml"), path.join(dir, "ic_notification.xml"));
        return c;
      },
    ]),
    (c) => {
      const app = AndroidConfig.Manifest.getMainApplicationOrThrow(c.modResults);
      for (const name of ["com.google.firebase.messaging.default_notification_icon", "expo.modules.notifications.default_notification_icon"]) {
        AndroidConfig.Manifest.addMetaDataItemToMainApplication(app, name, "@drawable/ic_notification", "resource");
      }
      return c;
    },
  );

module.exports = (config) => withNoticeIcon(withExtensionTarget(withExtensionFiles(withGroups(withGroupName(config)))));
module.exports.infoPlist = infoPlist;
module.exports.entitlements = entitlements;
module.exports.extensionFiles = extensionFiles;
