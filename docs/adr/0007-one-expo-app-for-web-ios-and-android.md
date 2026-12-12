# One Expo app for the web, iOS and Android

Status: accepted on 2026-12-04. The plan is
[docs/plans/2026-12-04-1200-refactor-one-expo-app-plan.md](../plans/2026-12-04-1200-refactor-one-expo-app-plan.md).
On 2026-12-10 iOS and Android switched to the Expo app, and `ios/` and `android/` were
deleted (#2733). The page followed in ARAKUN-1047: the desktop app and the Worker serve
the Expo app's web export (`mobile/dist`), and `phone/` goes.

The phone page (`phone/`, React and CSS), the iOS app (`ios/`, SwiftUI) and the Android
app (`android/`, Compose) are three implementations of one protocol and one set of
screens: about 15,000, 13,000 and 13,000 lines. Every feature is built three times,
the encryption exists in TypeScript, Swift and Kotlin, and the three drift apart
(docs/design.md lists what still differs). From ARAKUN-1035 on, one Expo app replaces
all three. Its screens are React Native components, drawn natively on iOS and Android
and through react-native-web for the page at `app.arakun.dev` and the copy the desktop
app embeds.

We did not wrap the current page in a web view with a native shell: it is the least
work, but the store apps would lose native lists, sheets, gestures and keyboard
handling, and Apple may reject an app that is mostly a wrapped site. We did not keep
the web page on Vite and share only the protocol with an Expo app for the two stores:
that leaves two interfaces to build and keep alike.

The cost: every screen is rewritten, and the web page changes its rendering stack, so
its wide layouts, its size and its service worker have to be proven again. The page
may not use CSS files any more. Opening a notice with the app closed cannot run
JavaScript, so about 2,000 lines of Swift and Kotlin stay, as one native module for
push. People sign in once more after the update that switches their app.
