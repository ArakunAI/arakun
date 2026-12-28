# Arakun in Expo

The iOS and Android app and the phone page at `app.arakun.ai`, written once in
React Native with [Expo](https://expo.dev) and drawn natively on iOS and Android and
through react-native-web in the browser. It replaced the native iOS and Android apps on
2026-12-10, and then the React page in `phone/`; see
[the decision](../docs/adr/0007-one-expo-app-for-web-ios-and-android.md). For now it
has the theme, the kit of parts every screen is made of, the protocol and model,
sign-in at `/signin`, the account's computers at `/computers`, the session list at
`/` with its account sheet and its + for a new session, the full New session form at
`/new`, automations at `/automations`, Plan limits at `/usage`, Settings at `/settings`, and a gallery of the kit at
`/gallery`. On iOS and Android it reaches the computer picked through the relay,
shows notices with the app closed and answers them from their buttons, sends photos
from the system's picker, opens `arakun://pair?link=…` and pairing codes scanned on the sign-in screen, and sends crash reports once
the person agrees. In
demo mode, and in the browser until it takes the page's place, the screens show
made-up sessions and projects (`src/screens/demo.ts`).

```
mobile/
  app.config.ts         the app's name, ids, URL scheme and plugins
  metro.config.js       lets the bundle read ../assets (fonts, icons' source, the raccoon)
  src/app/              the routes, one file each (expo-router)
  src/screens/          what the routes show
  src/account/          how the native app signs in: the account host, GitHub's device
                        flow and the mailed code, and the session in the Keychain or Keystore;
                        the computer picked, and the link to it through the relay
  src/push/             notices on iOS and Android: the push keys, opening a notice
                        (webpush.ts, RFC 8291), registering with the computer,
                        answering from a notice's buttons, and Android's background task
  src/telemetry/        crash reports, only after the person says yes
  modules/push/         the native part of notices: iOS's notification service
                        extension, which opens a notice with the app closed, the module
                        that keeps the push keys where it reads them, and the config
                        plugin that adds both to the generated project
  modules/watch/        the native part of the watch bridge: WatchConnectivity on iOS and
                        the Wearable Data Layer on Android, which only move JSON
  src/watch/            the bridge to a paired watch: the format the watch apps read
                        (format.ts), and the commands it runs over a link of its own
                        (bridge.ts); test/watch has the format's fixtures
  targets/watch/        the Apple Watch app (SwiftUI), which @bacons/apple-targets adds
                        to the generated project; targets/watch-widget is its Smart
                        Stack and watch-face widgets, which get the Swift they share
                        with it copied in at prebuild (targets/share.js), and
                        targets/Package.swift tests its pure Swift
  targets/widget/       the iPhone's Home and Lock Screen widgets (SwiftUI, WidgetKit),
                        which draw the same list as the watch
  modules/widgets/      the native part of the phone's widgets: it keeps the list
                        where the widgets read it and asks the system to redraw them;
                        on Android it is the home screen widget too (RemoteViews,
                        android/), with its own unit tests
  src/widgets/          what the phone's widgets draw: the feed that writes the list
                        while the app runs (feed.ts), and a notice applied to it with
                        the app closed (patch.ts)
  src/live/             the iPhone's Live Activity: when one starts, and telling the
                        computer where to push its updates; targets/widget draws it
  wear/                 the Wear OS app (Kotlin, Compose for Wear OS), a Gradle module
                        that plugins/wear.js adds to the generated Android project
  modules/crash/        the native crash filter: what of a native crash report may
                        leave the phone, as src/telemetry decides for JavaScript's
  plugins/              other config plugins: release signing, and Firebase from
                        the ARAKUN_FCM_* variables
  src/lib/              the protocol and the model, which the phone page builds in too:
                        e2e.js (the encryption), subtle.ts (it without WebCrypto),
                        relay.js (the relay link), link.ts (the connection to a computer),
                        model.ts (what the computer says), account.ts, cloud.ts and the rest
  src/theme/            the theme; tokens.ts is generated from design/tokens.json
  src/ui/               the kit: text, buttons, sheets, rows, cards, states, icons,
                        markdown and the raccoon (src/ui/README.md lists them);
                        icon-data.ts is generated from assets/icons
```

## Running

Node 22.13 or newer.

```sh
cd mobile
npm ci
npm run web       # in the browser
npm run ios       # in Expo Go or a development build on the iOS simulator (macOS)
npm run android   # on an Android emulator or a phone
npm run check     # types and ESLint
npm test          # jest
```

Open `/gallery` (in the browser, `http://localhost:8081/gallery`) to see every part of
the kit in its states; switch the system between dark and light to see both.

The native projects are generated by `npx expo prebuild` and are not committed.

## Releasing

`.github/workflows/mobile-release.yml` builds the app for the stores: `expo prebuild`,
then a signed archive uploaded to TestFlight and a signed App Bundle uploaded to a
testing track of Google Play. Every release runs it (`release.yml` calls it); by hand,
it runs on `main` or a `v*` tag:

```sh
gh workflow run mobile-release.yml --ref main
gh workflow run mobile-release.yml --ref main -f platform=android -f track=alpha
```

The app has the store apps' ids (`com.arakun.ios`, `com.arakun.app`), so it reaches
people as an update of the apps before it; they sign in once more after it. The
version and build numbers come from the workflow (`ARAKUN_VERSION`, `ARAKUN_BUILD`, `ARAKUN_VERSION_CODE` in `app.config.ts`).
`plugins/release-signing.js` signs the Android release build with the upload key the
workflow passes; without it, a local release build keeps the debug key.

To build a release locally: `npx expo prebuild`, then Xcode or Gradle in the `ios/` or
`android/` folder it writes here.

The page is `npm run build:web`, which writes `dist/`: the desktop app embeds it and
the Worker in `cloud/` serves it, so it is committed with each change to the app, and
CI fails while it is stale (`tools/check-dist.sh`). It is one HTML file for every
address; both servers answer each route's address with it.
