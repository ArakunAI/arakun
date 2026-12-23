# Live Activity Implementation Plan

**Goal:** One Live Activity on the iPhone that names the session that needs you, else the
one that has worked longest, kept current by the computer with updates only the phone
can open.

**Spec:** `docs/superpowers/specs/2026-12-23-live-activities-design.md` · mockups
`artifacts/live-activity.html` · Linear project "Live Activity on iOS, Live Update on
Android": ARAKUN-1461 (proof), ARAKUN-1462 (Worker), ARAKUN-1463 (computer), ARAKUN-733
(iPhone), ARAKUN-1464 (Android, later).

## Constraints

- An update is always sealed, also one the app writes itself. The notices' keys stay in
  the Keychain.
- `mobile/test/live/updates.json` holds the format; Swift and Rust read it.
- What a view shows is worked out in `LiveUpdate.swift`, under `swift test`: no activity
  can be run on a Mac without Xcode.
- Nothing is copied between `cloud/` and the rest.

## Part 1: the proof

`feat(mobile): draw a sealed live activity from the gallery`

1. `WebPush.seal`, `LiveUpdate`, `LiveKeyStore` in `modules/push/ios/Shared`, with tests.
2. `ArakunLiveModule`: `allowed`, `tryOut`, `end`.
3. `targets/widget/LiveActivity.swift`; `targets/share.js` copies files by path.
4. The gallery's "Live Activity" group.
5. **On a phone:** TestFlight build, open `arakun://gallery`, start it, lock the phone.
   It must turn from "Working" to "Needs you". "Open Arakun to see what changed." means
   the key can't be read there: stop, and choose again with the user.

## Part 2: the Worker

`feat(cloud): pass live activity updates on to apple`

1. `cloud/src/push.ts`: `apns-live` and `apns-live-sandbox`; `Arakun-Live: update | end`.
   Topic `<APNS_TOPIC>.push-type.liveactivity`, stale after 30 minutes, dismissed 15
   minutes after the end. `endpointOf`, which Teams notices use, refuses them.
2. `cloud/test/push.test.ts`; the route in `cloud/README.md`.

## Part 3: the computer

`feat(phone): send a phone's live activity its sessions' changes`

1. `core/src/phone/live.rs`, pure: `pick` (which session, the counts), `Sender` (when to
   send: on a change, 5 seconds apart, again after 25 minutes, the end once).
2. `Device.live`, `Access::set_live`, `POST /push` with `live`; the answer has
   `"live": true`.
3. The daemon: on a session's change and on a timer while a phone has an activity.
4. `push::send_live` with the event header.

## Part 4: the iPhone

`feat(mobile): show working sessions in a live activity`

1. `ArakunLiveModule`: `start`, `update`, `keys`, `forget`, the `onToken` event.
2. `src/live`: starts one when the app is on screen and a session works, hands the token
   to the computer, follows the picked computer, ends on sign-out and when switched off.
3. The switch in Settings, on by default.
4. `docs/privacy.md`, `mobile/README.md`.
