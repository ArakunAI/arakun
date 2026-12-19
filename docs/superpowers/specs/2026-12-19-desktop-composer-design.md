# The composer on desktop

Status: approved on 2026-12-19. Mockups: `artifacts/desktop-composer.html`, today
beside the proposal for every state, in dark and light. Plan:
`docs/superpowers/plans/2026-12-19-desktop-composer.md`.

## Why

The composer is where every session starts and goes on, and its main action is to
write a message and send it. A look at the running app (0.45.1, macOS) and at
`src/shell/composer/` found these:

- **Send is hard to read.** The button is `gpui::white()` in both modes, so in light
  mode a ready message has a white button on a near-white card. It has no name, no
  tooltip and no Tab stop.
- **One button, three meanings.** It is Send, Stop (while the agent works and the
  draft is empty) or dimmed. With a draft while the agent works there is no Stop to
  click, and nothing says that Enter queues or that Ctrl+Enter sends now.
- **Completion moves the page.** The list for `@`, `/` and `!` is drawn inside the
  card, which grows by up to 230 px. On the start screen the raccoon's face folds
  away while it is open. Rows are bare paths in mono. While the files are read, when
  nothing matches, and for an agent that lists its commands only after it starts,
  nothing shows, so `/` looks broken.
- **What waits with a draft has four looks.** Files are 64 px tiles, pastes and notes
  26 px chips, a dropped session an outlined chip, each on its own row. The cross on a
  picture shows only under the pointer.
- **Long drafts are cramped.** The text stops at 160 px and scrolls with no scrollbar.
- **Small things.** The placeholder is `text_faint`, which `theme.rs` keeps for marks
  that need not be read. The card has no border until it is focused. A note ("Saved
  as !retry") pushes the text down a line. A file dragged over the card only changes
  its border. In a narrow pane the chips wrap onto a second line. The attach button
  and the chips have no role or name (`a11y_baseline.txt` counts eight in `view.rs`).

## What it does not do

- Change what is sent, the keys, the queue, or the secret and cold-session notices.
- Change the phone page, iOS or Android. Their composer already has a named Send and
  a separate Stop; this brings the desktop to the same model.
- Add voice input, formatting, or a menu behind **+**. **+** still opens the file
  picker in one click.
- Move the agent, focus and permissions chips out of the composer.

## The design

### Send, stop and the bar

- **Send** is 28 px, filled with `theme::content()` and drawn in `theme::background()`
  when there is something to send, as `ui::button`'s primary kind is. With nothing to
  send it is `fill_selected` with a `text_faint` arrow and is not a button. Its name is
  "Send" and its tooltip "Send (Enter)", as the kit writes a shortcut. While the agent
  works they are "Queue" and "Queue (Enter)".
- **Stop** is its own outlined button left of Send for as long as a turn runs, named
  "Stop", tooltip "Stop (Esc)". Send no longer turns into it.
- **The hint** moves out of the chips to the right of the bar. Empty draft:
  `/ commands  @ files  ! prompts`. A draft while the agent works: `Ctrl+Enter sends
  now` (⌘ on macOS, through `platform::shortcut_label`). In a session the usage and
  the context share take its place when the draft is empty, as today.
- **A note** (a prompt was saved, the file picker is missing) shows in the hint's
  place until the next key. The text does not move.
- **The card** has `border_subtle` at rest and `border_strong` with the focus. The
  placeholder is `text_subtle`.
- **Names and Tab.** Attach, each chip, Stop and Send are buttons with a name (a chip's
  is its tooltip and its value: "Agent, model and reasoning: Claude Code, Opus 5.5
  High"). Tab from the text goes attach, chips, Stop, Send, with the focus ring;
  Shift+Tab in the text still steps the permissions.

### Completion

A list over the card, anchored to its top left, on the `dialog` surface with the
menu's radius and shadow. Nothing under it moves. Up to eight rows show; more scroll,
up to the first fifty matches.

- **Header:** what the list holds ("Files", "Commands and skills", "Saved prompts")
  and how many match.
- **A file row:** the icon for its kind (`file_icon`), its name with the typed letters
  in `content` and semibold, then its folder in `text_subtle`. The folder is what gets
  cut when the row is short of room, so the name always shows.
- **A command or skill row:** `/name` in mono, its description, and where it comes
  from at the end ("skill", the agent's name, "Arakun" for `/stage`).
- **A prompt row:** a pin when pinned, `!name` in mono, its first words.
- **Footer:** `↑↓ move · Enter insert · Esc close`; for prompts also `Alt+P pin ·
  Alt+D delete · Ctrl+S save the draft`, as today.
- **Loading:** "Reading the files of this environment…", and the same for skills.
  **No match:** "No file matches", "No command matches", "No prompt matches": what
  was typed is in the text right under it. **Nothing yet:** "Codex lists its commands
  once the session starts". With no rows, Enter still sends, except after `!`.
- It comes in with `motion::rise` and leaves with `motion::Leaving`; nothing loops.
- The list has the role of a list box named by its header. The focus stays in the
  text, so the selected row and an empty list's reason go to the announcer. Keys are
  unchanged: ↑ ↓ Tab Enter Esc, and Ctrl+Enter sends past it.

### One tray for what waits

One wrapping row above the text. Pictures stay pictures at 48 px. Everything else is
one chip, 28 px: icon, name, a size or kind in `text_subtle`, and a 20 px cross that
is always there. Each item is a button named "Open …" with a "Remove …" button that
Tab reaches.

Review comments and annotations fold into one chip each ("3 review comments") that
opens their list over the card, on the completion list's panel, with a cross on each
row. Esc or a click elsewhere closes it. "Clear notes" sits at the tray's right. With
review comments waiting, Send carries the words "Submit review"; the separate button
goes, since both did the same.

A picture's cross sits on its corner and is always there, as the chips' are. Past a
row of pictures and two of chips the tray scrolls.

### Long drafts, drops and narrow panes

- The text grows to 40% of the pane's height (of the window's, on the start screen),
  never under 160 px, then scrolls. A thin bar at its right edge shows where the view
  is in the draft; it is a mark, not a handle: the wheel and the keys scroll. The text
  fades at an edge it is hidden behind.
- A drag over the card covers it with what the drop does: "Drop to attach" for files,
  "Drop to add this session as context" for a session.
- When the bar runs out of room, these give way in order: what it says beside the
  buttons (the key hints, the token count), then the chips' words (icons stay, with
  tooltip and name). The context share stays: it is the one that asks for something.
  The bar never wraps. Widths are taken from the bar as it was last drawn, since a
  label's width is only known once it is.
- A note is never cut short. Where it does not fit beside the chips they fold to
  icons for it, and where even that leaves no room it takes a line of its own over
  the bar until the next key.

## States

| State | What shows |
| --- | --- |
| Empty | The placeholder names the agent; the hint teaches `/`, `@` and `!` |
| Ready | Send lit |
| The agent works | "Queue a follow-up", Stop beside a dimmed Send; with a draft, Send lit and the Ctrl+Enter hint |
| A lot | A long draft scrolls at 40% of the pane; many waiting items scroll at three rows; a long path keeps its file name |
| Loading, no match | A row in the completion list says so |
| Held | The secret, cold-session and limits notices, unchanged |
| Server not connected | The notice in the session, unchanged; the draft stays |
| Narrow pane, large text | The bar gives way in the order above and never wraps |
| Light, dark, high contrast | Only `theme` tokens; the mockup's switch shows both modes |

## Words

New keys in `locales/en.arb`, each with its description: "Send", "Queue", "Stop",
"Send (Enter)", "Queue (Enter)", "Stop (Esc)", "prompts", "sends now", "Files",
"Commands and skills", "Saved prompts", "skill", "move", "insert", "close", "pin",
"delete", "save the draft", "Reading the files of this environment…", "Reading the
skills of this environment…", "This environment has no files yet", "No file matches",
"No command matches", "{agent} lists its commands once the session starts",
"Drop to attach", "Drop to add this session as context", "Clear notes", and the names
of the chips. `composer-prompts-none` and `composer-prompts-no-match` stay;
`composer-prompts-keys` and `composer-prompts-how-to-save` go, since the footer's
keys say both.

## Parts

Each is one pull request, stacked in this order.

1. **Send, stop and the bar.** `view.rs` (`render_bar`, `render_send`, `render_chips`),
   the flash. `docs/design.md` "Composer" gains the rule for Send and Stop, and
   `docs/shortcuts.md` gains Tab.
2. **Completion.** `render_completion` becomes a list over the card; `completion.rs`
   keeps the match ranges and gains the loading and empty rows.
3. **One tray.** `render_file_row`, `render_paste_row`, `render_note_row` and
   `render_context_row` become one row and one chip; the notes list.
4. **Long drafts, drops and narrow panes.** The text's height, the scrollbar, the drop
   cover, and the order in which the bar gives way.

`a11y_baseline.txt` and `spacing_baseline.txt` go down for `view.rs` and `paste.rs`
as each part lands.

## Decided against

- **A "Send" button with a word**, as on the phone. The bar holds three chips and the
  usage; an icon with a name and a tooltip fits, and the words come back for "Submit
  review", where they say something Send does not.
- **A menu behind +** (attach, mention, command, prompt). It adds a click to the
  common case, and the hint teaches the three keys.
- **A red Stop.** Stopping loses nothing: the queue pauses and the draft stays.
- **Small picture chips.** A 28 px thumbnail cannot tell two screenshots apart.
