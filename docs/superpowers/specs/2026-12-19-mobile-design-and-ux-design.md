# Phone app design and UX

Status: approved on 2026-12-19. Mockups: `artifacts/mobile-design-and-ux.html`.

## Why

The app's screens are consistent: one theme, one kit, the states of
[docs/design.md](../../design.md) on every screen. What is left is in how it is used.
The app was looked at screen by screen in the browser at 390 points wide, in demo
mode, and the code was read for what a browser does not show (the keyboard, touch
feedback, pulling). Six things came out of it:

1. A row of the list leaves out the branch and the size of the change, which the
   computer sends, so two sessions of one project read the same. The only way to ask
   the computer again is Reconnect in the account sheet. The computer's name does not
   switch computers, though "Navigation on mobile" says it does.
2. A permission can be answered from a notice and from the watch, but not from the
   phone's own list: each one is open, read, hold, back.
3. Send is 80 points wide and leaves the message box 210 of 390.
4. New session puts three rows of settings above the message. On the full form the
   message is under every project and agent.
5. A sheet draws a grabber that cannot be dragged, fades in instead of sliding up, and
   nothing lifts it above the keyboard.
6. The one touch feedback, when a hold completes, is `Vibration.vibrate`, which on an
   iPhone is the long buzz whatever length is asked for.

Two of these were read from the code and not seen on a phone: the keyboard covering a
sheet (5, and the "now" picture of 4) and the buzz (6). The first part that touches
them checks them on a device before it changes anything.

## What it does not do

- Add a tab bar. One list with the account sheet stays.
- Allow from a swipe on a row. The hold exists so a stray touch allows nothing.
- Add a token, a color, a type size or a corner. Layout and behavior only.
- Show agents' logos in rows.
- Change the transcript, Settings, Plan limits, sign-in, pairing, the sidebar of a
  wide window, the watch apps or the widgets.
- Change the protocol. Everything here uses messages the computer already reads.

## 1. The list

**The row.** Line one is the mark, the title (two lines at most) and, when the session
changed files, `+added −removed` in mono, in the diff colors, right of the title.
Line two starts under the title, not under the mark, and ends with where the session
runs: the environment's name when it differs from the project's, and in Needs you,
which mixes projects, `project · environment`. A done row keeps the mark's empty slot,
so every title starts on one edge. The screen reader's label gains "24 lines added, 6
removed" and the branch.

**Pull to refresh**, on iOS and Android: pulling the list down calls the link's
`retryNow()`, and the spinner stays until the inbox comes or the link says it is
offline. On the web the browser's reload does this, and Reconnect stays in the
account sheet on every platform.

**The computer's name.** Signed in with more than one computer, the title is a button,
"studio, switch computers", with a small chevron. It opens a sheet with the Computers
group the account sheet has (each computer, All computers). With one computer, or on
the page a computer serves itself, it stays plain text.

**A lot.** The list becomes a `SectionList`, so 500 rows scroll without drawing all
of them. Nothing is hidden or folded.

| State | What the person sees |
| --- | --- |
| Empty, loading, cannot reach | As today |
| Normal | The rows above |
| No change counts, or env equal to project | Those parts are left out; the line ends earlier |
| A 90-character title, a long branch | The title wraps to two lines; line two is cut at the end |
| Offline | The banner; a pull tries again and settles when the link gives up |
| Large text | The change counts drop under the title before the title loses width |

## 2. Answer from the list

A Needs you card whose session waits on a permission, and whose `asks` carries the
request's id (`call`), shows who asks ("Claude Code asks permission"), the
request's title, a command or a path, in mono on one line, and two buttons: **Deny** on the left and **Hold
to allow** on the right, the `HoldButton` of the session. Allow sends the request's
allow-once option and Deny its reject-once option through `replyFromNotice`, as a
notice's buttons and the watch do. "Always allow" stays in the session. The top of
the card, down to the request, opens the session. The list has no options, so the
session is opened to read them and closed again, as the watch's bridge does.

| State | What the person sees |
| --- | --- |
| A question or a secret | One line, as today; the card opens the session |
| An older computer (no `call`) | One line, as today |
| Sent | The buttons give way to "Sending"; the card leaves when the inbox says so |
| Answered elsewhere first | The card leaves; a toast says "Already answered" |
| Could not send | The buttons come back; a toast says "Not sent. Open the session to answer." |
| Offline | The request stays readable; both buttons are off |
| Several | Each card has its own buttons |
| Keyboard, on the page | Tab reaches Deny, then the hold; pressing the hold twice allows |

Words go through `ui-copy` when it is built.

## 3. The message box

Send becomes a round button the size of Add photos, with the arrow alone. Its name for
a screen reader stays "Send", and it stays off while there is nothing to send. The
box gets about 40 points more. The arrow is a new icon, `arrow-up02`: `arrow-up01` is a
chevron, which alone reads as "expand". "Composer" in docs/design.md says it; its
drawing shows no Send and stays.

## 4. New session

**The sheet.** The message box is first and has the cursor. Under it are three chips:
the project, the branch, and the agent with its model. A chip opens its choices in
place, as its row does today; chips wrap to a second line when their names are long.
"More options" and Start stay on the last line. A chip with one choice (one project,
one branch) is drawn without the chevron and does nothing.

**The full form** (`/new`). The same order: the message, then Where (Project,
Branch), then Who (Agent, then one row per setting the agent offers, such as Model
and Reasoning). Each is one row with its value on the right, and opens its list in a
sheet. Start session stays at the bottom edge, above the keyboard.

| State | What the person sees |
| --- | --- |
| Reading models | Under Agent, one line says "Reading models"; Start works with the agent's default |
| The agent offers no settings | No rows under Agent |
| A long project or branch name | Cut at the end in a chip or a row; whole in its list |
| Offline | Start is off, as today |

## 5. Sheets

- **Opening.** The sheet slides up from the bottom edge in `motion.base`, while the
  dimming fades in.
- **Closing.** The scrim, Back and Escape as today, and a drag down: the sheet follows
  the finger, closes past a third of its height or on a flick, and settles back
  otherwise. The dimming fades with it. While everything in the sheet fits, a drag
  anywhere on it pulls it. Once its content scrolls, a drag there scrolls, and the
  grabber and the title are what pulls the sheet.
- **The keyboard.** A sheet moves up by what the keyboard covers.
- **Reduce Motion.** Nothing slides; a drag still closes on release.
- **A wide window.** The card in the middle is unchanged and does not drag.
- **Screen readers.** The grabber is hidden from them; the escape gesture and the
  Close button of the scrim stay.

This is the responder handlers of a `View` and `Animated` in `src/ui/Sheet.tsx`, with
no new package.

## 6. Touch feedback

One file in the kit, `src/ui/haptics.ts`, over `expo-haptics` (a new package, added
with `npx expo install`), with `haptics.web.ts` beside it that does nothing, so the
page's bundle leaves the package out. The system's own setting turns it off. On
Android the package adds the `VIBRATE` permission, which asks the person nothing.

| When | What is felt |
| --- | --- |
| A hold to allow completes | Success |
| Deny, Stop | Light |
| A message is sent | Light |
| An answer or a message could not be sent | Error, with the toast |
| A sheet passes the point where letting go closes it | Soft |
| Scrolling, typing, opening a row | Nothing |

`Vibration.vibrate` leaves `HoldButton`.

## Also

`StatusMark` and `Spinner` pass `importantForAccessibility` to a DOM element on the
web, which React warns about on every screen. Part 1 fixes it.

## Parts

Six pull requests in one stack, in this order. Only 2 needs 1, and 6 needs 2 and 5;
the rest are stacked because each rebuilds the same `mobile/dist`.

1. **The list**: the row, pull to refresh, the computer's name, `SectionList`.
2. **Answer from the list.**
3. **The message box.**
4. **New session**: the sheet and the full form.
5. **Sheets**: the drag, the slide, the keyboard.
6. **Touch feedback.**

Each rebuilds `mobile/dist`, adds what it draws to the gallery where it is a part of
the kit, and is checked in the browser at 390 and 1280 points, dark and light. None
can be tried on iOS or Android here; each pull request says so.
