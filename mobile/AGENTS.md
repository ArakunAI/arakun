# The Expo app

Read the root [AGENTS.md](../AGENTS.md) first; this adds what is true only here. The
app will replace the phone page (`phone/`), the iOS app (`ios/`) and the Android app
(`android/`); until each switches, those stay the ones people use
([the decision](../docs/adr/0007-one-expo-app-for-web-ios-and-android.md)).

- **Check the docs for this SDK, not memory.** Expo changes its APIs with every SDK.
  Read the major version of `expo` in `package.json` and use the docs for that version
  (`https://docs.expo.dev/versions/v<major>.0.0/`).
- **Add packages with `npx expo install <package>`**, which picks the versions this
  SDK supports, and commit `package-lock.json` with them.
- **`src/lib` is the phone's protocol and model** (`e2e.js`, `relay.js`, `link.ts`,
  `model.ts`, `account.ts` and the rest), and the phone page builds it in too: a change
  there changes the page people use today. Run the phone page's checks as well and
  commit the rebuilt `phone/dist` (`(cd phone && npm ci && npm test && npm run build)`).
  Its encryption must match `core/src/phone` byte for byte; the tests read the vectors
  in `phone/test/vectors`.
- **The page builds `src/lib` with its own packages**, not these: a package imported
  there must be in `phone/package.json` too, at the same version, and in the `dedupe`
  of `phone/vite.config.ts` and the `paths` of `phone/tsconfig.json`. Nothing in
  `src/lib` imports from `phone/`.
- **Some of `src/lib` still reads the page's globals** (`localStorage`, `document`,
  `location`, `navigator`, `WebSocket`): `relay.js`, `token.ts`, `drafts.ts`, `link.ts`,
  `sealed.ts`, `pair.ts`, `push.ts`, `account.ts`, `start.ts`, `sessions.ts`,
  `artifacts.ts`, `beta.ts`. They need a native file each
  before a native screen calls them. Their tests ask for
  `@jest-environment ./src/lib/page-environment.js`, which adds those globals to the
  native test environment.
- **Routes are files** in `src/app/`. Nothing else goes in that folder: expo-router
  makes a route of every file there, tests included.
- **Colors, corners and text sizes come from the theme** (`src/theme`), which reads
  `src/theme/tokens.ts`. `tools/design-tokens.py` writes that file from
  `design/tokens.json`; never edit it. `src/theme/theme.test.ts` fails on one written
  anywhere else.
- **The native projects are generated** by `npx expo prebuild` from `app.config.ts`
  and are not committed (`ios/` and `android/` here are in `.gitignore`).

## Before you commit

```sh
(cd mobile && npm ci && npm run check && npm test)
```

`npm run check` is the type check and `npm run lint` (ESLint, with no warnings allowed).
