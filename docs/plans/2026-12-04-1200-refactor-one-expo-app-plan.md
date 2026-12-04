---
title: One Expo App for the Web, iOS and Android - Plan
type: refactor
date: 2026-12-04
topic: one-expo-app
artifact_contract: ce-unified-plan/v1
product_contract_source: session
execution: code
status: approved 2026-12-04
---

# One Expo App for the Web, iOS and Android - Plan

## Goal Capsule

- **Objective:** one Expo codebase builds the page at `app.arakun.dev` (and the copy the desktop app embeds), the iOS app and the Android app. `phone/`, `ios/` and `android/` go away.
- **Means:** screens written once in React Native (KTD1), the protocol code `phone/src/lib` already has (KTD3), and one small native module for what JavaScript cannot do with the app closed (KTD5).
- **Product authority:** the Product Contract below, then the Planning Contract. Decision record: `docs/adr/0007-one-expo-app-for-web-ios-and-android.md`.
- **Execution profile:** a Linear project, P-ARAKUN-38, with one issue per pull request. Units run U1 → U11; U5, U6 and U7 can run side by side after U4.
- **Stop conditions:** stop and report if the spike (U1) fails any of its four checks. Stop too if a unit would need a change to the wire format in `core/src/phone`: this work changes no message.
- **Open blockers:** none; the owner approved this plan on 2026-12-04. No Expo API named here was checked against current documentation (the documentation tool was not available); U1 checks each one before anything depends on it.

---

## Product Contract

### Summary

A person who uses Arakun from a browser, an iPhone or an Android phone gets the same screens and the same behavior as today, from one codebase. A feature for the phone is then built once.

### Problem Frame

Three clients speak one protocol and show one set of screens: `phone/` (about 15,000 lines of TypeScript and CSS), `ios/` (about 13,000 lines of Swift) and `android/` (about 13,000 lines of Kotlin). The encryption, the relay link, the account calls, the markdown reader and the raccoon each exist three times. Parity is kept by hand: Linear has an issue per platform for most features (ARAKUN-317 and ARAKUN-318, ARAKUN-1000 to ARAKUN-1002), and `docs/design.md` has a section on what still differs.

### Key Decisions

- **React Native on every platform, the web included.** (session-settled: user-directed — chosen over the current page in a web view with a native shell, and over an Expo app for the two stores with the web page left on Vite.)
- **The current apps keep shipping until their replacement matches them.** iOS and Android switch first; the web page switches last, because the desktop app embeds it and it has the most layouts. (session-settled: user-approved — proposed in the plan and confirmed.)
- **No new features and no protocol change ride along.** The Expo app is checked against today's apps, so both must hold still.

### Actors

- A1. A person on the web page: at `app.arakun.dev`, or served by the computer next to them with no internet.
- A2. A person with the iOS or Android app from the store, who gets the new app as an update.
- A3. A contributor or agent who builds a phone feature.

### Requirements

**One codebase**

- R1. The web page, the iOS app and the Android app build from one folder with one set of screens.
- R2. Platform code is limited to one native module and to files with a platform suffix; each has a comment that says why it cannot be shared.

**Nothing lost**

- R3. Every screen and action of today's three clients exists: sign-in (GitHub, email code), computers, the session list with search, a new session, a live session (entries, subagents, pictures, markdown, diagrams, permission, question and secret cards, the composer and its shortcuts), changes and diffs, artifact pages, the account sheet, plan limits, settings, notification settings and mute, pairing by link, and the offline, moved and crashed screens.
- R4. The wire format is unchanged, and the encryption passes `phone/test/vectors`.
- R5. A notice arrives with the app closed, is opened on the device with this device's keys, shows the computer's title and body, and can be answered from its buttons. The relay still never sees its contents.
- R6. On iOS and Android, sign-in and pairing credentials are kept in the Keychain and the Keystore. Nothing secret is logged.
- R7. The store apps keep their ids (`com.arakun.ios`, `com.arakun.app`), so the new app arrives as an update.
- R8. The desktop app still embeds the built page and serves it with no internet; the Worker serves the same files. The built page is committed and CI fails when it is stale.
- R9. The screens follow `docs/design.md` and take every color, size and font from `design/tokens.json`.
- R10. Every control has a role and a name; the system's text size, dark and light, and Reduce Motion are followed on all three.
- R11. The web page keeps its three widths, its place on the home screen and its web push. Links people already have (`#/s/<session>`, `#/pair` and the rest in `phone/src/router.tsx`) still open the right screen.

**The way there**

- R12. No release leaves a platform without a working app.
- R13. The new folder is AGPL-3.0, and no code is copied from `cloud/`.

### Scope Boundaries

- The desktop app, `cloud/admin`, `cloud/canvas` and `cloud/artifacts` do not change. The Worker changes only where it points at the built page.
- No Expo build service and no over-the-air updates: the signing keys stay in the `release` environment, and the release workflows keep building and uploading.
- Translating the phone apps is not part of this.
- iPad and tablet layouts stay as they are today.

### Sources

- `phone/src`, `ios/README.md`, `android/README.md`, `docs/design.md` ("Navigation on mobile", "What still differs").
- `core/src/phone_page.rs` and `cloud/wrangler.toml` (who serves `phone/dist`), `phone/vite.config.ts` and `phone/tools/check-dist.sh` (what the built page must be).
- `ios/Notifications/NotificationService.swift`, `android/.../PushService.kt` (notices with the app closed).

---

## Planning Contract

### Key Technical Decisions

- KTD1. **One Expo app in a new folder, `mobile/`, with expo-router.** Routes are files; their web addresses match today's router. The name avoids `app/` (the desktop is "the app" in the labels) and `phone/` (which exists until U10). Governs R1, R11.
- KTD2. **Native projects are generated, not committed.** `expo prebuild` writes `mobile/ios` and `mobile/android` from `app.config.ts` and config plugins; both are in `.gitignore`. What xcodegen's `project.yml` and the Gradle files say today (ids, entitlements, the Keychain group, the network security config, icons) moves into the config. Governs R1, R7.
- KTD3. **The protocol is the TypeScript the page already has.** `phone/src/lib` (`link`, `sealed`, `account`, `model`, `cloud`, `start`, `reply`, `push`, …) and the plain scripts `phone/public/e2e.js` and `relay.js` move to `mobile/src/lib` as modules, with their tests. Three seams get a native and a web file: random bytes and the P-256, HKDF and AES-GCM calls (the web uses WebCrypto where it has it; native uses `subtle.ts`, the `@noble` stand-in the page already ships for http), storage (`token.ts` uses `localStorage` and a cookie), and the WebSocket. `ios/ArakunKit` and `android/kit` are deleted in U9, apart from KTD5's files. Governs R4.
- KTD4. **Screens use React Native components and `StyleSheet`; no CSS files.** `tools/design-tokens.py` gains a TypeScript output (`mobile/src/theme/tokens.ts`) and loses its CSS, Swift and Kotlin outputs as their readers go. One markdown reader and one raccoon replace three of each: the raccoon is a port of `core/src/mascot.rs` over `assets/brand/mascot.json`, read from there and not copied. Fonts and icons come from `assets/` at build time. Governs R9, R10.
- KTD5. **Notices with the app closed stay native, in one local module, `mobile/modules/push`.** iOS runs a notification service extension, which cannot run JavaScript; Android's FCM service must open a data message with the app's process dead. The module keeps today's Swift (`NotificationService.swift`, `WebPush.swift`, `NoticeAsk.swift`, the push key store, `NoticeAnswers.swift`) and Kotlin (`PushService.kt`, `WebPush.kt`, `Push.kt`, `NoticeAnswer.kt`, `NoticeAnswers.kt`), about 2,000 lines, with their tests against the vectors, and a config plugin that adds the extension target and the Keychain group. The push keys are made and kept by the module, so the extension can read them; JavaScript gets the public key and the token. Governs R5, R6.
- KTD6. **Credentials go through a secure store on native.** The system Keychain and Keystore through Expo's secure store module; the web keeps `token.ts` as it is. The old apps' saved sign-ins are not read: a person signs in once after the update (R7 keeps the app, not the session). Governs R6.
- KTD7. **The web page is a static export, committed.** `expo export` for the web, as a single page, writes `mobile/dist`; `core/src/phone_page.rs` and `cloud/wrangler.toml` point there in U10, and a `check-dist.sh` like today's guards it. The export is served from the root, needs nothing from the network, and builds to the same bytes twice. Both servers answer an unknown page path with the page (see Spike Findings). The service worker (`sw.js`), the manifest and `frame.html` stay web-only files. Governs R8, R11.
- KTD8. **Tests move with the code.** Library tests stay as they are (node and vitest). Screen tests move from `@testing-library/react` to its React Native counterpart under jest, one scenario for one. The demo mode (sample account and sessions, `-demo` today) is kept for development builds and for screenshots. Governs R3.
- KTD9. **CI and releases keep their shape.** The cloud job runs the tests and the dist check; the iOS and Android jobs run prebuild and then the same `xcodebuild` and Gradle steps as today; `ios-release.yml` and `android-release.yml` sign and upload as they do now. Governs R12.

### Spike Findings (U1)

Run on 2026-12-04 on Linux (Node 22, Expo SDK 58, React Native 0.88, branch `spike/expo-risks`, not pushed).

- **Check 1, the web export: it depends.**
  - Two exports with a cleared cache are byte for byte the same, hashed file names included. A dist check like today's works.
  - The export uses paths from the root (`/_expo/static/js/web/…`), not relative ones. The desktop's page server and the Worker both serve the page at the root, so this is enough.
  - expo-router uses path addresses (`/s/abc`). Today's page uses hash addresses (`#/s/abc`) because neither server answers an unknown path with the page: the desktop's `page_file` gives a 404, and on the Worker `/sessions` and `/machines` are API routes. Served the way the desktop serves, `/s/abc` got a 404. U10 has to add that answer to both servers, keep page routes clear of the API's names, and send old `#/…` links (notices, pairing links) to their new address.
  - Size: an app with two routes and nothing else is 1.15 MB of JavaScript (303 KB gzipped). Today's whole page is 519 KB (159 KB gzipped). Expect the finished page to be about twice today's, in the Worker's assets and in the desktop binary.
  - Not done: loading the export in a browser with the network off. No browser runs on the machine used; `index.html` names only its own files.
- **Check 2, the encryption on Hermes: mostly answered.** The page already has the encryption in plain JavaScript with `@noble` (`phone/src/lib/subtle.ts`), for pages served over http, and `subtle.test.ts` checks it against the vectors. Native can use that file as it is. Not done: running it on Hermes itself, which needs a simulator or a device.
- **Checks 3 and 4, notices with the app closed: not done.** They need a Mac with Xcode, an Android phone and push credentials.

### Assumptions

- Expo's web export can be made to meet KTD7. Today's page is 1.1 MB with file names without hashes; hashed names are acceptable if the build is reproducible.
- Signing in again after the switch is acceptable (KTD6). If it is not, U8 adds a one-time read of the old Keychain and Keystore entries.
- The folder name `mobile/` (KTD1).
- ARAKUN-1000, ARAKUN-1001, ARAKUN-1002, ARAKUN-317 and ARAKUN-318 change shape: work on `ios/` and `android/` screens after U4 starts is thrown away. Whoever owns them decides whether to finish them first.

### High-Level Technical Design

```text
mobile/
  app.config.ts            ids, entitlements, plugins (replaces ios/project.yml, android/app/build.gradle.kts)
  app/                     routes: signin, computers, index (list), s/[session], new, usage, settings, pair, …
  src/lib/                 protocol and model, from phone/src/lib  (+ *.native.ts / *.web.ts at three seams)
  src/ui/                  theme (generated tokens), kit, icons, markdown, mascot
  src/screens/             what the routes show
  modules/push/            Swift + Kotlin: keys, opening a notice, buttons, answers; config plugin
  web/                     sw.js, manifest, frame.html
  dist/                    the built page, committed  -> rust_embed (desktop), wrangler assets (Worker)
```

*Directional sketch, not an implementation spec.*

---

## Implementation Units

Each unit is one issue and one pull request unless it says otherwise.

### U1. Spike: prove the four risks

- **Goal:** know that the approach holds before anything is built on it. Throwaway code (`spike` mode); the findings are written into this plan.
- **Requirements:** R4, R5, R8.
- **Dependencies:** none.
- **Checks:**
  1. A web export with one route loads from a `file`-like relative base behind the desktop's page server, with the network off, and two builds are byte for byte the same. Record its size.
  2. The handshake and frames pass `phone/test/vectors/e2e.json` on Hermes, on a device or simulator, with the `@noble` packages.
  3. iOS: a config plugin adds the notification service extension; a sealed notice sent to a development build shows its decrypted title with the app closed.
  4. Android: a sealed FCM data message shows its notice with the app's process killed.
- **Verification:** each check has a recorded result. A failure stops the project and comes back to the user with the options.

### U2. Scaffold `mobile/`

- **Goal:** an Expo app that builds for the three platforms and is checked by CI, with one empty route.
- **Requirements:** R1, R13.
- **Dependencies:** U1.
- **Files:** `mobile/` (config, lint, jest, `AGENTS.md`), `tools/design-tokens.py` (TypeScript output), `.github/workflows/ci.yml` (what changed, the checks), `lefthook.yml`, `.github/labeler.yml`, `.greptile/config.json`, `.claude/skills/lfg/checks.sh`, `.claude/skills/platform/SKILL.md`, `.gitignore`.
- **Test scenarios:** the token test fails when `tokens.ts` differs from `design/tokens.json`; a lint fails on a color or size written outside the theme (as the page's token lint does today).
- **Verification:** `(cd mobile && npm ci && npm run check && npm test)`, `tools/design-tokens.py --check`, `qlty check`.

### U3. Move the protocol

- **Goal:** `mobile/src/lib` holds the protocol with its tests; `phone/` imports it from there, so there is one copy from this unit on.
- **Requirements:** R4.
- **Dependencies:** U2.
- **Files:** `phone/src/lib/*` → `mobile/src/lib/*`, `phone/public/e2e.js`, `phone/public/relay.js`, `phone/index.html`, `phone/test/*`, `phone/dist` (rebuilt).
- **Test scenarios:** the vector tests pass through the web seam and through the native seam; a peer's point that is not on the curve is refused on both; a handshake is used once.
- **Verification:** `(cd phone && npm ci && npm test && tools/check-dist.sh)`, `(cd mobile && npm test)`.

### U4. The kit

- **Goal:** the parts every screen is made of: theme, text, buttons (with "Hold to allow"), sheets, list rows, cards, empty, loading and error states, icons, markdown, the raccoon.
- **Requirements:** R9, R10.
- **Dependencies:** U2.
- **Test scenarios:** each part has a role and a name; the raccoon holds still with Reduce Motion; markdown passes the cases in `phone/src/lib/markdown.test.tsx`.
- **Verification:** `(cd mobile && npm test)`; screenshots of a gallery route on the three platforms, light and dark, in the pull request.

### U5. Sign-in, computers and the account sheet

- **Requirements:** R3, R6. **Dependencies:** U3, U4.
- **Test scenarios:** the scenarios of `signin.test.tsx`, `computers.test.tsx`, `settings.test.tsx` and `usage.test.tsx`, ported.

### U6. The session list and a new session

- **Requirements:** R3. **Dependencies:** U3, U4.
- **Test scenarios:** the scenarios of `inbox.test.tsx`, `sessions.test.tsx`, `new.test.tsx` and `CloudGroup.test.tsx`, ported; the navigation model of `docs/design.md`.

### U7. A session

- **Goal:** the transcript, the composer, the cards, subagents, pictures, changes and diffs, artifact pages (a web view on native, a frame on the web). Likely three pull requests: transcript and composer; cards; changes, pictures and artifacts.
- **Requirements:** R3. **Dependencies:** U3, U4.
- **Test scenarios:** the scenarios of `session*.test.tsx`, `Transcript.test.tsx`, `Composer.test.tsx` and `PermissionCard.test.tsx`, ported; unfolded entries stay open when earlier ones load (#2348).

### U8. What only a phone has

- **Goal:** `mobile/modules/push` (KTD5), the secure store (KTD6), opening a session from a notice or a link, the photo picker, crash reports once the person agrees.
- **Requirements:** R5, R6. **Dependencies:** U1, U5.
- **Files:** `mobile/modules/push/**` (moved from `ios/Notifications`, `ios/ArakunKit`, `ios/Arakun`, `android/kit`, `android/app`), `mobile/app.config.ts`.
- **Test scenarios:** the Swift and Kotlin vector tests for opening a notice, moved with the code; a notice that does not open shows the plain alert on iOS and nothing on Android; an answer from a button reaches the computer.
- **Verification:** the module's `swift test` and Gradle tests in CI; a notice opened and answered on a real iPhone and a real Android phone, said so in the pull request.

### U9. Switch iOS and Android

- **Goal:** the stores get the Expo app; `ios/` and `android/` are deleted.
- **Requirements:** R7, R12. **Dependencies:** U5 to U8.
- **Files:** `.github/workflows/ci.yml`, `ios-release.yml`, `android-release.yml`, `ios/**` and `android/**` (deleted), `tools/design-tokens.py` (Swift and Kotlin outputs removed), `tools/wait-checks.sh`.
- **Verification:** a parity checklist of R3, ticked on both platforms from TestFlight and Play's internal track before the deletion merges; an update over the store version keeps the app and asks for sign-in once.

### U10. Switch the web page

- **Goal:** `app.arakun.dev` and the desktop app serve `mobile/dist`; `phone/` is deleted.
- **Requirements:** R8, R11, R12. **Dependencies:** U5 to U7.
- **Files:** `mobile/web/**`, `mobile/dist/**`, `core/src/phone_page.rs`, `core/src/phone/mod.rs` (the file names it serves), `cloud/wrangler.toml` (the assets folder only), `phone/**` (deleted), `tools/design-tokens.py` (CSS output removed).
- **Test scenarios:** the three widths; a reload on every route, from the desktop's server and from the Worker; every `#/…` address of today's router lands on its screen; an API path still answers as JSON; web push shows and answers a notice (`sw.test.mjs`); pairing by link from a computer with the network off.
- **Verification:** `cargo test --locked --no-default-features --features extras -p arakun-core phone`, `(cd cloud && npm ci && npm run check)`, the dist check, and screenshots at the three widths next to today's page.

### U11. Docs and rules

- **Goal:** README, CONTRIBUTING.md, AGENTS.md, `docs/design.md`, `docs/features.md`, `docs/server.md`, the folder's README and the Greptile rules describe one app. Each earlier unit updates what it changes; this one removes what is left of the old three.
- **Verification:** `tools/check-doc-links.py`, `.claude/hooks/route-mode.test.sh`.

---

## Verification Contract

- `(cd mobile && npm ci && npm run check && npm test && tools/check-dist.sh)`
- `tools/design-tokens.py --check`
- `cargo test --locked --no-default-features --features extras -p arakun-core phone`
- `cargo test --locked --no-default-features --features extras -p arakun-core theme`
- `(cd cloud && npm ci && npm run check)`
- CI's iOS and Android jobs: prebuild, the push module's tests, an unsigned iOS build, an Android debug build and release bundle.
- By hand, per platform: the R3 checklist, and a notice opened and answered with the app closed.

## Definition of Done

- R1 to R13 hold.
- `phone/`, `ios/` and `android/` are gone, and no rule, workflow or doc names them.
- The store apps and `app.arakun.dev` run the Expo app, and the desktop app embeds its page.
- Every unit's issue in P-ARAKUN-38 is Done.
