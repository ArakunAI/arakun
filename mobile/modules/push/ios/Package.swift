// swift-tools-version: 6.0
// The tests of what the notification service extension and the app's module
// share: `swift test` here, on a Mac. The app builds Shared/ through the
// podspec, the extension through the config plugin.
import PackageDescription

let package = Package(
    name: "ArakunPushCore",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [.library(name: "ArakunPushCore", targets: ["ArakunPushCore"])],
    targets: [
        .target(name: "ArakunPushCore", path: "Shared"),
        .testTarget(name: "ArakunPushCoreTests", dependencies: ["ArakunPushCore"], path: "Tests/ArakunPushCoreTests"),
    ]
)
