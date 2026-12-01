# The Android app

Read the root [AGENTS.md](../AGENTS.md) first; this adds what is true only here. The
full rules are under [The Android app](../CONTRIBUTING.md#the-android-app) in
CONTRIBUTING.md.

- `kit` must match `core/src/phone` and `phone/` on the wire: a change to its
  encryption, framing or messages changes every side, and its tests read
  `phone/test/vectors`.
- Check that a peer's point is on the curve before ECDH, and use each handshake once.
- Pairing credentials stay sealed by the Android Keystore (`CredentialStore.kt`). Keep
  keys, tokens and message contents out of logs.

## Before you commit

With JDK 17 and the Android SDK:

```sh
(cd android && ./gradlew :kit:test :app:testDebugUnitTest :app:lintDebug :app:assembleDebug)
```

Without the SDK, leave it to CI on the draft and say so in the pull request.
