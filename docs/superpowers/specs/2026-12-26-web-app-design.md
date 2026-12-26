# Web app design

Status: approved on 2026-12-26. Mockups: `artifacts/web-app-design.html`.

## Why

[The phone app design](2026-12-19-mobile-design-and-ux-design.md) changed the screens
at phone width and left the wide window alone. The page was looked at in demo mode at
1280 and 1100 points, dark:

1. From 1200 points the sidebar and the Sessions screen list the same sessions, and
   New session and the computer's name each show twice.
2. Below 1200 there is no sidebar: the phone's list is stretched over the window, and
   an open session hides it.
3. The changes open in a sheet over the session, so nobody can read a diff and answer
   at the same time.
4. Enter adds a line and sends nothing. No other key does anything, and only the
   sidebar shows a hover.
5. Screens reached from the sidebar still have Back, and Hold to allow and Start
   session are as wide as the pane.

## What it does not do

- Change a phone-width screen, except the words in part 1.
- Add a color, a corner or a text size, or change the protocol.
- Make Allow a plain click. The hold stays with a mouse.
- Edit files. The changes stay read-only.

## 1. The sidebar is the list

`WIDE` goes from 1200 to 900 points, on every platform, so a tablet on its side gets it
too (part of ARAKUN-732). Top to bottom: the computer, which opens the computer
switcher; New session; Search sessions; Needs you, Working and Done; then Plan limits,
Settings and the account, fixed at the bottom. The Sessions item goes. A row gains its
branch and its change, as the phone's row has. "Show 14 older" unfolds the rest in
place. The rows are a `SectionList`, so 500 of them scroll.

The pane loses Back where the sidebar leads to the screen. A session's header runs the whole
width of the pane, its content is at most 760 points wide, and buttons are as wide as
their words, with a minimum for Hold to allow.

With no session open, `/` shows New session: the message box, then the project, branch
and agent as chips. On arrival the first session that needs you still opens first.

"Tap twice" and "on this phone" become words that are true with a mouse and in a browser.

## 2. Changes beside the session

From 1280 points, "3 files +38 −9" in the header opens a panel of 460 points on the
right: the files on top, the picked file's diff below. The button closes it again, and
so does Escape while the focus is in it. It stays open from one session to the next.
Below 1280 the sheet opens, as today. Both draw the same `ChangesList` and `DiffList`.

## 3. Keyboard

Where the pointer is fine (`(pointer: fine)`), on the web only:

| Key | What it does |
| --- | --- |
| Enter | Sends, or queues while the agent works. Not while an input method composes a word |
| Shift+Enter | Adds a line |
| Ctrl or ⌘+Enter | Stops the turn and sends now |
| ↑ ↓, Enter or Tab, Escape | Moves in the list of commands or files, picks, hides it |
| Ctrl or ⌘+K | Goes to Search sessions; ↓ moves into the rows |

A picture pasted or dropped on the session joins the message, at most `MOST_SHOTS`.

## 4. Mouse and browser

Hover on every control of the kit, an amber focus ring in place of the browser's blue,
and the name of an icon button after a moment. The browser tab is named after the
session, with how many need you: "(2) Fix the relay reconnect".

## States

| State | What the person sees |
| --- | --- |
| No sessions | "No sessions yet" in the sidebar, New session in the pane |
| Connecting | A loading line in the sidebar's list; the pane says "Reaching the computer" |
| Offline | The computer's row says Away; New session is off; the banner in the pane, as today |
| Search finds nothing | "No sessions match" under the search box |
| 500 sessions, a 90-character title | The list scrolls between fixed ends; a title is cut on one line |
| No changes in the session | No button in the header; an open panel says "No files changed" |
| Changes still loading | "Reading the changes" in the panel |
| The window gets narrower than 1280 | The panel closes; the button opens the sheet |
| Large text | The change drops under the title before the title loses width |

Screen readers: the sidebar is a navigation landmark, the panel a complementary one
named "Changes". Focus moves into the panel when it opens and back to its button when
it closes. The panel does not slide, so Reduce Motion has nothing to change.

## Parts

Four pull requests in one stack, in the order above, each with `mobile/dist` rebuilt and
checked at 390, 900, 1280 and 1440 points, dark and light. Part 1 also updates
"Navigation on mobile" in docs/design.md, and part 3 "Composer".
