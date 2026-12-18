# Watch Apps Implementation Plan

**Goal:** An Apple Watch app and a Wear OS app that list sessions, show a session's recent
transcript, answer its questions, and send prompts by dictation, all through the phone.

**Architecture:** The Expo app turns its link state into a small JSON format
(`src/watch/format.ts`) and moves it through a native module (`modules/watch`) over
WatchConnectivity or the Wearable Data Layer. The watch apps are native (SwiftUI, Compose
for Wear OS) and only draw that format and send back `open`, `close`, `send`, `answer`
and `stop`.

**Spec:** `docs/superpowers/specs/2026-12-16-watch-apps-design.md` · Linear project "Watch apps": ARAKUN-1334 (bridge), ARAKUN-1335 (Apple Watch), ARAKUN-1336 (Wear OS), ARAKUN-1337 (release)

## Global constraints

- The watch never sees a secret, a push key or the session token. `format.ts` drops
  `secret` asks, and a test checks it.
- Every message carries `v: 1`. An unknown `v` shows "Update Arakun on your phone." on
  either side.
- Swift and Kotlin read the fixtures in `mobile/test/watch/`. A change to the format
  changes the fixtures, `format.ts` and both decoders in the same pull request.
- Colors come from `design/tokens.json`: on Apple Watch through the target's config at
  prebuild, on Wear OS through `tools/design-tokens.py`.
- Packages through `npx expo install`, `package-lock.json` with them (`deps` skill).
- Per AGENTS.md: Conventional Commits, one pull request per part, stacked on the
  one before, `Refs` the part's issue. Before each commit:
  `(cd mobile && npm ci && npm run check && npm test)` and `npm run build:web` with
  `dist/` committed if the web build changed.
- iOS and Android builds that need Xcode or the Android SDK are left to CI when they
  can't run here, and the pull request says so.

## Part 1: the bridge (`feat(mobile): add the bridge to a paired watch`)

1. **Fixtures.** `mobile/test/watch/{snapshot,session,commands,replies}.json`, with an
   empty snapshot (signed out), a permission ask, a question with options, a free-text ask
   and a cut 2,000-character entry.
2. **`src/watch/format.ts`** (test first, `format.test.ts`): `snapshot(state)`,
   `session(state, id)`, `readCommand(json)`. Tests: ordering matches `inboxGroups`, at
   most 30 rows, entries are plain text and cut, a secret ask never appears, an unknown
   `v` is refused, and the output equals the fixtures.
3. **`src/watch/bridge.ts`** (`bridge.test.ts` with a fake link): dials a link of its
   own on the first command and lets it go a minute after the last; sends a snapshot
   on change, at most once a second; `open` pushes the session and keeps pushing it
   until `close`; `answer` goes through `src/lib/reply.ts` and replies `ok`, `offline`
   or `taken`; `send` waits for the computer; `stop` sends `cancel`. Sign-out sends
   the empty snapshot.
4. **`modules/watch`**: `expo-module.config.json` for apple and android. iOS:
   `WatchModule.swift` activates `WCSession`, keeps messages that arrive before
   JavaScript asks, and holds each reply handler by id. Android: `WatchModule.kt` and
   `WatchListenerService.kt` (`WearableListenerService`, messages on `/arakun/cmd`, a
   `DataItem` at `/arakun/snapshot`), starting the headless task `ArakunWatch` for each
   command. `src/watch/start.ts` listens on both; `index.ts` loads it as early as the
   push task, and `start.web.ts` does nothing.
5. **Check on a device**: how long iOS takes from a watch message to `bridge.ts`
   replying, with the app closed. Write the number in the issue. If it is over 20 s,
   keep the command and reply `{ "ok": false, "why": "later" }`, and add `later` to the
   format.
6. **Docs**: `mobile/README.md` (the folders), `mobile/AGENTS.md` (the format and its
   fixtures change together), `docs/privacy.md` (the watch).

## Part 2: the Apple Watch app (`feat(mobile): add the apple watch app`)

1. `npx expo install @bacons/apple-targets`; add it to `app.config.ts` plugins with
   `targets/watch/expo-target.config.js` (type `watch`, bundle id
   `com.arakun.ios.watchkitapp`, deployment target 10.0).
2. `targets/watch/`: `ArakunWatchApp.swift`, `Phone.swift` (the `WCSession` side:
   reads the application context, sends commands and waits for the phone's reply),
   `Format.swift` (`Codable` types for the format), `Kept.swift` (what stays between
   launches), `SessionsView.swift`, `SessionView.swift` (a `TextField` for the reply,
   which offers dictation, Scribble and the keyboard), `Strings.swift` and
   `Palette.swift`, whose color sets the target's config makes from
   `design/tokens.json` at prebuild.
3. The complication: `targets/watch-widget`, a WidgetKit extension embedded in the
   watch app, showing the count of sessions that need the person, which the app writes
   to the App Group they share.
4. Tests: `targets/Package.swift` builds the pure files (`Format.swift`, `Kept.swift`,
   `Strings.swift`) and `targets/watch-tests` checks them against every fixture. It
   runs in CI's Mac job next to the push module's `swift test`.
5. Check: `npx expo prebuild --no-install` makes the target; the iOS build in CI passes.

## Part 3: the Wear OS app (`feat(mobile): add the wear os app`)

1. `mobile/wear/`: a Gradle module (`com.android.application`, package
   `com.arakun.app`, `minSdk` 30), Compose for Wear OS with `ScalingLazyColumn`. The
   Compose and serialization compiler plugins come at the project's Kotlin version,
   as `expo-modules-core` adds Compose's. The launcher icon is copied from
   `assets/brand` at build time.
2. `plugins/wear.js`: adds `include ':wear'` to `settings.gradle` and points it at
   `../wear`, and writes the version into `gradle.properties` (the phone's name, its
   code plus one). `wear/build.gradle` signs as the app does. Test:
   `plugins/wear.test.js`.
3. `Phone.kt` (the Data Layer side: data items at `/arakun/snapshot` and
   `/arakun/session`, commands to `/arakun/cmd`, replies on `/arakun/reply` by
   `rid`), `PhoneListenerService.kt`, `Format.kt` (`kotlinx.serialization`),
   `Kept.kt`, `Screens.kt` with the reply by `RemoteInput` (voice, then keyboard),
   `Strings.kt`, and `src/main/res/values/tokens.xml`, which `tools/design-tokens.py`
   now also writes.
4. The Tile: `SessionsTileService.kt`, the count of sessions that need the person.
5. Tests: JVM unit tests that decode every fixture. CI's Android build runs
   `:wear:testDebugUnitTest` and builds `:wear:bundleRelease` next to the app.
6. Check: `npx expo prebuild --no-install`; `./gradlew :wear:assembleDebug` where the
   SDK is present, CI otherwise.

## Part 4: release (`ci(mobile): ship the watch apps to the stores`)

1. `mobile-release.yml`, iOS: a provisioning profile for the watch bundle id and the
   complication. The watch app is embedded, so the upload is unchanged otherwise.
2. `mobile-release.yml`, Android: build `:wear:bundleRelease` and upload it to the same
   alpha track as a second bundle. Its version code is the phone's plus one, so the two
   never collide.
3. The store listings: the watch screenshots, and the line that the Wear OS app needs
   the phone. These are done by a person, so the issue lists them as a checklist.
4. Docs: `mobile/README.md` (running the watch apps on simulators) and
   `release-notes/` when it ships.

## Review focus

1. **No secret reaches the watch.** Test: `format.test.ts` "drops a secret ask".
2. **The app closed when the watch asks.** The device check in part 1, step 5.
3. **An answer someone already gave elsewhere.** The watch shows `taken`, not an error.
   Test: `bridge.test.ts` "reports taken".
4. **Sign-out erases the watch.** Test: `bridge.test.ts` "sends the empty snapshot
   on sign-out", and both watch apps clear their store when they get it.
