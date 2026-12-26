# The session view on desktop

Status: approved on 2026-12-26. Mockups: `artifacts/session-view.html`, today beside the
proposal for each part, in dark and light. Issue: ARAKUN-1514.

"Chat" here is the session view: the transcript of a session and the cards in it. The
composer under it was redesigned on 2026-12-19
(`2026-12-19-desktop-composer-design.md`) and is not part of this.

## Why

A session is read far more than it is written to, and its main action is to answer
the agent when it asks. A look at the running app (macOS, dark and light, a seeded
session and a stand-in agent that works, asks and stops) and at
`core/src/agent/view/` found these:

- **The permission card does not follow its rule.** `docs/design.md` says the card
  names who asks and what, with Deny on the left and Allow on the right. The card
  asks "Allow run npm publish --access public?": the command a third time (it is in
  the row above and in the box below), and nobody named. Allow, Always allow and
  Reject sit together on the left, Allow first. They are plain boxes with no role, no
  Tab stop and no focus ring.
- **A request that comes while you read further up is easy to miss.** The one sign is
  a 24 px arrow with no name. It looks the same whether the agent wrote a line or
  waits on you.
- **No key moves through a session.** Page Up and Page Down do nothing, and there is
  no way to step from prompt to prompt.
- **Code in a prompt shows its backticks**, in the text font, and a long prompt folds
  in the middle of a fence. Copy, rewind and the time show only under the pointer, at
  20 px, without names.
- **A finished Tasks card stays open** in every settled turn: five struck-through rows
  take about 160 px.
- **Folded work hides what failed.** "Edited 2 files · Ran 2 commands" says nothing of
  the command that exited with 1.
- **Command output can't be copied** from its card; a code block in a reply can.
- **Folds and rows are not controls.** "Worked for", a phase, a tool row and the files
  chip have no role and no name: `a11y_baseline.txt` counts 28 across the view. A
  dozen strings are not in `locales/en.arb` ("You", "1 file", "tokens", "Tasks",
  "Rewind", "Cancel").

## What it does not do

- Change the composer, the queue strip over it, the outline, the find bar or notes on
  selected text.
- Change how a reply is drawn: its text, tables, code blocks and diffs stay.
- Change the phone page or the Expo app. Their permission card follows the rule
  already.
- Change what an agent is sent or what it may do. The same options answer a request,
  with the same keys.
- Move the raccoon, or change the width of the column.

## The design

### The permission card

- **The title says who asks and what**, in words: "Claude Code wants to run a
  command". The agent's name is its display name. What it asks shows once, under the
  title: the command or the address in mono, a diff for an edit, the tool's own title
  for anything else.

  | The tool | Title |
  | --- | --- |
  | A command | "{agent} wants to run a command" |
  | An edit, a new file | "{agent} wants to edit {file}", "… to write {file}" |
  | A delete, a move | "{agent} wants to delete {file}", "… to move a file" |
  | A read | "{agent} wants to read {file}" |
  | A fetch | "{agent} wants to open a page" |
  | Anything else | "{agent} wants to use a tool" |

- **Deny on the left, Allow on the right.** The options that reject come first, then
  the room between, then the options that allow, ending with the one that allows
  once. That one is the primary button; the rest are outlined. The buttons keep the
  names the agent gives them.
- **They are buttons**: `ui::button`, with a role, a name, a Tab stop and the focus
  ring. Tab walks them left to right.
- **Keys stay as they are.** Enter allows, Esc denies, and a digit answers the option
  the agent listed in that place, so 1 still allows. Each button shows its digit as a
  keycap. The hint "Enter allow · Esc deny" sits between the two groups, and reads
  "Click here to use the keyboard" while the card has no focus, as today.
- **The rewind card and the plan's Approve card** get the same buttons, with Cancel
  and Keep planning on the left.
- The amber hairline, the shield and the reason a secret file is asked for stay.

### What waits below, and moving by key

- **The jump button says what waits out of view.** It is one 32 px button that changes
  shape (ARAKUN-1549, mockup in `artifacts/jump-button.html`): a circle named "Jump to
  latest", with its key in the tooltip, that opens to show words when there is something
  to know.

  | What waits | The button |
  | --- | --- |
  | Nothing new | The arrow alone |
  | The agent wrote more since you scrolled away | "New below" |
  | A permission or a secret the session waits on | Amber: a dot, "Needs you" and what for ("Run a command") |

  While the agent works, a ring in the working color turns around the arrow. "Needs you"
  is the word and the color of that state everywhere else (`docs/design.md`, Status).
  Then the button is named "Go to the request": a click goes to the card, and the arrow
  points up when the card is above the view, also from the end of the session.
- **Keys**, from the composer or the transcript:

  | Key | Does |
  | --- | --- |
  | `PgUp` / `PgDn` | Scroll the session by a page |
  | `Shift+PgUp` / `Shift+PgDn` | Go to the prompt before or after the one on screen |
  | `Ctrl+End` | Jump to the latest |

  Each is an action in `src/keymap.rs`, so the palette and `arakun action` run them
  too. `Alt+↑` and `Alt+↓` already switch environments.
- Going to a prompt puts it at the top of the view. The button, `Ctrl+End`, the prompt
  keys and a click on the outline share one smooth scroll; with Reduce motion they jump.

### Prompts

- **Code reads as code.** Text between backticks and in a fence is set in mono, and
  the fence's own lines are not drawn. Nothing else is read as Markdown: a prompt
  shows what was typed, so `*args` and `# no heading` stay as they are.
- **A long prompt folds at a line**, six lines in, never inside a word. "Show more"
  and "Show less" stay.
- **Copy and rewind are buttons**: 24 px, named "Copy" and "Rewind to before this
  prompt", each with a tooltip and a Tab stop. They show under the pointer as today,
  and also while one of them has the focus. The time stays beside them.

### A settled turn

- **Finished tasks fold.** Once a turn has settled and every task is done, the Tasks
  card is one line: the icon, "Tasks" and "5 of 5 done", with a chevron that opens
  it. While the turn runs, and when it ended with tasks left, the card stays open:
  what is left is the news.
- **A folded phase counts what failed**: "Edited 2 files · Ran 2 commands · 1 failed",
  the count in the error color with its cross. The "Worked for" row does not: agents
  fail a command on the way to a fix, and the row would cry wolf.
- **Command output has Copy.** The card's first line gets a copy button for the
  command and, once it has output, one for what is shown. A value that is hidden as a
  secret is asked about first, as a code block does.

### Every fold and row is a control

- "Worked for", a phase, a tool row, a subagent's row, the files chip, "Show more", a
  pasted-text chip and the Tasks fold get the role of a button, a name that says what
  opening shows ("Worked for 1m 11s, 2 files changed"), and whether they are open.
- The strings still written in the code move to `locales/en.arb`: "You", the file and
  token counts, "Tasks", the rewind card's words and the names above.
- `a11y_baseline.txt` goes to zero for `view.rs`, `cards.rs`, `tool_rows.rs` and
  `diffs.rs`.

## States

| State | What shows |
| --- | --- |
| Empty | A new session shows the start screen, unchanged |
| Loading | A session read from a server shows its loading row, unchanged |
| Working | The live header, the open phase and its running row, unchanged; Tasks open |
| Waiting on you | The card with Deny left and Allow right; scrolled away, the pill says "Needs you" |
| Settled | Tasks folded when all are done; a phase with a failure says how many |
| A lot | Ten options wrap onto a second row, rejects first; a 90-character file name is cut in the title and whole in the tooltip; a prompt of 500 lines folds at six |
| Error | Notices and "Exited with code 1" as today |
| Server not connected | The notice in the session, unchanged; the keys still scroll |
| Narrow pane, large text | The card's hint goes first, then the two groups take a row each, Allow's below; the pill keeps its words |
| Light, dark, high contrast | Only `theme` tokens; the mockup's switch shows both modes |

## Behavior

- **Focus.** When a permission comes, the card takes the keyboard, as today. After an
  answer the focus goes back to the composer. Tab from the card's last button goes to
  the composer.
- **Screen readers.** The card is announced with its title and what it asks. The jump
  button is named "Jump to latest", with "New below" as its value, or "Go to the
  request" with "Needs you" and what is asked. A
  fold says "expanded" or "collapsed".
- **Motion.** The jump button rises in with `motion::rise` as a circle and opens. Its
  width and color ease over `BASE` as its words change, the old words gone before the
  new ones come, and it closes to a circle as it leaves (`motion::Leaving`). When a
  request arrives one ring leaves the button, and beside "Needs you" the waiting ring
  of the live header beats. The arrow runs through once under the pointer. The page
  keys ease over `SLOW`. A jump takes `SLOW` to twice that by its distance, starts and
  lands softly, and works out what is left on every frame, so it lands right while text
  streams in; past two and a half screens it skips the middle, where it moves fastest.
  After a jump to a request the card's border lights up once. A wheel or a drag ends
  any of these at once. The Tasks fold opens with the fold the trail uses. The
  loops, the waiting ring and the ring round the arrow, turn only while the session
  waits or works and the window is in front.
- **Platforms.** `Ctrl` reads `⌘` on macOS through `platform::shortcut_label`. A Mac
  laptop has Page Up, Page Down and End on `Fn` with the arrows.

## Words

New keys in `locales/en.arb`, each with its description: the six titles above,
"Jump to latest", "New below", "Needs you" (the status word that exists),
"Scroll the session up", "Scroll the session down", "Go to the prompt before",
"Go to the prompt after", "Copy", "Rewind to before this prompt", "You",
"{done} of {total} done", "{count, plural, one {# failed} other {# failed}}",
"Copy the command", "Copy the output",
"{count, plural, one {# file} other {# files}}", "{count} tokens", "Tasks",
"Rewind", "Rewinding…", "Cancel", "Restore", "Delete".

## Parts

Each is one pull request, stacked in this order.

1. **The permission card.** `cards.rs` (`permission_card`, `plan_permission_card`,
   `rewind_card`), the titles in `tool_rows.rs`. `docs/design.md` "Permission card"
   gains the order of several options and the digits.
2. **What waits below, and keys.** The pill in `view.rs`, the actions in
   `src/keymap.rs` and the shell, `docs/shortcuts.md`.
3. **Prompts.** `user_bubble` and `folded_prompt` in `view.rs`, the find bar's
   reading of a prompt in `find_bar.rs`.
4. **A settled turn.** `plan_card` in `cards.rs`, `phase_summary` in `view.rs`,
   `terminal_card` in `tool_rows.rs`.
5. **Controls and words.** The fold rows in `view.rs`, `tool_rows.rs` and `diffs.rs`,
   `locales/en.arb`, the baselines.

## Decided against

- **Drawing a prompt as Markdown.** A reply is the agent's document; a prompt is what
  the person typed. Only code is marked, because backticks mean nothing else.
- **Renumbering the digits to the order on screen.** 1 has allowed since the card
  came, and a key that changes meaning allows the wrong thing.
- **The permission card above the input, like a question.** What it asks about, the
  command or the diff, is in the turn. The turn is paused, so nothing pushes the card
  away but the person's own scrolling, and the pill covers that.
- **"1 failed" on the "Worked for" row.** See "A settled turn".
- **A button on an error notice.** Each notice needs its own next step; that is a
  design of its own.
- **A narrower column for text.** It changes how every session looks, and the outline
  is laid out against today's width.
