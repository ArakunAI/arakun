# Desktop Composer Implementation Plan

**Goal:** A composer whose main action reads in both modes, whose lists do not move
the page, and whose every control has a name and a Tab stop.

**Architecture:** Everything stays in `src/shell/composer/`. What the bar and the lists
show is decided by plain functions with tests (`bar.rs`, `completion.rs`), and
`view.rs` only draws their answers, because a view cannot be asserted on.

**Spec:** `docs/superpowers/specs/2026-12-19-desktop-composer-design.md` · mockups
`artifacts/desktop-composer.html` · Linear project "Desktop composer": ARAKUN-1376
(Send, Stop and the bar), ARAKUN-1383 (completion), ARAKUN-1384 (one tray),
ARAKUN-1385 (long drafts, drops and narrow panes).

## Global constraints

- What is sent, the keys, the queue and the held notices do not change.
- Colors, sizes and motion from `theme`, `ui` and `ui::motion`; new text in
  `locales/en.arb` with its `"@key"`, drafted with `ui-copy`. Shortcuts go through
  `platform::shortcut_label`, so macOS shows ⌘.
- `src/a11y_baseline.txt` and `src/spacing_baseline.txt` only go down for the files a
  part touches.
- Each part: `tools/rustfmt.sh --check`, clippy with `-D warnings`,
  `cargo test … --bin arakun shell` and the four interface lints, then before and
  after screenshots from `arakun dev` in dark and light.
- One pull request per part, stacked in this order, each opened only after the user's
  yes.

## Part 1: Send, Stop and the bar

`fix(composer): show send in both modes and give stop its own button`

1. **`bar.rs`** (test first): `send(busy, ready, reviews) -> Send { Off, Send, Queue }`
   and `side(flash, busy, ready, empty, usage) -> Side { Note, SendNow, Keys, Usage,
   Nothing }`.
2. **`view.rs`:** `render_send` draws Stop while a turn runs and Send from `bar::send`;
   `render_side` draws `bar::side`; the keys hint leaves the chips and gains `!`; the
   flash leaves the card's top; the card's border and the placeholder's color.
3. **Names and Tab:** attach, the chips (`chip` in `shell.rs` takes its name), Stop and
   Send through `ui::labelled` and `ui::focusable`. The composer's focus handle
   becomes a tab stop; Tab in the text with no list open moves on, and Esc on a bar
   control returns to the text.
4. **Words:** `composer-send`, `-queue`, `-stop` and their tooltips, `-hint-prompts`,
   `-hint-send-now`, the chips' names.
5. **Docs:** `docs/design.md` "Composer" gains the rule for Send and Stop (its picture
   draws no buttons on any surface, so it stays), and `docs/shortcuts.md` gains Tab
   from `src/keymap.rs`.

## Part 2: Completion

`feat(composer): show completion as a list over the card`

1. **`completion.rs`** (test first): an item gains its `kind` (file, command, skill,
   prompt), the range that matched and where it comes from; a `Completion` gains its
   `title`, the count of all matches and a `note` for loading, no match and nothing
   yet. Up to 50 matches are kept. Enter with no rows sends as if no list were open.
2. **`view.rs`:** the list is an absolute child above the card, deferred so it paints
   over the transcript, on `theme::dialog()`, entering with `motion::rise` and leaving
   through `motion::Leaving`. Eight rows show; the selected row is scrolled into view.
3. **Screen readers:** the list is a list box named by its title; the selected row
   goes to the announcer.

## Part 3: One tray

`refactor(composer): show what waits with a draft in one tray`

1. **`tray.rs`** (test first): `items(draft) -> Vec<Waiting>` in one order: pictures,
   files, pastes, sessions, then one entry per kind of note with its count.
2. **`view.rs`, `paste.rs`:** one row and one chip; pictures at 48 px; crosses with a
   role and a name. A notes chip opens its list in part 2's list. "Clear notes".
3. **Send** carries "Submit review" while review comments wait (`bar::send`).

## Part 4: Long drafts, drops and narrow panes

`feat(composer): give long drafts room and fit the bar to a narrow pane`

1. **`bar.rs`** (test first): `fit(width, parts) -> Fit { hint, tokens, labels }` from
   estimated widths, giving way in the spec's order.
2. **`view.rs`:** the bar's width and the pane's height come from the last frame's
   bounds; the text's `max_h` is 40% of the pane, at least 160 px; a scrollbar thumb
   and a fade; a cover on drag-over that names the drop.
3. **`shell.rs`:** the session pane records its height for the composer's frame.
