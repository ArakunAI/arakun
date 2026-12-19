# A better watch app, and widgets

Status: approved on 2026-12-19. Mockups: `artifacts/watch-and-widgets.html`.

## Why

The watch apps work, but they are a plain list: a colored dot, a title, a text field.
The list does not say what is waiting apart from what is running, the session screen
gives a permission the same weight as a line of tool output, and every answer needs
dictation. The watch-face complication and the Wear OS Tile show a number and nothing
else. The phones have no widget at all, so the only way to see that a session waits
is a notice or opening the app.

This adds three things:

1. **A redesign** of the Apple Watch app, then the Wear OS app, in the phone app's
   visual language.
2. **Four functions** the first version left out: quick replies, answering a
   permission from the list, starting a session, and switching computers.
3. **Widgets** on the Apple Watch (Smart Stack and watch face), the iPhone (Home and
   Lock Screen), the Android home screen, and a Tile on Wear OS that names the session.

It builds on [the watch apps](2026-12-16-watch-apps-design.md) and keeps its decision:
the phone does the protocol, and everything else only draws. That spec's "What it
does not do" listed starting a session and picking a computer; this one replaces
those two lines. Pairing, signing in and settings stay on the phone.

## What it does not do

- Give a widget or a watch its own link to the computer
  ([ADR 0007](../../adr/0007-one-expo-app-for-web-ios-and-android.md)).
- Answer from a widget. A widget opens the session; the answer is given in the app.
- Choose the agent or the model of a session started on the watch. It starts with
  what that environment picks, as a `start` without them does.
- Show diffs, artifacts, subagents or photos on the watch.

## The watch app

Every screen and state is drawn in the mockup. What changes:

**Sessions.** Grouped as the phone groups them (`inboxGroups`): Needs you with its
count, Working, then Done. A row is a card with the status mark, the title, and one
line under it: what it asks in amber, "Stopped with an error" in red, or the project
and how long ago it changed. The marks are the phone's
([docs/design.md](../../design.md) "Status"): an amber dot needs you, a blue ring
pulses while working, a red dot failed, no mark when done. Today the watch uses amber
for working and green for done, which the phone does not. The top bar has **+** (new
session); the list's first row is the computer's name, which opens Computers.

**Answer from the list.** A row whose session waits on a permission swipes to
**Allow** and **Deny**. Allow is the request's allow-once option and Deny its
reject-once option; an "always" option is only in the session. A question still opens
the session.

**One session.** Your prompts are bubbles on the right, the agent's words plain text,
a tool call or a notice one faint line, thinking a faint "Thinking". While it works, a
line with the pulsing mark says so. What it asks is a card above the buttons, with
the allow option as the main button. The bottom bar has **Reply** and, while it
works, **Stop**, which confirms in a dialog instead of a second tap on a relabelled
button.

**Quick replies.** Reply opens a sheet: **Dictate…** (the system's input, with
Scribble and the keyboard), then **Continue**, **Yes**, **No** and **Run the tests**.
One tap sends. The four are fixed in this version.

**New session.** **+** lists where a session can start (the computer's `places`:
project and environment), then asks for the prompt. The new session opens when the
computer says it started.

**Computers.** The account's computers with an online mark and a check on the picked
one. Picking one changes the phone's pick: there is one picked computer for the phone
and its watch, so the two never show different ones.

**Feel.** A haptic on sent, answered and failed. Double Tap (watchOS 11) presses the
main button: Allow on a permission, Reply otherwise. With the wrist down (Always-On)
the screen dims, hides its buttons and holds the mark still; Reduce Motion holds it
still too.

**States.** Signed out (the raccoon, "Sign in on your phone"), the phone out of reach
(the last list, faded, with its age and **Try again**), no sessions (**New session**
on the screen), the computer offline (**Computers** on the screen), the phone on
another version of the format ("Update Arakun on your phone.").

Words follow `GLOSSARY.md` and the phone app's, in `Strings.swift` and `Strings.kt`.
Colors come from `design/tokens.json`'s dark set; `link` joins the ones the targets
read.

## Widgets

All of them draw the same thing: how many sessions need you, the first one's title
and what it asks, and how old that is. A tap opens that session.

| Where | Shapes | Opens |
| --- | --- | --- |
| Apple Watch | Smart Stack and rectangular (title, ask, "2 need you"); circular, corner, inline (the count) | the session on the watch |
| iPhone Home Screen | small (count, first session); medium (three rows) | `arakun://s/<id>` |
| iPhone Lock Screen | inline, circular, rectangular | `arakun://s/<id>` |
| Android home screen | one resizable widget, two to five rows | `arakun://s/<id>` |
| Wear OS | the Tile: count, first session, **Open** | the session on the watch |

When nothing needs you a widget says "Nothing needs you" with the number working, and
on the watch its Smart Stack relevance drops so it sinks. Signed out, it says "Sign in
on your phone" (watch) or "Open Arakun to sign in" (phone). iPhone widgets follow
light and dark. On the Lock Screen the title and the ask are marked privacy sensitive,
so iOS hides them while the phone is locked when the person has asked it to.

## The decision: one snapshot, written by the phone app

A widget needs the session list without the app on screen. Three ways to get it:

1. **The phone app writes the watch format's snapshot to storage its widgets share**
   (recommended). The watch already draws `WatchSnapshot`; the widgets draw the same
   JSON. The app writes it whenever its own link's inbox changes, a notice patches
   one row, and the widget only reads. No protocol code leaves the Expo app. The
   cost: a widget is as fresh as the last time the phone app ran or a notice came,
   so it shows its age.
2. **Widgets and watches fetch for themselves.** Always fresh, but it is the relay,
   the encryption and the sign-in written again in Swift and Kotlin, which ADR 0007
   and the first watch spec turned down.
3. **The computer pushes the list** as a silent push on every change. Fresh without
   the app running, but it changes core, the relay and the push service, and APNs
   throttles silent pushes. A later step if (1) proves too stale in use.

With (1), this is how fresh each surface is:

| When | iPhone and Android widgets | Watch widgets |
| --- | --- | --- |
| The phone app is open | within a second | within a second |
| The watch app is opened | fresh (the watch wakes the phone app) | fresh |
| A notice arrives | at once, from the notice | Wear OS: at once. Apple Watch: when the phone app next runs |
| Nothing ran | as it was, with its age | as it was, with its age |

The Apple Watch gap is iOS's: a notice is opened by the notification service
extension, which may write to the app's group and reload the phone's widgets but has
no WatchConnectivity. Android opens a notice in JavaScript, which can post to the
watch.

## The format

`WATCH_V` stays 1: every addition is optional, a reader ignores fields it does not
know, and an older phone answers a command it does not know with `bad`. A watch shows
**+** only when the snapshot has `places`, and the computer switch only when it has
`label`. Fixtures in `mobile/test/watch`, `format.ts`, `Format.swift` and `Format.kt`
change together.

**Snapshot** gains:

```json
{ "label": "studio-7f3a",
  "places": [ { "path": "/w/web-fix-login", "project": "web", "env": "fix-login" } ],
  "computers": [ { "label": "studio-7f3a", "name": "studio", "online": true } ],
  "sessions": [ { "id": "s2", "…": "…", "call": "t1" } ] }
```

- `label`: the picked computer's, which `pick` names.
- `places`: at most 12, in the computer's order.
- `computers`: at most 12; present once the watch has asked for them.
- a row's `call`: set only when the session waits on a permission, so the list can
  answer it. The widget feed leaves `places` and `computers` out.

**Session**: an option gains `"kind": "allow" | "deny"` (from `allow_*` and
`reject_*`), so the watch knows its main button.

**Commands** gain:

```json
{ "v": 1, "do": "answer", "id": "s2", "call": "t1", "choice": "allow" }
{ "v": 1, "do": "start", "env": "/w/web", "text": "Fix the flaky test" }
{ "v": 1, "do": "computers" }
{ "v": 1, "do": "pick", "label": "macbook-22c1" }
```

- `answer` with `choice`: the bridge opens the session on the watch's link, takes the
  pending permission with that `call`, and answers with its `allow_once` or
  `reject_once` option through `replyFromNotice`. No such request: `taken`. We did
  not add the options to the inbox row in core instead: that needs every computer
  updated before the swipe works.
- `start`: sends `start` and waits for `started`; the reply carries the new
  session's id (`{ "ok": true, "id": "s9" }`).
- `computers`: asks the account for its computers and posts a snapshot with them.
- `pick`: picks it on the phone (`src/account/picked.ts`), lets the old link go, dials
  the new one and posts its snapshot. An unknown label: `gone`.

## The phone side

- **`src/watch/format.ts`, `bridge.ts`**: the additions above.
- **`src/widgets/feed.ts`**: follows the app's own link (`subscribeActiveLink`) and
  writes `snapshot(...)` when it changes, at most once a second, to the widgets
  module, and posts it to the watch too, so the watch's widgets follow while the
  phone app is open. Signing out writes the empty snapshot. `feed.web.ts` does
  nothing.
- **`src/widgets/patch.ts`**: a notice applied to the kept snapshot. `input` puts the
  session first with its body as the ask, `error` marks it failed, `done` marks it
  done. Android calls it from `src/push/task.android.ts`. iOS does the same in Swift
  in the notification service extension (`modules/push/ios/Shared/WidgetPatch.swift`);
  the two read the same fixtures, as `notice.ts` and `NoticeAsk.swift` do.
- **`modules/widgets`**: an Expo module that moves one string. iOS writes it to the
  App Group's defaults and reloads the widget timelines; Android writes it to
  preferences and asks the widget to redraw.
- **`modules/watch`** on iOS also sends the snapshot with
  `transferCurrentComplicationUserInfo` when the waiting count or the first waiting
  session changes, which wakes the watch app to redraw its widgets (50 a day is the
  system's budget).

## Where it lives

```
mobile/
  src/watch/               the format and bridge additions
  src/widgets/             feed.ts, patch.ts, their tests
  modules/widgets/         ios/ (App Group, WidgetKit reload), android/ (the home
                           screen widget and its store)
  targets/watch/           the redesigned watch app, with Format.swift, Kept.swift and
                           WidgetModel.swift, which its widgets and the iPhone's read
                           too: targets/share.js copies them into those targets at
                           prebuild
  targets/watch-widget/    the watch's widgets
  targets/widget/          the iPhone's Home and Lock Screen widgets (new target,
                           com.arakun.ios.widget)
  wear/                    the redesigned Wear OS app and its Tile
  test/watch/              fixtures for the format, the widget model and the patch
```

`tools/design-tokens.py` also writes the Android widget's colors (light and night).

## Signing: one step only a person can do

The iPhone widget shares `group.com.arakun.ios` with the app and the notification
service extension. The App Store Connect key CI uses cannot register an App Group
(`mobile-release.yml` says why). Before the first release with the widget, at
developer.apple.com under Identifiers: register the group, register
`com.arakun.ios.widget` with App Groups on, and turn App Groups on for
`com.arakun.ios` and the extension's id with the group ticked. Until then the archive
fails as it did for the watch app (ARAKUN-1367).

## Privacy

Nothing new leaves the phone and its watch. What is new is where the list is kept:
session titles, projects, states and what a session asks, in the App Group on the
iPhone and in the app's preferences on Android, so the widgets can read them. They go
when the phone signs out. A widget on the Lock Screen can show a title and an ask
there. Starting a session from the watch sends its prompt through the phone, as a
reply does. `docs/privacy.md` gets these.

## How it is checked

This Mac has no Xcode and no Android SDK, so no watch or widget can be run here.

- **Jest**: the format, the bridge, the feed and the patch, against the fixtures.
- **`swift test`** in `mobile/targets` and `mobile/modules/push/ios`: everything a
  view shows that is not layout (groups, the row's line, relative time, the widget
  model, the patch) lives in pure Swift under test. Views stay thin.
- **Gradle unit tests** for the same in Kotlin (CI's Android job).
- **CI's Mac and Android jobs** build every target.
- **On the wrist**: each pull request says what to try on TestFlight or Play, and is
  not called done before the user has.

## Risks

- **The watch app is stuck on "Sign in on your phone"** on the user's watch today;
  another environment is on that bug. The redesign changes the same files
  (`Phone.swift`), so it rebases on that fix, and nothing here can be tried on a
  watch until it lands.
- **Stale widgets.** Covered above; the widget always shows its age. Approach 3 or a
  background refresh are the next steps if it is not enough.
- **Sharing Swift between targets.** The plugin's `_shared` folder links its files
  into the iOS app target as well, so the widget targets get copies at prebuild
  instead (`targets/share.js`). A copy is never edited: it is ignored by git.
- **Play's Wear OS review** and **Apple's review** see new surfaces; the listings
  gain widget screenshots (ARAKUN-1337).

## Parts

One Linear project, six pull requests, stacked where one needs another:

1. **The format and the bridge**: the four functions on the phone side, the readers
   in Swift and Kotlin, the fixtures.
2. **The Apple Watch app**: the redesign and the functions. On 1.
3. **The Apple Watch widgets**: the widget model, the Smart Stack card, the deep
   link, the complication transfer. On 2.
4. **The iPhone widgets**: `modules/widgets` (iOS), the feed, the notice patch, the
   new target, signing notes. On 3.
5. **The Android home screen widget**: `modules/widgets` (Android), the patch in the
   notice task, the token colors. On 4.
6. **The Wear OS app and Tile**: the redesign and the functions, once 2 is right on
   the wrist. On 1.
