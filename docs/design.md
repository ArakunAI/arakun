# Design across surfaces

Arakun has two surfaces: the desktop app, and the Expo app in `mobile/`, which is the
iOS and Android app and the phone page browsers open. They share one set of design tokens and
the patterns below, so the same moment looks and reads the same on each one. The
brand (black and white, one amber, Geist) is in the brand book. This page is about
the interface.

Each picture shows the pattern in the dark theme on the desktop, the phone page, iOS
and Android. The iOS and Android pictures still show the native apps the Expo app replaced on
2026-12-10, not the Expo app; it follows the same patterns.

## Tokens

`design/tokens.json` holds the default theme (Arakun Black, Crisp grays):

| Group | What it holds |
| --- | --- |
| `color.dark`, `color.light` | Surfaces (background, sheet, raised, sunk), text and its three grays, borders, fills, accent, link, success, error, attention, diff colors. A color written as `["#rrggbb", alpha]` is drawn over the page. |
| `high-contrast.dark`, `high-contrast.light` | The text grays, borders and fills drawn in place of `color`'s when the system asks for more contrast: the desktop's `HIGH_CONTRAST_RAMP`, with light text lifted as in `color.light` |
| `brand` | The raccoon's paper fur and its ink, the same in dark and light. Only the Expo app reads them from here so far. |
| `status` | The color of each status: working, needs-you, success, failed, attention |
| `font` | Geist and Geist Mono |
| `radius` | `sm` 4, `md` 8, `lg` 12, `xl` 16, and `m-sheet` 28 for mobile sheets |
| `space` | 2, 4, 6, 8, 12, 16, 24, 32 |
| `text`, `type` | Text sizes, and the `kit::Type` roles with size, line height and weight |
| `size` | Control heights, and `touch` (44), the smallest touch target on mobile |
| `motion` | Durations in ms: hover 90, fast 140, base 220, slow 280, hold 700, pulse 1200 |

`tools/design-tokens.py` writes the file into the Expo app, as
`mobile/src/theme/tokens.ts`, which `src/theme/index.ts` reads. Text sizes are in
points, which React Native scales with the system text size.

Never edit a generated file. CI runs `tools/design-tokens.py --check`, which fails
when a file differs from what the script would write. The desktop app is not
generated, because `core/src/theme.rs` derives its colors from palettes and the Grays,
Spacing and Corners settings. Instead, a test in `theme.rs` reads `design/tokens.json`
and fails when the default theme no longer matches it.

To change a token:

1. Change `design/tokens.json`.
2. Change the desktop to match (`core/src/theme.rs`, `core/src/ui.rs`, `core/src/ui/kit.rs`
   or `core/src/ui/motion.rs`) and run
   `cargo test --locked --no-default-features -p arakun-core theme`.
3. Run `tools/design-tokens.py`, then export the page again and commit `mobile/dist`:
   `(cd mobile && npm ci && npm test && npm run build:web)`.

`cloud/` gets no generated files. It is under another license, so it copies values by
hand.

## Patterns

### Page header

A page starts with its title, then an optional one-line description, with its actions
on the right. No mascot in a header. On iOS a top-level page uses the large title,
and a page pushed over another uses the inline title with Back.

![The page header on each surface](design/page-header.svg)

### Empty

Shown when a list or page has nothing in it yet. It has:

- an icon or the mascot;
- one heading that says what is missing ("No sessions yet");
- one line that says how to add one;
- at most one button.

A search with no results is not empty: it says what found nothing ("No sessions match
"billing"") and has no button.

![The empty state on each surface](design/empty.svg)

### Loading

For the first 400 ms show nothing: most reads finish by then, and a flash of spinner
reads as a glitch. After that show one loading row: a small spinner and what is being
read, as a verb ("Reading sessions"). A spinner on its own is only for work inside a
control, such as a button that is sending. Nothing spins while idle.

![The loading state on each surface](design/loading.svg)

### Error

Say what failed in plain words ("Couldn't read the sessions"), then why, if it is
known, in one line. The next step is a button ("Try again"). Command output, codes
and stack traces are folded under Details, in mono, and can be copied. Never show
only a code, and never blame the person.

![The error state on each surface](design/error.svg)

### Offline

When the computer or the relay can't be reached, a banner at the top says so and
since when. What was on screen stays readable below it, as it was. The banner goes
away by itself once the connection is back.

![The offline banner on each surface](design/offline.svg)

### Status

A session has one of four states. Each looks the same on every surface:

| State | Mark | Word |
| --- | --- | --- |
| Working | A ring in `status.working` (link blue), pulsing slowly (`motion.pulse`) | "Working" with how long |
| Needs you | A dot in `status.needs-you` (amber) | "Needs you", and what it asks |
| Done | No mark | "Done" with when |
| Failed | A dot in `status.failed` (red) | "Failed" |

A state is never color alone: the word is always there for a screen reader, and on
screen wherever there is room. With Reduce motion on, the ring stays still.
Sessions that need you sort first.

![The four states on each surface](design/status.svg)

### Permission card

When an agent asks to run a command or edit a file, the card says who asks and what,
with the command in mono. Deny sits on the left and Allow on the right, near the
thumb.

- **Touch** (phone page, iOS, Android): Allow is "Hold to allow". The person holds it
  for 700 ms (`motion.hold`) while it fills, so a stray tap can't allow anything.
  With a keyboard on the phone page, pressing the button twice also works, and the
  button then says "Press again to allow". "Always allow…" takes a second step
  before it allows the rest of the session.
- **The list on a phone**: a session that waits on a permission shows the request
  with Deny and "Hold to allow" in its row, so it is answered without opening the
  session. "Always allow…" is only in the session.
- **An automation an agent asks to add, change or remove** is answered only in its
  session, on a phone too. The card there shows all of it: WHEN, DO and THEN with the whole
  prompt, where it runs and what follows. It scrolls inside when long and says so, with
  Don't allow and "Hold to allow" always in reach under it.
- **Desktop**: the card has keyboard focus, so Enter allows and Esc denies. The
  title says who asks and what ("Claude Code wants to run a command"); the command,
  the address or the diff shows once under it. The answers that reject come first,
  then the ones that allow, ending with the one Enter picks, filled, with "Enter allow · Esc deny" between them. Each button
  shows the digit that picks it, which is its place in the agent's list. The rewind
  and plan cards use the same buttons, with Cancel and "Keep planning" on the left.

![The permission card on each surface](design/permission.svg)

### Composer

The placeholder names the agent: "Message Claude Code". While the agent works, it
says "Queue a follow-up", because a message sent then waits for the turn to end. The
agent's name is the display name the app shows everywhere else ("Claude Code",
"Codex"), not its id. On the desktop a session in a swarm names its part instead:
"Message the captain" where the session leads, "Message this worker" where another
session started it.

On a phone, Send is a round amber button with an arrow at the end of the box, so the
message keeps the width. A screen reader still hears "Send".

In a browser with a mouse or a trackpad the keys are the desktop's: Enter sends, or
queues while the agent works, Shift+Enter adds a line, and Ctrl or ⌘+Enter stops the
turn and sends now. ↑ and ↓ move in the list of commands or files, Enter or Tab picks,
Escape hides it. Next to the sidebar the message has the box's whole width, and the
buttons are in a row under it with "Enter sends". A picture pasted, or dropped on the
session, joins the message. Where a finger types, the return key adds a line and only
the button sends.

On the desktop, one chip in the bar says what the next prompt runs with: the agent's
icon, the model and its reasoning level, what the session is for, a helm and "Swarm"
while the session leads a swarm, and the permissions,
in the warning color when the agent never asks. It opens one menu for all of it: the
shown agent's models, Reasoning and Fast, Focus, Swarm, the permissions, and the agents in a
strip at the bottom. The caret starts in a search field over the models: what is
typed finds the models of every agent on offer by name, id or agent, grouped by
agent with the typed letters in semibold, and the selected match of another agent
says "Uses Codex", or "Continues with Codex" in a running session. Focus and the permissions are segmented rows whose fill glides
to the pick, each with a line that says what the pick means, and pointing at a
segment previews its meaning there. Levels whose names do not fit side by side show
as a row each. Reasoning and Droid's Autonomy run from less to more, so each is a
slider: a click or a drag picks a level. Reasoning has a segment per level, filled up
to the pick, each more opaque than the one before it, and no knob. Autonomy has a
knob and names its stops under the track. Each row starts with an icon, and each focus has
its own. Swarm is one switch, "Lead a swarm", with a line that says what it does. While another agent's models show, the permissions are dimmed: they
are the levels of the agent in use. Where the bar is short of room the chip keeps its
icons, and its tooltip and name say the rest.

On the desktop, Send and Stop are two buttons at the end of the bar under the text.
Send is filled with the text color when there is something to send, so it reads in
light and dark, and it never turns into Stop. Stop shows for as long as the agent
works. Both are icons with a name and a tooltip ("Send", "Queue" while the agent
works, "Stop"), and with a draft while the agent works the bar says that Ctrl+Enter
sends now.

![The composer, waiting and working, on each surface](design/composer.svg)

### Touch feedback

On iOS and Android a few acts are felt as well as seen. Each goes through `feel` in
the Expo app's kit, the phone's own setting turns them off, and the phone page gives
none. Feedback never stands alone: what it marks is also on screen.

| When | What is felt |
| --- | --- |
| A hold to allow completes | Success |
| Deny, Stop, a message sent | One light tap |
| What was asked could not go out | Error, with the toast that says why |
| A dragged sheet passes the point where letting go closes it | One soft tap |
| Scrolling, typing, opening a row | Nothing |

### Navigation on mobile

The phone page, iOS and Android all use one model:

- **One list.** The home screen is the list of sessions on the computer, with search
  above it: Needs you first, then Working, then what is done under the day it ended
  (today, yesterday, this week, then its month). What needs you or works is a card
  that names its project and branch and shows the lines it added and removed; a
  finished session is one line with its project, branch and age. What ended more than
  a week ago is behind "Show older". A row of filters under the search stays in place:
  the project, then All, Needs you, Working and Done with how many each lists. The app
  keeps the picks for each computer. Needs you is never narrowed by project, and a
  search looks through everything and says how many it found. Holding a row opens what
  can be done with it: pin it to the top of this phone (Pinned sits under Needs you),
  mute its notifications, and on a server archive it, with Undo in the toast. On iOS and Android,
  pulling the list down asks the computer for it again. A session archived on the
  computer is left out, here and on the watch and the widgets: a button at the end of
  the list shows the archived ones, and a search finds them.
- **A swarm is one row.** Workers go under their captain's row, which carries a helm
  and a line that counts them: "6 workers · 1 needs you · 3 working · 1 failed". The
  row counts as working until its workers have finished, and the filters count rows.
  A worker that asks keeps a row of its own, so it is answered from the list, and a
  search lists every worker it finds. A captain with no worker yet has the helm alone.
- **New session** is a floating + button at the bottom right, within reach of the
  thumb. It is turned off while no computer is connected.
- **The computer's name** is the title. With an account and more than one computer,
  tapping it switches computers.
- **The account button** at the top right opens a sheet with the signed-in account,
  the computers, Automations, Plan limits, Settings and Reconnect.
- **Automations** are listed by computer and project, for every computer of the account.
  A row says what starts it and how its last run went, and has its switch; one that runs
  by hand has none. One that can't start says why, as on the computer: `Needs GitHub`,
  or in red what is wrong with its schedule. It opens the automation's History, with Run
  now. One that merges a pull request asks first in a sheet, `Merge #64 now?`, with
  Cancel and "Hold to merge #64". They are made and changed on the computer.
- **A session** opens over the list. Back returns to the list where it was: the swipe
  on iOS, the system Back on Android, and the browser's Back on the phone page.
  Holding the Back button lists the other sessions that need you and the pinned ones,
  to go straight to one. Under a captain's title a line counts its workers and opens
  them in a sheet, as the cards subagents have: the ones that need you first, each
  with its state and what it asks or where it runs. A card opens its worker. Under a
  worker's title the line names its captain and opens it.
- **A notification** opens its computer's list with the session over it, so Back lands
  in the list.

From 900 points wide (a browser on a laptop, a tablet held sideways) the list is a
sidebar, with the screen next to it:

- **The sidebar** has the computer's name, New session, the search, the project
  filter, every session, and Automations, Plan limits, Settings and the account at the bottom. Its
  groups are Needs you, Working and Done. A captain's row has the helm, and its line
  starts with its workers. The list shows in one place only, never in the pane as well.
- **With no session open**, the pane is a new session's message box. On the way in, the
  first session that needs you opens instead.
- **The changes** of a session open next to it from 1280 points, and stay open from one
  session to the next; a narrower window has them in a sheet.
- **No Back** on a screen the sidebar leads to. What a screen shows is at most 760 points
  wide, and a button is as wide as its words.

In a browser, what the mouse is over is lit, the keyboard's focus has an amber ring
(a message box shows it on its border), and a button with only an icon shows its name
after a moment. Ctrl or ⌘+K goes to Search sessions, and ↓ from there into the list.
The tab is named after the session, with how many need you: "(2) Fix the relay
reconnect".

The desktop keeps its sidebar.

![Navigation on each surface](design/navigation.svg)
