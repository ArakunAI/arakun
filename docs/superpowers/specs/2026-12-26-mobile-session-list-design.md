# Phone app: a session list for hundreds of sessions

Status: approved on 2026-12-26. Mockups: `artifacts/mobile-session-list.html`.

## Why

Someone with about 300 sessions wrote that the iOS app's list makes it easy to lose the
session they are after. The list was looked at in demo mode at 390 points with 300
made-up sessions. It is about 30 screens long, and four things make a session hard to
find:

1. The computer sends `settled` (archived) with every session and the app ignores it,
   so archived sessions are listed. The desktop hides them. The watch apps and the
   widgets take their rows from the same list.
2. Everything but Needs you is under its project. The second project starts after
   every session of the first, the order by time is lost, and the heading scrolls
   away.
3. A finished session is a card as tall as one that needs you, and most read
   "Done · 9d ago · main".
4. Nothing keeps the session someone is busy with in place: it moves as others change.

[The phone app design](2026-12-19-mobile-design-and-ux-design.md) said of a long list
"Nothing is hidden or folded". This replaces that line.

## What it does not do

- Add a tab bar, a token, a color or a text size.
- Change the protocol. Archive and Restore use `archive_sessions` and
  `restore_sessions`, which a server already carries out. The app on a computer
  answers that archiving is done in its own window, so the row's sheet offers Archive
  only on a server; the desktop side is ARAKUN-1530.
- Sync pins. A pin is kept on the phone, per computer.
- Change the transcript, sign-in, pairing or Settings.

## 1. The list

**What is listed.** A session with `settled` leaves the list, the watch snapshot and
the widgets. An older computer sends no `settled`, and then everything lists.

**The order**, the same as the wide sidebar: Needs you, Pinned, Working, then Done
under the day it ended (Today, Yesterday, This week, then by month). Done shows the
last seven days; "Show 25 older" unfolds the rest in place. Under it, "Show 259
archived" unfolds the archived ones the same way.

**The rows.** Needs you, Pinned and Working stay cards, and name their project. A
finished session is a flat row of one line: the title, cut at the end, then the
project and the age. About 13 fit a screen where 6 did.

**docs/design.md** "Navigation on mobile" changes with it: the phone's groups become
the sidebar's.

## 2. Narrowing it

**Filters**, a row of chips under the search that stays while the list scrolls: the
project first (it opens a sheet of projects, the freshest first, each with its count
and whether one needs you), then All, Needs you, Working and Done with their counts.
The picks are kept on the phone. The Needs you count is always of every project.

**Search** looks through everything, archived sessions too, which it marks. It matches
the title, project, environment, agent and now the pull request, and says how many it
found.

**Hold a row** for its sheet: Pin to the top (or Unpin), Mute notifications, Archive.
Archive shows a toast with Undo. A screen reader gets the same three as the row's
actions.

## States

| State | What the person sees |
| --- | --- |
| No sessions, loading, cannot reach | As today |
| Everything archived | "No open sessions", with "Show 259 archived" under it |
| A filter with nothing in it | "No working sessions in arakun", and Clear filters |
| A 90-character title | Two lines in a card; one line, cut, in a flat row |
| An older computer, or the app on a computer | The row's sheet has no Archive |
| Offline | The list as last heard; Pin works, Archive is off |
| Large text | A flat row puts the project and age under the title |
| A wide window | The sidebar gets the same rule for archived sessions, Pinned and the project filter |

## 3. The rest of the app

Seen while every screen was open:

- **All computers** draws every row at once, by computer only. It gets this list, with
  a computer chip.
- **A session's header** cuts the agent off. The line under the title may take two
  lines.
- **Plan limits** marks Claude Code and Codex with the same letter. Each agent gets two
  letters: "CC" and "Co". The marks in `public/` are files a browser loads; iOS and
  Android have no drawing of them.
- **New session** shows a bare "1h" under a project. It becomes "Last session 1h ago",
  and the list has a search box from eight projects on.
- **From a session**, holding Back lists what needs you and what is pinned.

## Decided against

- **Folding each project**: the order by time is still lost, and eight headings fill
  two screens.
- **Only hiding archived sessions**: part of this, but no help to someone who archives
  nothing.
- **Tabs for the states**: docs/design.md has one list.
- **Swipe to archive**: a stray swipe removes a session.

## Parts

One stack, in this order; each rebuilds `mobile/dist`.

1. **Archived sessions leave** the list, the sidebar, the watch and the widgets; a
   button unfolds them; search finds and marks them.
2. **The order and the rows**: state and day, flat rows, "Show older", in the list and
   All computers.
3. **Filters**: the chips and the project sheet.
4. **Pin and the row's sheet**, with Archive and Undo.
5. **The rest**: the header, Plan limits' marks, New session's line, Back's list.

None can be tried on iOS or Android here; each pull request says so.
