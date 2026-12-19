// swift-tools-version: 6.0
// The watch app's pure Swift, checked on a Mac without a watch: reading the
// format the phone writes (src/watch/format.ts) against test/watch, and what
// the watch keeps between launches. The app's own target compiles the same
// files (targets/watch, through @bacons/apple-targets); this package only
// tests them.
import PackageDescription

let package = Package(
    name: "ArakunWatchFormat",
    platforms: [.macOS(.v14)],
    targets: [
        .target(
            name: "WatchFormat",
            path: "watch",
            // What prebuild writes into the folder (ignored by git); an asset
            // catalog would otherwise be a resource, which needs Xcode's actool.
            exclude: ["Assets.xcassets", "Info.plist"],
            sources: ["Format.swift", "Kept.swift", "Model.swift", "Strings.swift", "WidgetModel.swift"]
        ),
        .testTarget(name: "WatchFormatTests", dependencies: ["WatchFormat"], path: "watch-tests"),
    ]
)
