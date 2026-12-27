# Live Activity on iOS, Live Update on Android

Status: approved on 2026-12-23, with approach 1. Issue: #1929 (ARAKUN-733). Mockups:
`artifacts/live-activity.html`.

## Why

While an agent works, the only way to see how it is doing is to open the app. A notice
comes at the end or when it needs you, and the widgets are as old as the last notice.

## What it is

One Live Activity per phone, for the computer opened last. It names one session: the
first that needs you or failed, else the one that has worked longest. Then it says how
many more work. A tap opens that session.

- **One, not one per session.** Apple's guidelines ask for a single activity over
  several people must jump between.
- **It starts from the phone, silently**: when the app is on screen and a session works
  (you opened the app, or sent a prompt from it).
- **It ends** when nothing works or waits, showing the last result for 15 minutes. iOS
  ends any activity after eight hours; opening the app starts a new one.
- **It never alerts.** The notice does that, with its buttons.
- **On by default**, with a "Live Activity" switch under Notifications in Settings. It
  does not depend on notices being on. iOS has its own switch as well.

## What it does not do

- Start with the app closed. iOS 17.2 and later can (push-to-start), but each start
  must alert. Worth a second look once this is in use.
- Allow or deny from the activity.
- Show the step the agent is on: many more pushes, and more of your work on the Lock
  Screen.

## The decision: how an update gets there

Apple delivers updates; no code of ours runs before one is drawn. A notice is opened by
the notification service extension with keys from the Keychain. A developer reports that
iOS 27 blocks the Keychain while a Live Activity draws, and an Apple engineer confirmed
the sandbox does it (developer.apple.com/forums/thread/857673).

1. **Sealed, with a key of its own in the App Group** (recommended). The computer seals
   the update as it seals a notice; the activity opens it while drawing. The key pair is
   made for this only, so the notices' key stays in the Keychain. The App Group is less
   protected than the Keychain, but the widgets' list with the same titles is there
   already. Neither the Worker nor Apple can read an update. Risk: we found no word from
   Apple that the App Group can be read while drawing, only a forum reply saying so.
   Step 1 proves it on a phone before anything else is built.
2. **In the clear, without words.** The update holds only states, counts and times; the
   phone adds titles from its own list. Simple and sure to draw. Arakun's Worker and
   Apple then learn when your agents work and wait, which no push tells them today, and
   a session started since the app last ran has no title.
3. **From the phone only.** No push: the app changes the activity while it runs. It
   freezes soon after the app leaves the screen, which is when it is needed.

If step 1 fails, stop and ask before falling back to 2.

## The parts

**The update** (at most 1 KB before sealing), scrubbed as notices are:

```json
{ "v": 1, "at": 1766480000, "id": "s1", "title": "Fix the login redirect",
  "status": "working", "since": 1766479748, "asks": "", "working": 3, "waiting": 0 }
```

ActivityKit's content state is `{ "e": "<sealed>" }`. One that does not open shows
"Open Arakun to see what changed."

**Computer** (`core/src/phone/live.rs`, pure; `core/src/server/daemon.rs` calls it):
builds the update from the live sessions, and sends it when it differs from the last
one, at most every 5 seconds, the last change always. It repeats an unchanged one after
25 minutes. The end is sent once. `Device` gains `live: Option<Subscription>`, kept like
`push`. `POST /push` takes `live` (a subscription or null) and answers `"live": true`;
an older computer leaves that out, and the app then ends the activity.

**Worker** (`cloud/src/push.ts`): `POST /push/v1/apns-live/<token>` and
`apns-live-sandbox`, with the checks and limit the other routes have. It sends
`apns-push-type: liveactivity` to the topic `<APNS_TOPIC>.push-type.liveactivity`. The
event (`update` or `end`) and urgency come in headers, the only things it learns.
Priority 5, which does not use Apple's budget; 10 for needs you and failed, for the
update that takes either away, and for the end.
Stale after 30 minutes. This part is PolyForm-licensed; no code crosses over.

**Phone**: `modules/live` (start, update, end, the token stream, the key),
`src/live` (when to start and what to tell the computer), and an `ActivityConfiguration`
in `targets/widget`. The attributes type is compiled into both the app and the widget.
Signing out ends the activity and deletes the key. Picking another computer ends it and
starts a new one, so the old token stops working.

**Lock Screen privacy**: titles and asks are marked privacy sensitive, as in the widgets.

**Docs**: `docs/privacy.md`, `cloud/README.md` (the route), `mobile/AGENTS.md`.

## Later: Android Live Update

The same update from the same `live.rs`, sealed to the existing FCM subscription with
`"kind": "live"`. `task.android.ts` opens it as it opens notices, and a small Kotlin
module posts one ongoing, silent notification, promoted on Android 16
(`POST_PROMOTED_NOTIFICATIONS`, `setRequestPromotedOngoing`, a standard style with no
custom views). Older phones show it unpromoted.

- Google wants Live Updates for work the person started and must watch throughout. Ours
  is started by the person, but whether an agent's turn needs watching is arguable: it
  gets its own switch, and a dismissed one is not posted again for that work.
- To check then: whether FCM delivers often enough in Doze.

## How it is checked

Rust tests for `live.rs`, Worker tests for the route, Jest for `src/live`, `swift test`
for opening and wording an update, with shared fixtures. This Mac has no Xcode: CI builds
the target, and only a person with an iPhone can confirm it draws. No new App Group or
bundle id is needed.

## Pull requests

1. **Proof**: a sealed update drawn by a Live Activity on a real, locked iPhone, started
   from the development gallery (`arakun://gallery`). TestFlight builds come from `main`
   only, so it merges first; nothing starts an activity by itself yet.
2. **Worker**: the `apns-live` routes. On its own.
3. **Computer**: `live.rs`, `POST /push`, the daemon. On 1, whose fixtures it reads.
4. **iPhone**: starting and ending, the token, the switch, the privacy text. On 3. It
   merges once 1 is proven on a phone and 2 is deployed.
5. **Android**, later: ARAKUN-1464.
