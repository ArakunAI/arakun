# The Expo app

Read the root [AGENTS.md](../AGENTS.md) first; this adds what is true only here. The
app is the iOS and Android app, and the page browsers get: its web export in `dist/`,
which the desktop app embeds and the Worker in `cloud/` serves
([the decision](../docs/adr/0007-one-expo-app-for-web-ios-and-android.md)).

- **`dist/` is built and committed.** After a change to the app, run
  `npm run build:web` and commit `dist/` with it; `tools/check-dist.sh` (CI) fails while
  it is stale. A new route in `src/app` also goes in `PAGE_ROUTES` in
  `core/src/phone/mod.rs` and `cloud/src/teams-router.ts`, so a reload on it gets the
  page; a test in core fails until it does.

- **Check the docs for this SDK, not memory.** Expo changes its APIs with every SDK.
  Read the major version of `expo` in `package.json` and use the docs for that version
  (`https://docs.expo.dev/versions/v<major>.0.0/`).
- **Add packages with `npx expo install <package>`**, which picks the versions this
  SDK supports, and commit `package-lock.json` with them.
- **`src/lib` is the phone's protocol and model** (`e2e.js`, `relay.js`, `link.ts`,
  `model.ts`, `account.ts` and the rest). Its encryption must match `core/src/phone`
  byte for byte; the tests read the vectors in `test/vectors`.
- **Some of `src/lib` reads a browser's globals** (`localStorage`, `document`,
  `location`, `navigator`, `WebSocket`): `relay.js`, `token.ts`, `drafts.ts`, `link.ts`,
  `sealed.ts`, `pair.ts`, `push.ts`, `account.ts`, `start.ts`, `sessions.ts`,
  `artifacts.ts`, `beta.ts`. On the web they run as they are; they need a native
  file each before a native screen calls them. Their tests ask for
  `@jest-environment ./src/lib/page-environment.js`, which adds those globals to the
  native test environment. The relay link has its native files: `src/account/relay.ts`
  passes `createLink` a `dial` (the socket, with the session in its header) and a
  `visibility` (`AppState`), and `src/account/protocol.ts` gives Hermes
  `crypto.getRandomValues` before `relay.js` loads. The link's local mode (the page
  served by the computer itself) is web only.
- **`src/account` is how the app signs in**: on iOS and Android, GitHub's device flow
  or a mailed code, a session token sent as `Authorization: Bearer` to the account host
  only, kept by `expo-secure-store`. Requests go through `network.ts`, which follows no
  redirect and keeps no cookie or cache; never send the session another way. On the web
  the session is the account host's HttpOnly cookie, which no script reads: the `.web`
  files sign in through the host's own pages, send the cookie to the page's origin only
  (`network.web.ts`) and ask `/me` whether it stands.
- **Notices** (`src/push`, `modules/push`): iOS opens a notice in the notification
  service extension, which runs no JavaScript, so the Swift in
  `modules/push/ios/Shared` must read a notice and its `ask` as `src/push/notice.ts`
  and `webpush.ts` do; change both together. `swift test` in `modules/push/ios`
  runs on CI's Mac. Android opens a notice in JavaScript (`task.android.ts`), which
  `index.ts` loads before anything else. Push keys stay in the Keychain group the
  extension shares, or the Keystore; never in a log. Android needs the four
  `ARAKUN_FCM_*` variables at prebuild (`plugins/google-services.js`), or it has no
  notices.
- **The Live Activity** (`targets/widget/LiveActivity.swift`, `modules/push/live.ts`)
  opens a sealed update while it draws, when iOS keeps the Keychain from it. Its keys
  are a pair of their own in the App Group (`modules/push/ios/Shared/LiveUpdate.swift`);
  the notices' keys never go there. The widget target gets the push module's Swift
  copied in too (`targets/share.js`), and the logo from `assets/brand` as small vectors
  (`targets/images.js`): iOS may not start an activity whose image is larger than its
  place. What an update says is in `test/live`:
  `core/src/phone/live.rs` writes it, and `src/live/live.ts` only the first one.
- **The watch apps** draw only what `src/watch/format.ts` writes, and send only the
  commands it reads ([the spec](../docs/superpowers/specs/2026-12-16-watch-apps-design.md),
  and [what was added](../docs/superpowers/specs/2026-12-19-watch-redesign-and-widgets-design.md)).
  The protocol, the encryption and the model stay here. The Swift and Kotlin read the
  same fixtures in `test/watch`: a change to the format changes the fixtures,
  `format.ts` and every reader of it together, and a breaking one bumps `WATCH_V`.
  Never send the watch a secret, a push key or the session. The Apple Watch app is in
  `targets/` (`@bacons/apple-targets`): prebuild writes each target's
  `Assets.xcassets` and `Info.plist` there (ignored), and `swift test` in `targets/`
  checks its pure Swift. A widget target gets the Swift it shares with the watch app
  copied into its `Shared` folder at prebuild (`targets/share.js`, ignored too): edit
  the file in `targets/watch`. The Wear OS app is `wear/`, which `plugins/wear.js` builds as
  a module of `android/`, signed with the phone app's key (the Data Layer needs it).
  Its colors come from `tools/design-tokens.py` (`res/values/tokens.xml`); its tests
  run in CI's Android job.
- **The phone's widgets** (`targets/widget`, `modules/widgets`, `src/widgets`) draw the
  watch format's snapshot, which the app keeps while it runs (`feed.ts`): on iOS in the
  App Group `group.com.arakun.ios`, on Android in the app's own preferences, where the
  home screen widget (`modules/widgets/android`, `RemoteViews`) reads it. Its
  `WidgetModel.kt` says what `targets/watch/WidgetModel.swift` says, and its unit tests
  read `test/watch` too: change the two together. Its colors come from
  `tools/design-tokens.py`, light and dark. With the app closed a notice changes its
  session's row: Android in JavaScript (`patch.ts`, from `src/push/task.android.ts`,
  which hands the list to the Wear OS Tile too), iOS in the notification service
  extension (`modules/push/ios/Shared/WidgetPatch.swift`); the two read
  `test/watch/patch.json`, so change them together. Four places name the group, and `modules/groups.test.ts`
  fails when one differs. A new id that uses an App Group is registered by a person at
  developer.apple.com (the comment in `mobile-release.yml` lists them).
- **Crash reports** go only after the person says yes (`src/telemetry`). A native crash
  skips JavaScript's `before_send`, so `modules/crash` filters it natively: its
  `CrashFilter.swift` and `CrashFilter.kt` keep the same fields and scrub the same way as
  `clean` in `src/telemetry/crashReports.ts`; change the three together.
- **Routes are files** in `src/app/`. Nothing else goes in that folder: expo-router
  makes a route of every file there, tests included.
- **Colors, corners and text sizes come from the theme** (`src/theme`), which reads
  `src/theme/tokens.ts`. `tools/design-tokens.py` writes that file from
  `design/tokens.json`; never edit it. `src/theme/theme.test.ts` fails on one written
  anywhere else.
- **Screens are made of the kit** in `src/ui` ([its README](src/ui/README.md) lists
  each part and its props). Need something it lacks? Add it there, with a test that
  it has a role and a name, and show it in the gallery (`src/screens/Gallery.tsx`);
  `src/screens/gallery.test.tsx` fails on a control in it without both. Something
  that moves on its own holds still with `useReduceMotion()`.
- **Icons come from `assets/icons`.** `tools/mobile-icons.py` writes
  `src/ui/icon-data.ts` from them; never edit that file. After adding an icon, run
  `tools/mobile-icons.py`; `--check` (CI, and `src/ui/icons.test.tsx`) fails while it
  is stale. The fonts and the raccoon's drawing (`assets/brand/mascot.json`) are read
  from `assets/` too, through `metro.config.js`: never copy them in.
- **Code for one platform** goes in a file with a platform suffix (`.ios.tsx`,
  `.android.tsx`, `.web.tsx`), with a comment saying why it cannot be shared.
- **The native projects are generated** by `npx expo prebuild` from `app.config.ts`
  and are not committed (`ios/` and `android/` here are in `.gitignore`).

## Before you commit

```sh
(cd mobile && npm ci && npm run check && npm test)
tools/mobile-icons.py --check   # if assets/icons or the script changed
```

`npm run check` is the type check and `npm run lint` (ESLint, with no warnings allowed).
