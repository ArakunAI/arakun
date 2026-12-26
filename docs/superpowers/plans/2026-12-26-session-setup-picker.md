# Session Setup Picker Implementation Plan

**Goal:** One chip and one panel for the agent's model, the focus and the permissions,
with a search over every agent's models, and motion on every change.

**Architecture:** What the panel shows is decided by plain functions with tests (the
search in `core/src/agent/model_search.rs`, the chip's giving way in
`src/shell/composer/bar.rs`); `menus.rs` and `view.rs` only draw their answers. The
panel stays a shell menu (`MenuTarget::Setup`), so it keeps the menu layer's placing,
enter and leave.

**Spec:** `docs/superpowers/specs/2026-12-26-session-setup-picker-design.md` · mockups
`artifacts/session-setup-picker.html` · Linear project "Session setup picker":
ARAKUN-1550 (a fill that glides), ARAKUN-1551 (one chip, one panel), ARAKUN-1552
(search).

## Global constraints

- What a pick does is unchanged: `pick_setting`, `switch_agent`, `continue_with`,
  `set_model_default` and `closes_on_pick` are called as today.
- Colors, sizes and motion from `theme`, `ui` and `ui::motion`; no literal durations.
  New text in `locales/en.arb` with its `"@key"`, drafted with `ui-copy`.
- `src/a11y_baseline.txt` and `src/spacing_baseline.txt` only go down.
- Each part: `tools/rustfmt.sh --check`, clippy with `-D warnings`, the tests named in
  the part, the four interface lints, then before and after screenshots from
  `arakun dev` in dark and light (`ui-change`), and `anti-slop` before the pull request.
- Parts 2 and 3 put the `tools/bench/bench.py perf --only transitions` compare table
  in the pull request.
- One pull request per part, stacked in this order.

## Part 1: A fill that glides

`feat(ui): glide a segmented control's fill to the new pick`

1. **`core/src/ui/motion.rs`** (test first): `Glide<K>` with
   `track(key, x, width, window) -> GlideAt { x, width, moving }`, eased with `ease_out`
   over a duration the caller names (`BASE` for a segment, `FAST` for a list's
   highlight). Like `Slide`: only a change of key moves it, the first target is taken
   at once, and it snaps while motion is reduced. Tests on `step` with a fixed clock:
   first target, half way, landed, a new key mid-way starts from where it is, reduced.
2. **`core/src/ui.rs`:** `segmented_glide(at: GlideAt)` draws the track with the fill
   as an absolute child under the segments, and `segment_bare` is a `segment` without
   its own fill. The segments' bounds come from the last frame, as the composer's bar
   measures its chips.
3. **`src/gallery_view.rs`:** the Design system tab shows it beside `segmented`.
4. **Docs:** CONTRIBUTING "Motion" gains `Glide` in the list of helpers.
5. **Check:** `cargo test --locked --no-default-features -p arakun-core motion` and
   `… --features extras --bin arakun design_lint`.

## Part 2: One chip, one panel

`feat(composer): pick model, focus and permissions from one panel`

1. **`bar.rs`** (test first): `chip(room, widths) -> Fold { Words, ModelOnly, Icons }`
   replaces the two-step measuring of three chips.
2. **`view.rs`:** `render_chips` draws one chip from `Fold` with the three parts and
   their separators, named by `composer-setup-name`; `ComposerEvent::SetupMenu` replaces
   `ModelMenu`, `FocusMenu` and `PermissionMenu`. The seat readout stays. The changed
   part rises in and the width eases (`Slide`), keyed on the three values.
3. **`shell.rs`, `menus.rs`:** `MenuTarget::Setup` replaces the three targets.
   `render_setup_menu` is built from the pieces that exist: the model list
   (`choice_rows`), `render_effort_row`, the Fast switch, Set as default and Reset
   moved into the heading, and the agents strip. New: the focus row and one
   permissions row per `permission_sections` entry, on `segmented_glide`, each with
   its line; the fallback to rows past four levels or a 14-character name
   (`permission_layout(options) -> Segments | Rows`, test first).
4. **Keys** (test first, beside `model_menu_stays_open_for_the_same_agent`):
   `menu_keys` for `Setup` is models, effort, Fast, focus, each permissions row, then
   the strip; ← → on a segmented row steps it. Focus and permission picks keep the
   panel open: `closes_on_pick` gains the cases.
5. **Motion:** the lines fade (`FAST`), the bars fade, the list comes in with
   `enter_from_side` when the agent is paged, the panel's height eases with `Slide`.
6. **Words:** the `composer-setup-*` and `menu-setup-focus*`, `-permissions` keys; the
   five `composer-*-name` and `-tip` keys go.
7. **Gallery and docs:** the sample menus in `src/gallery_view.rs`; `docs/design.md`
   "Composer" and its picture `docs/design/composer.svg`.
8. **Check:** `cargo test --locked --no-default-features --features extras --bin arakun
   shell` and `composer`, the lints, screenshots: new session, running session, Droid,
   Workers AI, a registry agent, a server's environment, a 360 px pane.

## Part 3: Search

`feat(composer): search the models of every agent`

1. **`core/src/agent/model_search.rs`** (test first):
   `search(query, &[AgentModels]) -> Results { groups, total, searched }`, where
   `AgentModels` is an agent's id, label and `Option<Vec<SettingOption>>`. Tests: case,
   several words, the agent's name finds all its models, the id (`openrouter/…`)
   matches, word-start before inside, the first agent stays first, an agent with no
   list is a group only when named, fifty rows at most, the matched ranges for the
   semibold letters, a disabled option stays with its reason.
2. **`menus.rs`:** the shell keeps one `Entity<TextInput>` (`core/src/input.rs`, as
   `agent_picker.rs` does) for the open panel, focused on open. Gathering: `menu_agents`
   with `agent_choices(agent, Setting::Model)` for each. With text, the list draws
   `Results`; `menu_keys` then is the result rows. ↑ ↓ Enter Esc and, with nothing
   typed, ← → are taken before the field sees them. Closing returns the focus to the
   composer's text (a focused control that removes itself leaves the window with none).
3. **Picking a result:** `MenuKey::Choice(agent, Setting::Model, id, enabled)`, which
   already switches agent or hands the session over.
4. **Motion:** the highlight on `Glide` (`FAST`) with the list scrolled after it by an
   eased scroll (`ScrollEase` beside `Glide`, test first on its `step`), the one fade
   between models and results.
5. **Screen readers:** the list box's name, and the selected row, the count
   (`menu-setup-matches`) and the empty reason to the announcer.
6. **Words:** `menu-setup-search`, `-results`, `-no-match`, `-uses`, `-continues`,
   `-asking`, `-matches`.
7. **Check:** `cargo test --locked --no-default-features -p arakun-core model_search`,
   `… --bin arakun shell`, the lints, screenshots of each state in the spec's table, and
   the transitions bench.

## Risks

- **A text field inside a menu.** Menus take their keys in the shell today; the field
  must not swallow ↑ ↓ Enter Esc. `agent_picker.rs` solves the same in a dialog.
- **Measured bounds lag a frame.** The fill's first target is taken at once, so the
  panel opens with it in place.
- **A registry agent's levels** can be many or long: the rows fallback covers them.
