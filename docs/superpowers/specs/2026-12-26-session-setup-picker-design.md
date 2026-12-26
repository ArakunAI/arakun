# One picker for model, focus and permissions

Status: approved on 2026-12-26 (approach A of three). Mockups:
`artifacts/session-setup-picker.html`, today beside the three approaches, with a live
panel that moves as the app would, in dark and light. Plan:
`docs/superpowers/plans/2026-12-26-session-setup-picker.md`.

## Why

The composer's bar has three chips that open three menus (`src/shell/menus.rs`):

- **Agent, model and reasoning**, 340 px: one agent's models, the reasoning bars, Fast,
  Reset, Set as default and the agents in a strip.
- **Focus**, 300 px: Code, Talk, Research, Write, Plan. It can be picked until the
  first prompt.
- **Permissions**, 320 px: the agent's levels, each with what it means.

What is wrong with that:

- **A model of another agent is hard to find.** You click through the strip one agent
  at a time and read each list. Nothing searches.
- **Three menus for one question**, "how does this session run", in three widths and
  three places.
- **The bar is busy.** Three chips fold to icons one by one in a narrow pane, and the
  folding has its own measuring code.
- **Nothing moves.** A pick snaps: the check mark jumps, the chip's text is swapped.

## What it does not do

- Change what a pick does: which settings are saved, how a session is handed to
  another agent, the defaults per agent, or what a server's environment offers.
- Change Shift+Tab in the composer: it still steps the permissions with nothing open.
- Change the phone and web composers, or the focus menu of the GitHub view.
- Search anything but models: no reasoning levels, focuses or permission levels in the
  search (approach C, decided against: "plan" is both a focus and a level).
- Fetch model lists. The search reads the lists Arakun already keeps per agent.

This replaces the three chips that the 2026-12-19 composer spec left as they were.

## The design

### The chip

One chip where the three were. It reads, left to right: the agent's icon (and the
flash when Fast is on), the model and its reasoning level, the focus's icon and name,
the permissions' icon and level. The lock becomes the amber shield when the agent may
act without asking, as today. The Claude seat stays a readout of its own beside it.

When the bar is short of room the chip gives way in this order: the focus's and the
permissions' words, then the model's. The three icons always show.

It is one button named "Model, focus and permissions: Opus 5.6 High, Code, Ask first",
with the tooltip "Model, focus and permissions".

### The panel

360 px wide, opening upward from the chip on the `dialog` surface, as the menus do.
From top to bottom:

1. **Search.** A text field with the caret in it when the panel opens. Placeholder:
   "Search the models of every agent".
2. **The list**, a fixed seven rows tall, scrolling past that. With nothing typed it is
   the shown agent's models, as today: heading "{agent} models", a check on the model in
   use, the note at the end of a row (the model behind Default, Droid's multiplier,
   "Default" for the pinned one). Set as default and Reset sit at the right of the
   heading for the composer's agent; for another agent the heading says "Picking one
   switches agent".
3. **Reasoning and Fast**, one row: the bars with Auto and Off before them, the level's
   name, and the Fast switch. Missing parts are left out, as today.
4. **Focus**, one row: five segments. The picked one shows its icon and name, the
   others their icon. The line under the row says what the focus is for. After the
   first prompt the row is dimmed and the line reads "Set when the session started".
5. **Permissions**, one row per setting (Droid has Mode and Autonomy, Workers AI
   none): one segment per level, the picked level's meaning under the row. A level that
   never asks is amber, and so is its line. Pointing at a level shows its meaning in
   that line before the click. A setting with more than four levels, or a level whose
   name is longer than 14 characters, is a list of rows with each meaning instead, as
   today's menu.
6. **The agents**, a strip at the bottom, with "More agents…" at its end, as today.

A pick of focus, permissions, reasoning or Fast keeps the panel open. A model of the
composer's agent keeps it open; a model of another agent closes it, as today.

### Search

- It matches a model's name and id and its agent's name, without regard to case.
  Words separated by spaces must all match, so `open son` finds OpenCode's Sonnet.
- It covers the agents the strip and "More agents…" offer here: on this computer all
  of them, in a server's environment those the server can start.
- Results are grouped by agent under the agent's icon and name: the composer's agent
  first, then the strip's order. Inside a group a match at the start of a word comes
  before one inside a word; otherwise the agent's own order. The typed letters are
  semibold. At most fifty rows.
- The first row is selected. A row of another agent says at its end what picking it
  does while it is selected: "Uses Codex" before the first prompt, "Continues with
  Codex" in a running session.
- A model that can't be picked is dimmed, with its reason at the end.
- While a search is typed the agents strip stays, and a click on it clears the search
  and shows that agent.

### States

| State | What shows |
| --- | --- |
| Empty search | The shown agent's models and the strip |
| Searching | Results grouped by agent, the first selected |
| No match | "No model matches "mistral". The search covers 4 agents." |
| An agent that has not run | Under its name: "Grok Build's models show here after its first session." Its name still finds it |
| A server's environment | The server is asked when the panel opens; the list fills in as it answers, and until then reads "Asking {server} for its models…" |
| A lot | 200 OpenCode models: fifty rows, scrolling; a long id is cut in the middle so the provider and the model's end both show |
| In a running session | Focus dimmed; another agent's row reads "Continues with …" |
| A session another process runs | Only the composer's agent is searched, as only it is offered today |
| A level that never asks | Amber segment, line and chip |
| Narrow pane, large text | The chip gives way as above; the panel is never wider than the pane less 16 px, and the permission segments turn into rows when their names don't fit |
| Light, dark, high contrast | Only `theme` tokens |

### Keys

| Key | What it does |
| --- | --- |
| ↑ ↓ | Move through the list; the first press with nothing typed lands on the model in use |
| Enter | Picks the selected row |
| ← → | With nothing typed, page through the agents; with text they move the caret |
| Tab, Shift+Tab | From the search to reasoning, focus, permissions, the agents, and back |
| ← → on a row | Step that row's pick |
| Esc | Clears the search; with nothing typed, closes and returns the focus to the composer's text |
| Shift+Tab in the composer | Steps the permissions with the panel closed, as today |

### Screen readers

- The chip is a button with the name above and its expanded state.
- The search is a text field named by its placeholder. The list is a list box named by
  its heading ("Claude Code models", or "Models that match"). The focus stays in the
  field, so the selected row, the count of matches and an empty list's reason go to the
  announcer.
- A row says what it shows beside its name: the note, "Uses Codex", or why it can't be
  picked.
- Reasoning, Focus and each permissions row are radio groups with their label as the
  name; a level's meaning is its description. Fast is a switch. The strip is a tab
  list.

### What moves

Everything goes through `ui::motion`, so Reduce motion snaps all of it, and nothing
redraws while idle.

| What | How | With |
| --- | --- | --- |
| The panel | Opens out of the chip, fades back into it and takes no clicks while leaving | The menu layer's enter and `Leaving`, `FAST` |
| The chip | The part that changed rises in over the old one, the amber fades in, the width eases to fit | `BASE`, `ease_out`; `Slide` for the width |
| Focus and permissions | The fill slides from the old pick to the new; in the focus row the name opens beside its icon as the old one closes | `Glide` (new), `BASE` |
| The line under a row | Fades to the new meaning | `FAST` |
| Reasoning | The bars fade lit or unlit; pointing previews, as today | `FAST` |
| Fast | The knob springs | `SNAP`, as every switch |
| The selected row | The highlight glides between rows, and the list scrolls after it, eased | `Glide`, `FAST` |
| The list | Fades once when it turns from an agent's models into results or back. A keystroke in a search moves nothing. Paging the agents brings it in from the side you went to, and the strip's fill slides | `FAST`, `enter_from_side` |
| The panel's height | Eases when another agent has more or fewer rows | `Slide`, `BASE` |
| Hover | Rows, segments and the chip fade their fill | `ui::hover_fill` |

`Glide` is the one new piece: a fill that eases its place and width to a new target,
as `Slide` eases a width. It is opt-in, so the segmented controls elsewhere stay as
they are until they ask for it.

## Words

New keys in `locales/en.arb`, each with its description:

| Key | Text |
| --- | --- |
| `composer-setup-name` | Model, focus and permissions: {value} |
| `composer-setup-tip` | Model, focus and permissions |
| `menu-setup-search` | Search the models of every agent |
| `menu-setup-results` | Models that match |
| `menu-setup-no-match` | No model matches "{query}". The search covers {count, plural, one {{count} agent} other {{count} agents}}. |
| `menu-setup-uses` | Uses {agent} |
| `menu-setup-continues` | Continues with {agent} |
| `menu-setup-asking` | Asking {server} for its models… |
| `menu-setup-focus` | Focus |
| `menu-setup-focus-set` | Set when the session started |
| `menu-setup-permissions` | Permissions |
| `menu-setup-matches` | {count, plural, one {{count} model matches} other {{count} models match}} |

Kept: `menu-model-heading`, `-switches`, `-empty`, `-reasoning`, `-fast-tip`, `-reset`,
`-set-default`, `-clear-default`, `-more` and their tooltips, the `focus-*` keys, and
`menu-focus-heading` (the GitHub view uses it). Gone: `composer-model-name`,
`composer-model-tip`, `composer-focus-name`, `composer-focus-tip`,
`composer-permissions-name`. `composer-permissions-tip` goes too: the Shift+Tab hint
moves to the Permissions row's tooltip.

"Focus" and "Permissions" are the glossary's words. The panel has no name in the
interface; in code it is the setup menu.

## Where the code goes

- `core/src/ui/motion.rs`: `Glide`. `core/src/ui.rs`: a segmented track that draws it.
- `core/src/agent/model_search.rs`: the matching and the grouping, plain functions
  with tests, no gpui. The phone can use it later.
- `src/shell/menus.rs`: the panel replaces `render_model_menu`, `render_focus_menu` and
  `render_permission_menu`; `MenuTarget::Setup` replaces the three targets.
- `src/shell/composer/view.rs` and `bar.rs`: one chip and its giving way.
- No new cargo feature, storage path, network call or platform difference.
  `docs/design.md` "Composer" gains the chip and the panel; `docs/shortcuts.md` is
  regenerated if a key in `src/keymap.rs` changes (none is planned).

## As built

What changed while building, where this differs from the sections above:

- **Focus and permissions** put their label and the pick's meaning on one line over
  the track, not beside it: Claude Code has five levels, and they need the width.
- **Level names** drop a trailing "permissions" or "mode" ("Bypass permissions" is
  "Bypass"), since the row's label says it. Levels are a row each when their names
  are estimated wider than the track, not by the four-level and 14-character rule.
- **Focus** segments show names without icons, so all five fit. After the first
  prompt the row is left out instead of dimmed.
- **Fast and Reset** keep their row under Reasoning, and Set as default its own, as
  in the menu before.
- **The list** is as tall as the shown agent's models, up to seven rows, so the menu
  changes height when the agents are paged. It does not ease: the height and the
  chip's width snap. The chip's changed part still rises in.
- **Another agent's models showing:** the permissions stay, dimmed and out of reach,
  because they are the levels of the agent in use.
- **The chip** folds in one step, from words to icons.
- **Asked for after the first build:** Reasoning and Autonomy are sliders with a stop
  per level (`ui::slider`), in place of the bars and of segments; Reasoning no longer
  previews a level on hover. Every row has an icon and each focus shows its own, and
  the panel is 380 px wide to hold them.
- **Search:** the selected row is filled, without a highlight that glides between
  rows or an eased scroll. A server's models that have not arrived read as any agent
  without a list, so `menu-setup-asking` is not used, and neither is
  `menu-setup-focus-set`. A long model id is cut at its end, not in the middle.

## Decided against

- **B, three chips and one panel:** keeps three targets and the bar's folding, and is
  not one component.
- **C, a palette:** the reasoning bars and the Fast switch don't fit flat rows, and one
  word matches two kinds.
- **Searching in a dialog like "More agents…":** a second surface for the same pick.
- **Animating every keystroke's results:** flickers while typing.
