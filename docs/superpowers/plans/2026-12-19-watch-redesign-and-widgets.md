# Watch Redesign and Widgets Implementation Plan

**Goal:** A redesigned Apple Watch app, then Wear OS app, that can also send quick
replies, answer a permission from the list, start a session and switch computers; and
widgets on the Apple Watch, the iPhone, the Android home screen and a Wear OS Tile
that name the session that waits.

**Architecture:** The phone app stays the only place with the protocol. It writes the
watch format's snapshot (`src/watch/format.ts`) to the watch as before, and now also
to storage its own widgets read (`src/widgets`, `modules/widgets`). A notice patches
one row of it. Watch apps and widgets only draw that JSON.

**Spec:** `docs/superpowers/specs/2026-12-19-watch-redesign-and-widgets-design.md` ·
mockups `artifacts/watch-and-widgets.html` · Linear project "Watch apps: redesign and
widgets": ARAKUN-1369 (format and bridge), ARAKUN-1370 (Apple Watch app), ARAKUN-1372
(Apple Watch widgets), ARAKUN-1373 (iPhone widgets), ARAKUN-1374 (Android widget),
ARAKUN-1371 (Wear OS app and Tile).

## Global constraints

- `WATCH_V` stays 1. Every format addition is optional; the fixtures in
  `mobile/test/watch`, `format.ts`, `Format.swift` and `Format.kt` change in the same
  pull request.
- No secret, push key or session token reaches a watch or a widget's storage.
- Nothing a view shows is computed in the view: groups, lines, relative time and the
  widget model are pure functions with tests, because no watch or widget can be run
  on this Mac (no Xcode, no Android SDK).
- `swift test` here needs the testing macro loaded by hand (Command Line Tools only);
  CI's Mac job runs it as it is.
- Colors from `design/tokens.json` only; words in `Strings.swift` / `Strings.kt`,
  drafted with `ui-copy`.
- Per AGENTS.md: one pull request per part, stacked as listed, Conventional Commits,
  `(cd mobile && npm ci && npm run check && npm test && npm run build:web)` before
  each commit that changes the app, `dist/` committed when it changed.
- A part that changes what runs on a watch ends with "what to try on the wrist" in
  its pull request, and the issue stays open until the user has tried it.
- Part 2 rebases on the fix for the watch stuck on "Sign in on your phone" (branch
  `fix/ios-notifications-watch-sign-in-stuck`) once that lands.

## Part 1: the format and the bridge

`feat(mobile): let the watch start sessions, switch computers and answer from the list`

1. **Fixtures.** `snapshot.json` gains `label`, `places`, `computers` and a row with
   `call`; `session.json`'s options gain `kind`; `commands.json` gains `answer` with
   `choice`, `start`, `computers`, `pick`; `replies.json` gains `{ "ok": true, "id":
   "s9" }`. A new `snapshot-v1-old.json` keeps today's snapshot, to prove old data
   still reads.
2. **`src/watch/format.ts`** (test first): `snapshot()` takes the picked computer's
   label and optional computers, writes `places` (12 at most) and a row's `call` for a
   permission; `watchSession()` writes an option's `kind`; `readCommand()` reads the
   four new commands and refuses `answer` with both `option` and `choice`. A
   `widgetSnapshot()` is `snapshot()` without `places` and `computers`.
3. **`src/watch/bridge.ts`** (`bridge.test.ts`, the fake link): `answer` with `choice`
   opens the session, waits for its permission with that `call`, answers with the
   `allow_once` or `reject_once` option through `replyFromNotice`, then closes it;
   `taken` when the request is gone or has no such option. `start` sends `start`,
   waits for the `started` event and replies with its id. `computers` calls
   `deps.computers()` and posts. `pick` calls `deps.pick(label)`, releases the link,
   dials again and posts; `gone` for an unknown label. `BridgeDeps` gains `computers`
   and `pick`; `start.ts` gives them (`AccountSession.call(machines)`,
   `pick` from `src/account/picked.ts`).
4. **Readers.** `Format.swift` and `Format.kt`: the new optional fields, the new
   commands' JSON, the reply's `id`. `FormatTests.swift` and `FormatTest.kt` read
   every fixture, the old snapshot included.
5. **Check:** `npm run check && npm test` in `mobile`; `swift test` in
   `mobile/targets`; the Kotlin tests in CI.

## Part 2: the Apple Watch app

`feat(mobile): redesign the apple watch app` · on part 1

1. **Pure Swift first** (`targets/watch/Model.swift`, tests in `watch-tests`):
   `groups(snapshot)` (needs you, working, done), `line(row, now)` (the ask, the
   error, or project and age), `age(seconds)`, `mainOption(ask)`, the quick replies.
2. **`Palette.swift`** and the target's config: add `link` and `border`; the status
   colors become the phone's (working is `link`, needs you is `accent`, failed is
   `error`, done has no mark).
3. **`StatusMark.swift`**: the dot and the pulsing ring; still with Reduce Motion and
   with `isLuminanceReduced`.
4. **`SessionsView.swift`**: sections with counts, card rows, `.swipeActions` (Allow,
   Deny) on a row with `call`, the toolbar's **+** and the computer's name, the faded
   list with its age and **Try again** when the phone is out of reach, the empty and
   offline states with their action.
5. **`SessionView.swift`**: bubbles, plain agent text, faint tool lines, the working
   line, the ask card with the main option first, a bottom bar with **Reply** and
   **Stop**, `.confirmationDialog` for Stop, `.handGestureShortcut(.primaryAction)` on
   the main button behind `#available(watchOS 11, *)`, haptics through
   `WKInterfaceDevice`.
6. **`ReplySheet.swift`**: `TextFieldLink` for **Dictate…**, then the quick replies.
7. **`NewSessionView.swift`** and **`ComputersView.swift`**: the places, then the
   prompt, then the new session by the reply's id; the computers with their marks.
8. **`Phone.swift`**: one `Phone.shared` made in the app's `init`, so WatchConnectivity
   is up on a background launch too; `didReceiveUserInfo` takes a snapshot as
   `didReceiveApplicationContext` does.
9. **`Strings.swift`**: every new word, checked against `GLOSSARY.md`.
10. **Check:** `swift test` in `mobile/targets`; `npx expo prebuild --no-install -p
    ios` writes the target; CI's iOS job builds it. On the wrist: the list's groups,
    a swipe to allow, a quick reply, Stop, a new session, a computer switch,
    Always-On.

## Part 3: the Apple Watch widgets

`feat(mobile): name the waiting session in the apple watch widgets` · on part 2

1. **`targets/watch/WidgetModel.swift`** (from a snapshot: the count, the first
   waiting session, the working count, the relevance, the URL), with tests against the
   fixtures, a signed-out snapshot and an empty one. `targets/share.js` copies it,
   `Format.swift` and `Kept.swift` into the widget target at prebuild; the plugin's
   `_shared` folder would link them into the iOS app too.
2. **`watch-widget/Complication.swift`**: reads the kept snapshot through `Kept`
   (the duplicated group and key go), the rectangular card with title and ask,
   the count shapes, `TimelineEntryRelevance` from the model, `.widgetURL`.
3. **Deep link**: `arakun://s/<id>`; the watch target's config declares the scheme and
   `ArakunWatchApp` opens that session with `.onOpenURL`.
4. **`modules/watch/ios/WatchLink.swift`**: `transferCurrentComplicationUserInfo` when
   the model's count or first session changes, kept track of natively so a snapshot
   that only moved its time sends nothing.
5. **Check:** `swift test`; CI's iOS job. On the wrist: add the widget to the Smart
   Stack and a face, make a session wait, tap it.

## Part 4: the iPhone widgets

`feat(mobile): add home and lock screen widgets on iphone` · on part 3

1. **`src/widgets/feed.ts`** (test first, a fake link and a fake module): writes
   `widgetSnapshot()` on change, at most once a second; the empty one on sign-out;
   posts to the watch as well. `feed.web.ts` does nothing. `index.ts` starts it after
   the watch bridge.
2. **`src/widgets/patch.ts`** and fixtures `test/watch/patch-*.json`: a notice applied
   to a snapshot (`input`, `error`, `done`, a session not in the list, a signed-out
   snapshot, which stays empty).
3. **`modules/widgets`**: `expo-module.config.json`, `index.ts`
   (`set(json)`, null on the web), iOS `ArakunWidgetsModule.swift` (the group's
   defaults, `WidgetCenter.shared.reloadAllTimelines()`), its podspec, and a line in
   `modules/podspecs.test.ts`.
4. **The notice.** `modules/push/ios/Shared/WidgetPatch.swift` does `patch.ts` in
   Swift with the same fixtures (`swift test` in `modules/push/ios`);
   `NotificationService.swift` calls it after it opens a notice and reloads the
   timelines. `modules/push/plugin.js` gives the extension the App Group.
5. **`targets/widget/`**: `expo-target.config.js` (type `widget`,
   `com.arakun.ios.widget`, iOS 17, the token colors for light and dark, the group),
   `Widgets.swift` (small, medium, inline, circular, rectangular over
   `WidgetModel`), `.privacySensitive()` on titles and asks, `Link` per row.
   `app.config.ts` gives the app the group entitlement.
6. **Docs:** `mobile/README.md`, `mobile/AGENTS.md` (the widgets read the watch
   format; the patch has two halves), `docs/privacy.md`, and the comment in
   `mobile-release.yml` that lists the ids and groups a person registers.
7. **Check:** Jest, both `swift test`s, CI's iOS job. Then the person registers the
   group and the widget's id; the release archive is the proof. On the phone: add
   each shape, make a session wait with the app closed, tap a row.

## Part 5: the Android home screen widget

`feat(mobile): add the android home screen widget` · on part 4

1. **`modules/widgets/android`**: `ArakunWidgetsModule.kt` (`set` writes preferences
   and broadcasts an update), `WidgetModel.kt` (the Kotlin of `WidgetModel.swift`,
   unit tests against the fixtures), `SessionsWidget.kt` (an `AppWidgetProvider`
   drawing `RemoteViews` with up to five rows, each a `PendingIntent` for
   `arakun://s/<id>`), its layout, `appwidget-provider` and manifest entry.
2. **`tools/design-tokens.py`**: writes the module's `values/tokens.xml` and
   `values-night/tokens.xml`; `--check` covers them.
3. **`src/push/task.android.ts`**: applies `patch()` to the kept snapshot, hands it to
   the module and posts it to the watch, so the Tile follows a notice.
4. **CI:** the Android job runs the module's unit tests next to `:wear:testDebugUnitTest`.
5. **Check:** Jest, `tools/design-tokens.py --check`, CI's Android job. On the phone:
   add the widget, resize it, tap a row.

## Part 6: the Wear OS app and Tile

`feat(mobile): redesign the wear os app and its tile` · on part 1, after part 2 is
approved on the wrist

1. **`Model.kt`** with tests: the Kotlin of part 2's pure functions.
2. **`Screens.kt`** split into `SessionsScreen.kt`, `SessionScreen.kt`,
   `ReplyScreen.kt`, `NewSessionScreen.kt`, `ComputersScreen.kt`: the same groups,
   marks, ask card, quick replies and states in Wear Compose Material 3, with
   swipe-to-reveal for Allow and Deny and rotary scrolling as today.
3. **`SessionsTileService.kt`**: the count, the first waiting session and **Open**,
   which starts `MainActivity` on that session.
4. **`Strings.kt`**: the new words, the same as `Strings.swift`.
5. **Check:** CI's Android job (build, `:wear:testDebugUnitTest`). On the wrist: the
   same list as part 2, and the Tile.

## Later, if widgets prove too stale

- A background refresh on the phone (`expo-background-task`): the system decides when
  it runs, so measure before promising anything.
- The computer pushing the list (the spec's approach 3).
