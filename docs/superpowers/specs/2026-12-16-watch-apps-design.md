# Watch apps for Apple Watch and Wear OS

## Why

Notices and their buttons already reach a paired watch, so the person can allow a
tool call or pick an answer there. Nothing else is possible from the watch: they can't
see which sessions are working, read what an agent said, or tell it what to do next.
The watch apps add that, as a full client: the session list, a session's recent
transcript, answers to its questions, and new prompts by dictation.

## What it does not do

- Start a new session, change settings, pair, or sign in. The watch uses the
  computer the phone has picked.
- Show diffs, artifacts, subagents, photos or tool output in full. A tool call is
  one line.
- Work without the phone. The watch has no relay link of its own (see below).

## The decision: the phone does the protocol

[ADR 0007](../../adr/0007-one-expo-app-for-web-ios-and-android.md) put the protocol,
the encryption and the model in one place, the Expo app, so they are not written
again in Swift and Kotlin. The watch apps keep it that way. They are native, because
Expo has no watch target, but they only draw what the phone gives them and send back
a few commands:

```
computer ⇄ relay ⇄ phone (Expo app: link.ts, model.ts)
                     │  watch.ts turns state into watch rows
                     ▼
            native bridge (modules/watch)
       WatchConnectivity  │  Wearable Data Layer
                     ▼
          watch app (SwiftUI │ Compose for Wear OS)
```

We did not give the watch its own relay link. That would mean writing `e2e.js`,
`relay.js` and the account sign-in again in Swift and Kotlin and checking them against
`test/vectors`, which is the drift ADR 0007 was written to stop. The cost of this
choice: the watch needs its phone within reach (Bluetooth, or the same Wi-Fi for an
Apple Watch), and the first command after a while waits for the phone app to wake.

We did not forward the computer's own messages to the watch either. The watch would
then need `model.ts` in two more languages.

## The watch format

JSON, versioned with `v`. The phone writes it in `src/watch/format.ts`. Swift and
Kotlin read the same fixtures in `mobile/test/watch/` in their tests, the way the
encryption reads `test/vectors`.

### Phone → watch

**Snapshot**, sent whenever it changes, at most once a second, as the latest state
(`updateApplicationContext` on iOS, a `DataItem` at `/arakun/snapshot` on Android).
The watch keeps the last one and shows how old it is.

```json
{ "v": 1, "at": 1765900000, "computer": "studio", "online": true,
  "sessions": [
    { "id": "s1", "title": "Fix the login redirect", "project": "web",
      "status": "needs_input", "updated": 1765899990,
      "asks": "Allow Bash: npm test?" } ] }
```

`status` is `SessionStatus` (`working`, `needs_input`, `error`, `idle`). At most 30
sessions: the ones that need the person first, then the most recent.

**Session**, the answer to `open`, and pushed again while the watch has that session
open:

```json
{ "v": 1, "id": "s1", "title": "Fix the login redirect", "status": "needs_input",
  "entries": [
    { "n": 41, "kind": "user", "text": "Run the tests" },
    { "n": 42, "kind": "agent", "text": "Running them now." },
    { "n": 43, "kind": "tool", "text": "Bash: npm test" } ],
  "ask": { "kind": "permission", "call": "t1", "text": "Allow Bash: npm test?",
           "options": [ { "id": "yes", "label": "Allow" },
                        { "id": "no", "label": "Deny" } ] },
  "queue": 0 }
```

The last 30 entries. `kind` is `user`, `agent`, `tool`, `thought` or `notice`; the
watch shows the first two in full, and the others as one muted line. Markdown is
stripped to plain text on the phone (`format.ts` already has the pieces). An entry's
text is cut to 2,000 characters, which keeps a session under WatchConnectivity's
message size. `ask` is absent when nothing is waiting. Its `kind` is `permission` or `question`
(with `options`, whose `id` is what goes back), `reply` (a question without options,
answered in words) or `phone`: a secret, or more than one question, which the watch
names and leaves to the phone ("Answer this on your phone."). A secret's fields and
values are never sent.

### Watch → phone

```json
{ "v": 1, "do": "list" }
{ "v": 1, "do": "open", "id": "s1" }
{ "v": 1, "do": "close", "id": "s1" }
{ "v": 1, "do": "send", "id": "s1", "text": "Now run the linter too" }
{ "v": 1, "do": "answer", "id": "s1", "call": "t1", "option": "yes" }
{ "v": 1, "do": "answer", "id": "s1", "call": "t2", "text": "Use the staging database" }
{ "v": 1, "do": "stop", "id": "s1" }
```

Each gets a reply: `{ "ok": true }`, or `{ "ok": false, "why": … }` with `offline`,
`gone` (a session the computer doesn't have), `taken` (a question someone already
answered on another device, as `replyFromNotice` reports it), `update` (another
version of the format) or `bad` (not a command). On iOS it is `sendMessage`'s reply handler. On Android
the phone sends a message back on `/arakun/reply` with the command's `rid`.

A watch that gets a `v` it does not know shows "Update Arakun on your phone." The phone
does the same in the other direction.

## The phone side

- **`src/watch/format.ts`**: pure functions from `LinkState` to a snapshot or a
  session. They use `inboxGroups`, `asksLine` and `needsYou` from `src/lib/sessions.ts`,
  so the watch orders and words sessions as the phone does.
- **`src/watch/bridge.ts`**: holds a relay link of its own to the picked computer,
  sends a snapshot when it changes, and runs commands. `answer` goes the way a
  notice's buttons go (`src/lib/reply.ts`), which already waits for the computer and
  reports `offline` or `taken`.
- **The watch's own link.** A link has one open session, and the session screen
  shows whatever it is, so the watch can't open a session on the phone's link. The
  computer keeps an open session per connection, so the bridge opens a second link
  to the same computer on the watch's first command (`list` when the watch app comes
  on screen) and closes it a minute after the last one.
- **`modules/watch`**: an Expo module, Swift and Kotlin, that does no more than move
  JSON. On iOS it is a `WCSessionDelegate`, started at launch by an app delegate
  subscriber, that hands each command to JavaScript as a `command` event. On Android
  a `WearableListenerService` starts the headless task `ArakunWatch` for each
  command, with the app open or not. `src/watch/start.ts`, which `index.ts` loads
  first, listens on both.
- **Waking on iOS.** `sendMessage` from the watch wakes the iOS app in the background.
  The module keeps the message and the reply handler until JavaScript is loaded and
  `bridge.ts` asks for them. If the phone can't answer in about 25 seconds, the watch
  shows "Couldn't reach your phone."
- The web build does not include the bridge (`start.web.ts` does nothing).

## The watch apps

Both have the same three screens, in each platform's own controls and type.

1. **Sessions**: the snapshot's rows, waiting sessions first, each with a status dot,
   title, project and the `asks` line. At the top: the computer's name, and "Offline"
   or "Updated 5 min ago" when it is not live.
2. **Session**: the entries, newest at the bottom, scrolled with the Digital Crown or
   the rotary input. Below them, the question's buttons if `ask` is set, and a **Reply**
   button that opens dictation (with the keyboard and Scribble as fallbacks). While
   it works: **Stop**.
3. **Answer sent / Couldn't send**: a confirmation, with the reason and **Try again**.

Plus a complication or Tile: the number of sessions that need the person, and it opens
Sessions. On Apple Watch this is a WidgetKit complication in the watch app's own
target. On Wear OS it is a Tile.

Words come from `GLOSSARY.md` and follow the phone app's copy (`ui-copy`). The Expo
app is English only, so the watch apps are too, with their strings in one file each
(`Strings.swift`, `strings.xml`) so they can be translated later.

The colors come from `design/tokens.json`'s dark set, so no color is written in a
watch app by hand. On Apple Watch, `targets/watch/expo-target.config.js` reads the file
at prebuild and `@bacons/apple-targets` makes color sets of it. On Wear OS,
`tools/design-tokens.py` gains a `tokens.xml` output.

## Where it lives

```
mobile/
  src/watch/            format.ts, bridge.ts, start.ts, their tests
  modules/watch/        the Expo module: ios/ (WCSession), android/ (Data Layer)
  targets/watch/        the watchOS app (SwiftUI) and its complication, which
                        @bacons/apple-targets adds to the generated Xcode project
  wear/                 the Wear OS app (a Gradle module); plugins/wear.js adds it
                        to the generated Android project
  test/watch/           the format's fixtures, read by Jest, Swift and Kotlin tests
```

- **watchOS** builds through `@bacons/apple-targets`. Bundle id
  `com.arakun.ios.watchkitapp`, watchOS 10 or later, embedded in the iOS app, so it
  ships with every iOS upload.
- **Wear OS** builds as its own app with the same package, `com.arakun.app`, and
  the same signing key, which the Data Layer requires. `minSdk` 30 (Wear OS 3). Play
  takes it as a second bundle in the same listing, on the Wear OS form factor.
- `mobile/README.md` gets the new folders. `docs/privacy.md` gets the watch.

## Privacy

On the computer and the relay nothing changes. What is new is the phone handing
decrypted session text to the paired watch. Both platforms encrypt the
link between the phone and the watch (WatchConnectivity, the Wearable Data Layer).
The watch keeps the last snapshot and the open session on its own storage, and erases
them when the phone signs out (an empty snapshot with `"computer": null`). No
secret, push key or session token reaches the watch. Crash reports from the watch
apps are left out for now.

## Risks

- **Waking the phone app.** iOS gives a background wake about 30 seconds, and a cold
  start of React Native uses much of it. The first step of the bridge pull request
  measures it on a device. If it is too slow, iOS falls back to keeping the
  command and answering when the app next runs, and the watch says so.
- **Play's Wear OS review** checks the app works on its own or says it needs the
  phone. The listing and the first screen say it needs the phone.
- **CI.** The watchOS target builds on the Mac runner with the iOS app. The Wear OS
  app adds a Gradle module to the Android build. Neither has a simulator test in CI;
  the native tests run the format fixtures (`swift test`, Gradle unit tests).

## Parts

One Linear project, four stacked pull requests:

1. **The bridge.** `src/watch`, `modules/watch`, the fixtures, and the design token
   outputs. The phone side is testable in Jest without a watch.
2. **The Apple Watch app.** `targets/watch`, the complication, `@bacons/apple-targets`.
3. **The Wear OS app.** `wear/`, the Tile, `plugins/wear.js`.
4. **Release.** `mobile-release.yml` signs the watch target and uploads the Wear
   bundle. The store listings, and the README and privacy pages.
