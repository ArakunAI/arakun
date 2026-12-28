# Automations Implementation Plan

**Goal:** One kind of automation: a trigger (by hand, a schedule or something that
happens), steps, a place to run and a history. It is made in a tab, in the palette or
with `arakun automation`, runs in the window or on a server, and shows on the phone.

**Architecture:** The model, the checks, the limits, the store and the sentence
parser are in `core/src/automation/`. Core decides when an automation fires and
records the run; a host (the app, `arakun server`) gives it a `Runner` that starts a
session, runs a command, shows a notice and merges. Two files hold everything:
`automations.json` and `automation-runs.json`.

**Spec:** `docs/superpowers/specs/2026-12-27-automations-design.md` · mockups
`artifacts/automations.html` · decision record
`docs/adr/0015-automations-are-one-engine-in-core.md` · Linear project "Automations":
ARAKUN-1598 is the design, each part below names its issue.

## Global constraints

- An automation that ran yesterday runs tomorrow: every part keeps today's saved
  automations and waiting rules working, and `state.json` and `rules.json` stay
  readable by an older Arakun.
- Nothing fires twice and nothing replays the past: "running" is on disk before a
  step starts, and a save that fails means nothing runs.
- Text that someone else wrote (a pull request's title, a branch name) never becomes
  part of a command line or an instruction.
- The words are automation, trigger, step and run. "Rule" leaves the interface.
- Colors, sizes and motion from `theme`, `ui` and `ui::motion`. New text in
  `locales/en.arb` with its `"@key"`; watch the 90% line of es and nl in core's l10n
  test. `src/a11y_baseline.txt` and `src/spacing_baseline.txt` only go down. A new
  button's click calls `run_action` or carries `// action: none, <reason>`.
- No code behind the `team` or `coderlabs` features. Nothing copied into or out of
  `cloud/`.
- Each part: `tools/rustfmt.sh --check`, clippy with `-D warnings`
  (`--no-default-features --features extras`), the tests named in the part, every
  lint test before a push, screenshots from `arakun dev` in dark and light for a part
  that draws (`ui-change`), and `anti-slop` before the pull request.
- One pull request per part, in one stack in the order below. What each really needs
  is in its heading.

## Part 1: The model and wider schedules

`feat(core): add one automation model and wider schedules` · ARAKUN-1599 · needs
nothing

1. **`core/src/automation/`** (new, test first): `Automation`, `Trigger`, `Repeat`,
   `Step`, `RunsIn`, `Place`, `IfRunning`, `IfMissed`, `TellMe`, `MadeBy`, and `Run`,
   `Cause`, `RunState`, `StepRun`, with serde defaults so a later version can add a
   field. `Trigger` says which repeats it allows and whether it is about one pull
   request. `Automation::validate` is the one answer to "can this run" for the editor
   and the command line.
2. **`core/src/schedule.rs`**: every N minutes or hours (5 minutes at least), chosen
   days of the week, a day of the month, the clock-change rules. Today's saved form
   still loads.
3. **Words**: `GLOSSARY.md` and CONTRIBUTING's table.

Tests: `cargo test -p arakun-core automation schedule l10n`. Check:
`tools/check-doc-links.py`.

## Part 2: The store, the history and the move

`feat(core): keep automations and their history in their own files` · ARAKUN-1600 ·
needs part 1

1. **`core/src/paths.rs`**: `automations.json` (in `CHAT_FILES`) and
   `automation-runs.json`; regenerate the tables with
   `ARAKUN_BLESS=1 cargo test --no-default-features -p arakun-core paths`.
2. **`core/src/automation/store.rs`**: `Store` with load, save, add, change, remove,
   the next id, and `Runs`: record, update, the last 50 per automation and none older
   than 90 days, the line of waiting runs, and "a run cut short by a restart is
   stopped". Atomic writes as `rules.json` has them.
3. **`core/src/automation/moved.rs`**: read-only copies of the old shapes
   (`model::Automation` inside `state.json`, `Rule` inside `rules.json`) and the
   conversion; finished, expired and cancelled rules stay behind; the marker that
   keeps the move from happening twice. Test with files written by 0.51.0.

Tests: `cargo test -p arakun-core automation paths`.

## Part 3: The engine

`feat(core): decide in core when an automation fires` · ARAKUN-1601 · needs part 1

1. **`core/src/automation/check.rs`**: `Facts` (pulls, failed runs, branch heads,
   sessions, the time) and `check(automation, facts, now) -> Outcome` (fire with its
   cause, wait with a line, skip with why, ended), moved from `rules::check` and
   `merge_blocker`, plus schedules and if-missed with the hour of grace.
2. **`core/src/automation/keys.rs`**: an event's key, the last 200 keys an
   automation fired on, nothing from before it was made or last turned on, and the
   own-run guard (an event caused by a run does not fire that run's automation).
3. **`core/src/automation/limits.rs`**: at once (3 by default, 1 to 20, a session
   waiting on you does not count, as `core/src/linear/runs.rs`), per hour (6, then
   off with a notice), usage (the guard of `arakun agent start --after`), if-running.
4. **`core/src/automation/runner.rs`**: the `Runner` trait and the driver that walks
   a run's steps in order, stops at the first that fails and writes each change to
   the history through a small trait, so it needs part 2 only at the host.
5. **`core/src/automation/sentence.rs`**: `parse`, `parse_reminder`, `schema` and
   `from_json` moved from `src/palette/rules.rs` with their tests, returning the new
   model. `src/palette/rules.rs` keeps working until part 4 (it may call core).

Tests: `cargo test -p arakun-core automation`.

## Part 4: The window runs them

`feat(automations): run automations through the engine and record each run` ·
ARAKUN-1602 · needs parts 2 and 3

1. **`src/shell/automations.rs`**: one tick. It gathers `Facts` where the data
   already arrives (the GitHub poll, the CI poll, the sessions), asks the engine, and
   is the app's `Runner`. The rule loop in `src/shell/palette.rs` and
   `palette::rules::Rules` go away; `Project::automations` stays in `state.json`,
   read by the move only.
2. **The exit code.** A command step's code comes out of the dock terminal
   (`platform::run_then_shell`). If Windows can't carry it, a command step there is
   done when it starts and the History says so.
3. **An agent step** is done when its first turn ends, failed on an error, waiting on
   you while it waits; its session carries the run's id.
4. **The palette** saves its draft as an automation and lists every automation.
5. **Notices**: failed, waiting, finished (with Tell me), and `Open::Automation`.
6. **A named environment that is gone** fails the run. `src/cleanup.rs` protects
   only the environments an automation names.
7. The dialog in `src/automations_view.rs` reads and writes the new store until part
   6 replaces it.

Tests: `cargo test --no-default-features --features extras automations palette
cleanup`, and the lints. Run a test Arakun and watch a schedule, a rule and a failing
command each leave a run.

## Part 5: The command line and the card

`feat(cli): add the arakun automation command` · ARAKUN-1603 · needs part 4

1. **`core/src/automation/cli.rs`**: the flags to an `Automation`, the replies and
   the `--json` shapes, as plain functions.
2. **`src/control.rs`** and the socket: `list`, `show`, `history`, `run [--wait]`,
   `on`, `off`, `add`, `edit`, `remove`; exit codes 0 done, 1 failed, 2 skipped.
3. **The approval card** for `add`, `edit` and `remove` from a session: guarded in
   the action list, drawn in the session and on the phone as a permission, `Made by`.
   A sandboxed agent's socket refuses all but reading.
4. The agents' note, `docs/cli.md` and `docs/actions.md` regenerated.

Tests: the cli functions in core, `control` in the app.

## Part 6: The tab

`feat(automations): show automations in a tab with History and an editor` ·
ARAKUN-1604 · needs part 4 and the approved mockups

1. **`src/automations_tab/`**: the list (groups, filter, rows), the detail
   (`rule_well`, facts, History), the editor in the detail's place (Describe it, When,
   Do, Where, More), the templates, every state in the spec's table.
2. Keyboard, screen reader names, motion, the narrow window.
3. The rail opens the tab; `src/automations_view.rs` goes away.

Tests: the view's plain functions, the four interface lints, `ui-change` screenshots
in dark and light, `design-review`, `bench.py perf --only transitions`.

## Part 7: Triggers that repeat, and a fresh environment

`feat(automations): fire on pull requests and branches, in a fresh environment` ·
ARAKUN-1605 · needs part 4

1. Facts for a pull request opened, checks failing on a pull request of yours and a
   branch moving, from the poll that exists, only for projects with an automation
   that needs them. Measure the extra GitHub calls and put the number in the pull
   request.
2. Runs in: a new environment each time, and the pull request's environment.
3. Event facts as `ARAKUN_EVENT`, `ARAKUN_PR_NUMBER`, `ARAKUN_PR_BRANCH`,
   `ARAKUN_SHA`, `ARAKUN_RUN_URL` for a command, and as a data block after an agent's
   prompt, the way the Linear tab passes an issue's text.

Tests: the checks in core with made-up facts, the runner in the app.

## Part 8: A server runs them

`feat(server): run automations on arakun server` · ARAKUN-1606 · needs parts 4 and 6

1. The server's `Runner` and tick in `core/src/server/`, with its own files.
2. Reading and changing a server's automations over the connection; "Runs on" in the
   editor; what a server can't run yet is refused with the reason.
3. The unreachable and loading states in the tab. `docs/server.md`.

## Part 9: The phone

`feat(phone): show automations, their switch and their history` · ARAKUN-1607 ·
needs part 4

1. `core/src/phone/wire.rs`: names, triggers, states and reasons; no prompts or
   commands.
2. `mobile/`: the Automations screen, a row's History, Run now, the switch; the push
   for a run that fails or waits. Follow `mobile/AGENTS.md`; commit `mobile/dist`.

## Part 10: The docs page

`docs: add a page on automations` · ARAKUN-1608 · needs parts 5 to 9

`docs/automations.md`, the README link, the paragraph in `docs/features.md`,
`docs/privacy.md`.

## As built

The stack, bottom to top: parts 1, 2, 3 and 4; the sentences for schedules and
events (ARAKUN-1601); parts 5, 7, 6, 9 and 8; ARAKUN-1634 (a run an agent starts
follows the rules of one that starts by itself); ARAKUN-1638 (what the security
review found); part 10. The spec's "Decided while building" has what changed on the
way.

## Who can work at once

Part 1 first. Then parts 2 and 3 together. Then part 4. Then parts 5, 6, 7 and 9
together, each on part 4. Part 8 after 6, part 10 last.
