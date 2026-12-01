# The iOS app

Read the root [AGENTS.md](../AGENTS.md) first; this adds what is true only here. The
full rules are under [The iOS app](../CONTRIBUTING.md#the-ios-app) in CONTRIBUTING.md.

- `ArakunKit` must match `core/src/phone` and `phone/` on the wire: a change to its
  encryption, framing or messages changes every side, and its tests read
  `phone/test/vectors`.
- Pairing credentials stay in the Keychain (`Arakun/Keychain.swift`), never in
  `UserDefaults` or logs.
- Views take colors, fonts and corners from `Arakun/Theme.swift`.
- The `-demo` mode stays behind `#if DEBUG`.

## Before you commit

On macOS with Xcode (`brew install xcodegen`):

```sh
(cd ios/ArakunKit && swift test)
(cd ios && xcodegen generate && xcodebuild build -quiet -project Arakun.xcodeproj \
  -scheme Arakun -destination "generic/platform=iOS Simulator" CODE_SIGNING_ALLOWED=NO)
```

Without a Mac, leave both to CI on the draft and say so in the pull request.
