---
title: Agents Can Do Everything a Person Can - Plan
type: feat
date: 2026-12-03
topic: agent-control-action-list
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Agents Can Do Everything a Person Can - Plan

## Goal Capsule

- **Objective:** Whatever a person can do in the Arakun window, an agent running in Arakun can do too, without sending the person to do it by hand, and that stays true as new interface ships.
- **Means:** One list of actions that shortcuts, the palette, buttons and `arakun` all run, with a test that fails on interface that bypasses it.
- **Product authority:** This plan covers the first area of a three-part roadmap: the action list and window control. The agent-readable catalog and customization built on the list are later areas and not active scope (see How This Work Fits Together).
- **Issue:** ARAKUN-925 (Linear); the pull requests say `Closes` with its GitHub number.
- **Execution profile:** Three stacked pull requests on `feat/agent-actions`, per CONTRIBUTING.md's Stacked pull requests: PR1 the list and the person's paths, PR2 the `arakun` surface, PR3 the button lint (see Implementation Units).
- **Authority:** Product Contract (R-IDs) wins on behavior, Key Technical Decisions on mechanism, units on neither. AGENTS.md's Never list overrides all of them.
- **Stop conditions:** Stop and report if a migrated shortcut or palette row changes what it does for the person, if an action would need code behind the private `team` or `coderlabs` features, or if a settled decision proves unworkable.
- **Who finishes:** The executor opens each pull request as a draft, makes CI pass and marks it ready. A person merges.
- **Open blockers:** None. Guarded and irreversible actions are refused from commands until the approval dialog (#2215) exists (KTD7).

---

## Product Contract

### Summary

Arakun gets one list of every action a person can take in the window. Each action is declared once, with its name, what it takes, and whether it happens at once or waits for the person's approval. Shortcuts, the command palette, buttons and the `arakun` command all run actions from that list. Every keyboard action and palette target moves onto it, and a test keeps new interface from bypassing it.

### Problem Frame

People ask the agents running inside Arakun to change or drive Arakun itself: change a setting or the look, arrange panes, switch environments. An agent could only answer "open Settings". On the unmerged branch `env/keen-coral`, `arakun settings` reaches Settings and Customize, apart from the guarded settings it still refuses (#2192, #2217). Everything else a person does in the window is still out of reach.

None of the roughly 40 keyboard actions has a command: splitting, swapping and focusing panes; moving, closing and picking tabs; dock, sidebar and panel toggles; switching environments. Neither do the palette's targets, such as opening a sidebar tab, sign-in, merging, rerunning or fixing a CI run, a cloud task and onboarding. `arakun palette` only opens the palette. Each command that exists was added by hand, one at a time, so every new view widens the gap.

### Actors

- A1. **Person:** uses the window directly, asks agents to act on Arakun, and answers approval dialogs.
- A2. **Agent outside the sandbox:** runs `arakun` from an environment's terminal or session.
- A3. **Sandboxed agent:** runs `arakun` from inside the sandbox.
- A4. **Contributor:** adds new interface to Arakun and has to keep it reachable.

### Key Decisions

- **Scope is everything a person can do, delivered as a roadmap.** The first plan builds the foundation and window control. (session-settled: user-directed — chosen over a single narrow area such as only window control, only extensions or only discoverability: the goal is "make everything controllable by agents".) Governs R1, R5.
- **One action list behind every way in.** Actions are declared once and every entry point runs them, so "everything" holds by construction rather than by a list kept in sync by hand. (session-settled: user-directed — chosen over a hand-written command per action and over agents pressing interface elements by role and name, which was ruled out, not deferred: names change with translation and wording, and per-element approval is unclear.) Governs R1, R2, R4.
- **Actions that can't be undone or that reach outside Arakun wait for approval.** Everything else happens at once. (session-settled: user-approved — chosen over no approvals beyond guarded settings, over forbidding destructive actions from commands, and over a per-action setting: it extends ADR 0005's rule to actions without sending the person back to the window.) Governs R6, R7, R9.
- **CI enforces completeness.** (session-settled: user-approved — chosen over a one-time catch-up followed by best effort: interface lands weekly and gaps would return.) Governs R11, R12, R13.
- **Agents act on the whole window under the same rules.** (session-settled: user-approved — chosen over limiting an agent to its own environment, and over always requiring approval for other environments.) Governs R8, R10.
- **Sandboxed agents get every action guarded,** as ADR 0005 does for settings. (session-settled: user-approved — offered as part of the whole-window choice.) Expected to feel noisy for small actions; see Outstanding Questions. Governs R7.
- **Existing buttons that bypass the list are recorded in a baseline, not rewired all at once.** The test blocks new gaps and the baseline shrinks over time, like `src/a11y_baseline.txt`. Governs R12.
- **Plain actions show no notice.** A notice for every tab switch would bury the window; setting changes keep their notice with Undo. Governs R6.

### Requirements

**The action list**

- R1. Every action a person can take in the window is declared once in a single list, with a stable name, a one-line description, what it takes, and its approval class.
- R2. Keyboard shortcuts, the command palette and buttons run actions from the list rather than carrying their own behavior.
- R3. Each action has exactly one of three approval classes: plain, guarded (as ADR 0005 defines for settings), or irreversible.

**Reaching actions from `arakun`**

- R4. `arakun` can run any action on the list by its name, with the action's arguments, and exits non-zero with a message naming the reason when the action fails or is refused.
- R5. `arakun` can list the actions with their names, descriptions and arguments, so an agent can find one without guessing.

**Approval**

- R6. A plain action requested by a command takes effect at once and shows no notice. A setting change follows ADR 0005.
- R7. A guarded or irreversible action requested by a command waits for the person's approval in a dialog over the window, with Allow or Keep, the same dialog ADR 0005 specifies for guarded settings. For a sandboxed agent every action waits, plain ones included.
- R8. The approval dialog names the environment the command came from and, when different, the environment it acts on, and says what the action will do. Unanswered for 5 minutes, the command fails.
- R9. Irreversible covers at least: deleting an environment or project, discarding changes, closing a session with a turn running, quitting Arakun, and actions that reach outside Arakun such as pushing, publishing and sending messages.
- R10. An agent can act on any project or environment in the window, not only the one it runs in, subject to R7.

**Keeping it complete**

- R11. Every keyboard shortcut and every palette target runs an action from the list. A test fails when one does not.
- R12. A new button that does not run an action from the list fails a test. Buttons that exist when the test lands are listed in a baseline that may only shrink.
- R13. Every action bound to a keyboard shortcut today, and every palette target, is on the list and reachable from `arakun` when this plan is done.

### Acceptance Examples

- AE1. **Covers R4, R6.** **Given** an agent outside the sandbox in environment `keen-coral`, **when** it asks `arakun` to split the focused pane to the right, **then** the pane splits at once, no notice appears, and the command exits 0.
- AE2. **Covers R7, R8, R9.** **Given** an agent in `keen-coral`, **when** it asks to delete the environment `old-spike`, **then** a dialog names `keen-coral` as the source, `old-spike` as the target and says the folder and branch go away; the command waits until the person picks Allow or Keep and fails after 5 minutes without an answer.
- AE3. **Covers R7.** **Given** a sandboxed agent, **when** it asks to focus the next tab, **then** the action waits for approval like any other.
- AE4. **Covers R7, R8.** **Given** a person runs `arakun` in their own terminal to quit Arakun, **then** they get the same approval dialog, because Arakun cannot tell a person's command from an agent's.
- AE5. **Covers R4.** **Given** an agent asks for an action name that is not on the list, **then** the command fails, says the name is unknown, and suggests the closest names.
- AE6. **Covers R11, R12.** **Given** a contributor adds a palette item or a button that runs its own code instead of an action, **then** the tests fail and name the item.

### Success Criteria

- An agent asked to do anything a keyboard shortcut or the palette does completes it with `arakun`, without telling the person to do it by hand.
- The button baseline from R12 only ever gets shorter.

### Scope Boundaries

- Pressing interface elements by role and name, or reading the window's element tree. Ruled out, not deferred.
- An agent-readable catalog beyond R5's listing, and exposing actions through `arakun mcp`. Second roadmap area.
- Rebindable keyboard shortcuts, an `arakun marketplace` command, `arakun` commands for Automations, and widgets that call actions. Third roadmap area.
- Rewiring every existing button in this plan. The baseline from R12 holds them.
- A per-action setting for which actions need approval.
- Telling a person's own command apart from an agent's.

#### Deferred to Follow-Up Work

- Waiting for approval instead of refusing, once #2215 ships: only the gate in KTD7 changes, since PR2 already sets the client's reply wait. The dialog labels sandbox-socket requests as sandboxed and their environment as claimed (KTD7).
- Folding `arakun quit`, `restart`, `browse` and the other top-level commands onto the list.
- Lowering the button baseline view by view.
- A run token in `ls --json` to reject tab ids from an earlier run. Not built: an old id that hits a new tab acts on a tab the reply names, and closing a tab can be undone. Build it if agents are seen caching ids across restarts.

<!-- ce-section: work-relationships -->
### How This Work Fits Together

This plan covers the action list and window control. The breakdown below is the current understanding, not a committed roadmap.

- **Agent-readable catalog:** what each action does and takes, in a form programs read, offered through `arakun mcp` and the note in agents' system prompt.
  - Depends on this plan's action list.
  - Can proceed independently of the customization area.
- **Customization built on the list:** rebindable keyboard shortcuts (#2220), the `arakun marketplace` command ADR 0005 names, Automations from `arakun`, and community widgets that can run actions.
  - Depends on this plan's action list.
  - Shares the approval classes from R3.
  - Still to decide: whether widgets running actions need their own approval on top of the widget's granted access.

### Dependencies / Assumptions

- ADR 0005's approval dialog and guarded settings are the model this plan extends (`docs/adr/0005-commands-change-settings-after-approval.md` on the unmerged branch `env/keen-coral`, with #2192 and #2217; it takes a new number when it merges, since main already has an ADR 0005). An action that changes a setting follows that ADR's guarded list.
- The approval dialog is not built yet: today `arakun settings set` refuses a guarded setting and points to Settings (`src/shell/settings_cli.rs` on `env/keen-coral`). Building it is #2215 (ARAKUN-904); R7 and R8 depend on it, and plain actions do not.
- A request to the window carries only the folder it ran in, so the dialog can name an environment but not the process.

### Outstanding Questions

**Deferred to Planning**

- Whether sandboxed agents need a lighter rule for small actions such as focusing a tab, since R7 makes every one wait. Revisit after real use; changing it is a product decision.

**Before #2215 lands**

- Should `arakun quit` and `arakun restart` follow R9 and wait for approval once #2215 ships? Today they quit at once, and tools use them. This needs a decision from the person who owns R9 before #2215 lands.

The word "action", the command's shape and how arguments name things are settled in KTD1, KTD5 and KTD6.

### Sources / Research

- The settings-approval ADR (`docs/adr/0005-commands-change-settings-after-approval.md` on `env/keen-coral`, read with `git show env/keen-coral:<path>`): plain, guarded and sandboxed rules for settings.
- Issues #2192 (`arakun settings`), #2215 (approval dialog), #2217 (the look by command), #2220 (rebindable shortcuts).
- `core/src/cli.rs` (`COMMANDS`) and `src/control.rs`: today's commands and their handling in the window.
- `src/keymap.rs`: the keyboard actions and their shortcuts.
- `src/palette/item.rs`: the palette's targets.
- `src/a11y_lint.rs` and `src/a11y_baseline.txt`: the existing lint-plus-baseline pattern R12 follows.
- `core/src/widget` and `docs/superpowers/specs/2026-11-27-community-widgets-design.md`: community widgets, the only extension mechanism today.
- `docs/cli.md`: the command line as documented.

---

## Planning Contract

**Product Contract preservation:** No requirement changed. Added `Deferred to Follow-Up Work` under Scope Boundaries and one Outstanding Question (`arakun quit` against R9). Exemptions to R11 and R13 that follow from existing contracts are in KTD9 and Assumptions.

### Key Technical Decisions

- KTD1. **One registry of actions in the app crate, with one executor.** Each entry declares a stable kebab-case name, a description as a `Text` key, typed arguments, an approval class (R3), a scope (window, environment or focused tab), what it requires (a project, an environment), its platforms, and whether it raises the window. Everything runs through one `run_action(call, caller)` on `Shell` that checks the class and caller, resolves arguments and calls the existing `Shell` method. The word in the interface and the glossary is **action**; `arakun <command>` stays the word for the command line's own verbs. Governs R1, R2, R3.
- KTD2. **Names reuse the palette's existing command keys.** The palette already saves `command:<key>` in `pins.json` (`src/shell/palette.rs:1208`, `src/palette/pins.rs`), so `new-session`, `quit` and the rest keep their keys and pins keep working. Numbered families become one action with a number argument: `select-tab --n 3` for `SelectTab1..8`, `pinned --n 5`, `project-sessions --n 2`. Names are an interface from now on; a rename keeps the old name as an alias.
- KTD3. **The person's paths call the same executor.** Keymap rows name a registry entry instead of an opaque `Make` (`src/keymap.rs:16`). The gpui unit-struct actions stay for key dispatch, and each handler in `src/shell.rs`, `src/shell/panes.rs` and `src/shell/session_tree/keys.rs` becomes one call to `run_action`. The macOS menu items in `src/app_menu.rs` move onto the list too. `run_palette_target` maps each `Target` to an action call through one exhaustive match, resolving the palette's window indexes (`Project(usize)`, `Env(usize, usize)`, `Session(..)`) to stable names before the call. Governs R2, R11, R13.
- KTD4. **Caller context is explicit.** `run_action` takes an action context the key path fills from focus and the command path fills from arguments, defaulting to the environment the command ran in (`command_env`, `src/shell/commands.rs:528`). Pane and tab methods that read the shown environment take the context's environment instead. Pane and tab actions (split, swap and focus pane; next, previous, select, move and close tab; back and forward) are on-screen actions: the window keeps one live tab strip, and other environments only park their layout. When their environment is not shown, they switch to it first and the reply says so. Other environment-scoped actions apply without switching, and the reply says "(not on screen)" as `where_` does today. Governs R10.
- KTD5. **A typed `action` request on the existing socket, added without waiting for ARAKUN-667.** `Request` gains an optional typed action field (name, arguments, environment) and `Reply` gains an optional stable `code` and JSON `data`. Old requests and replies keep their form. The `sandboxed` flag is set by the listener from the socket the request came in on (`src/control.rs:295-325`) and carried into the window, never read from the client's JSON. The sandbox socket allows `action` (listing works, and running is refused per KTD7). When ARAKUN-667 lands, `action` becomes one of its variants. Governs R4, R5, R7.
- KTD6. **Arguments name window objects by stable names, never indexes.** Environment: its folder or its `project/env` label. Project: name or folder. Session: its id. Tab: its id from `arakun ls --json`, or `focused`. Pull request: `owner/name#number`. CI run: its id within the environment. Sidebar view: its name, accepting both the shown and the stored name. `arakun ls --json` adds tabs (id, kind, title, focused) and panes per environment, so every id an argument takes can be read first. Tab ids last for one run of Arakun; an id that is gone answers `not-found`. Governs R4, R5, R10.
- KTD7. **The approval check is one gate in the executor, and it refuses until #2215.** A command from a sandboxed caller, or for a guarded or irreversible action, gets the reason `needs-approval`, with a message saying a person can do it in the window and that commands can't ask yet. The person's own paths never pass through the gate. Existing confirms (merge, delete environment, discard changes, bulk delete) stay on the person's path unchanged. The gate takes the listener-set `sandboxed` flag next to the request. The source environment comes from the client's `cwd`, which is a claim, not a verified identity, so #2215's dialog must label a sandbox-socket request "a sandboxed agent" and show its environment as claimed. The gate keeps the request's reply channel, and U7 sets the client's reply wait for `action run` above 5 minutes, so #2215 can hold the reply (R8) by changing only the gate. Governs R6, R7, R8, R9. (session-settled: user-approved — chosen over no approvals beyond guarded settings, over forbidding destructive actions from commands, and over a per-action setting: it extends ADR 0005's rule to actions.)
- KTD8. **Replies and refusals are made for agents.** Success prints one line that names what changed and the object acted on, such as "split right in keen-coral; focused tab 412". `--json` returns `{ok, action, env, result}` with new ids. Refusals carry one code from a fixed set: `unknown-action` (with the closest names, AE5), `bad-argument`, `not-found`, `not-now` (no project open, nothing to swap, a dialog in the way), `needs-approval`, `declined`, `timed-out`. Exit codes: 2 for `unknown-action` and `bad-argument`, as for other usage mistakes; 3 for `needs-approval`, `declined` and `timed-out`; 1 otherwise. Codes and JSON keys are never translated. A newer `arakun` talking to an older window that answers "unknown command" says to restart Arakun. Governs R4.
- KTD9. **What the completeness tests check.** Shortcut rows: every `bound` row in `src/keymap.rs` names a registry entry. Rows that only move focus, the selection or the text cursor inside one view are marked local and exempt: most `shown` rows, and the `bound` rows in the `Palette` context (mark row, pin, move pin), which the palette handles on its own selected row. A `shown` row that does something beyond that goes on the list: the GitHub tab's approve, comment, review, catch-up, summarize and pilot keys, the composer's send and stop, and the changes view's keep. Palette: the exhaustive match in KTD3 has no wildcard, so a new `Target` fails to compile until it maps to an action. Row helpers that are not window actions (`Copy`, and `Nothing` for rows that only show something) are exempt by name. Targets behind the private `team` and `coderlabs` features stay on their current path untouched and are exempt by name, as AGENTS.md requires. Buttons: a source-text lint reusing `src/a11y_lint.rs`'s scanner passes an `.on_click(` chain that calls the executor or carries an `// action: none, <reason>` comment, and counts the rest per file in `src/action_baseline.txt`, which may only shrink. Governs R11, R12, R13. (session-settled: user-approved — chosen over a one-time catch-up then best effort: interface lands weekly and gaps would return.)
- KTD10. **Classes for today's actions.** Plain: layout, tabs, panes, focus, zoom, toggles, opening views, new session or terminal, starting an agent from a CI run or an error, running a command in a new terminal (the same as `arakun run`), sign-in, opening a URL. Guarded: every setting flip from the palette, because the settings list of guarded ids is still unmerged on `env/keen-coral` and this keeps the strictest reading until it lands. Irreversible: quit, merging a pull request (taking the confirmed `head` as an argument), approving, commenting on or reviewing a pull request, rerunning CI, sending feedback, sending a cloud task, deleting an environment or project, discarding changes, and closing a session or tab while its turn is running (closing an idle one stays plain). The composer's send and stop are plain, as `arakun agent send` and `stop` are today. Governs R3, R9.
- KTD11. **Generated docs, like the shortcut and command tables.** `docs/actions.md` gets a table written from the registry, regenerated with `ARAKUN_BLESS=1` and checked by a test, as `docs/shortcuts.md` is from `src/keymap.rs`. It is generated with the same features as the shortcuts table and marks feature-gated actions. `docs/cli.md` regenerates from `core/src/cli.rs`. The agent hint gets one line pointing at `arakun action ls --json`; the full list stays out of the prompt.

### High-Level Technical Design

Every way in reaches one executor; only the command path passes the approval gate.

```mermaid
flowchart TB
  K[Keyboard shortcut] --> R
  M[macOS menu] --> R
  P[Palette row] -->|index to stable name| R
  B[Button] --> R
  C[arakun action run] --> S[Control socket listener]
  S -->|sets sandboxed from the socket| W[Window: action request]
  W --> G{Approval gate}
  G -->|plain, not sandboxed| R[run_action]
  G -->|guarded, irreversible or sandboxed| X[Refuse: needs-approval]
  R --> REG[(Action registry)]
  R --> SH[Existing Shell methods]
```

A command's path end to end:

```mermaid
sequenceDiagram
  participant A as Agent
  participant CLI as arakun
  participant L as Socket listener
  participant Win as Window
  A->>CLI: arakun action run split-right --env keen-coral
  CLI->>L: request {action: split-right, args, cwd}
  L->>Win: request + sandboxed (from socket)
  Win->>Win: look up, resolve arguments, check class and caller
  Win-->>L: reply {ok, code, message, data}
  L-->>CLI: reply
  CLI-->>A: one line, or JSON with --json; exit 0, 1, 2 or 3
```

The gate's decisions, in order:

```mermaid
flowchart TB
  A[Command asks for an action] --> N{Name on the list?}
  N -->|no| U[unknown-action, exit 2]
  N -->|yes| Q{Arguments resolve?}
  Q -->|no| BA[bad-argument or not-found]
  Q -->|yes| SB{Sandboxed caller?}
  SB -->|yes| NA[needs-approval, exit 3]
  SB -->|no| CL{Class}
  CL -->|guarded or irreversible| NA
  CL -->|plain| AP{Applies now?}
  AP -->|no| NN[not-now, exit 1]
  AP -->|yes| RUN[Run it, reply names what changed]
```

The command surface, as a directional sketch:

```text
arakun action ls [--json] [words…]          list actions: name, description, arguments, class
arakun action run <name> [--env <env>] [--<arg> <value>]… [--json]
arakun ls --json                            projects, environments, tabs, panes, sessions, focus
```

### Assumptions

- Until #2215 ships, sandboxed agents can list actions but run none, and no command runs a guarded or irreversible action. This follows from R7 and the missing dialog. It is intended, not a gap to fix in this plan.
- `arakun quit` and `arakun restart` stay as they are, unguarded, because people and agents already use them (`docs/cli.md`). Only `arakun action run quit` follows R9. See Open Questions.
- Actions run without raising a hidden or minimized window, except actions whose point is to be seen (open the palette, Settings, show), which raise it as `focus` does.
- An action that opens a dialog while a different dialog is open answers `not-now` instead of replacing it.
- The gpui key contexts (`!Terminal && !Browser` and similar) decide only which keys work where. A command runs the action regardless of focus.

### Risks

| Risk | Mitigation |
|---|---|
| A migrated shortcut or palette row behaves differently for the person, for example the titlebar split button, which calls a different method than SplitRight today. | Each migrated handler keeps calling the method it called before. Where two paths disagree today, PR3 keeps each button's current behavior and records the mismatch rather than picking one silently. |
| Focus-dependent handlers (`TogglePin` propagates when the composer has focus, `src/shell/panes.rs:84-91`) change meaning when called by name. | The key handler keeps its focus check before calling `run_action`; the command path skips it (Assumptions). |
| Action names become a public interface that `pins.json` and scripts depend on. | KTD2 reuses existing keys, and a test fails if a name disappears without an alias. |
| A new `arakun` binary talks to an older running window. | KTD8's restart message. |
| The button baseline starts large (1128 `.on_click(` calls in 123 files) and the lint is ignored. | Local interface opts out with a reason comment, the baseline may only shrink, and PR3 moves the window-level buttons first. |

---

## Implementation Units

### PR1: The action list, and the person's paths running it

Waits on: nothing.

### U1. Action registry and executor

**Goal:** Declare the registry and `run_action`, with classes, scopes, argument kinds and the caller context, and route nothing through it yet except a first action used by its tests.

**Requirements:** R1, R3, R9; KTD1, KTD2, KTD4, KTD7, KTD10.

**Dependencies:** None.

**Files:**
- `src/actions.rs` (new): registry entries, argument kinds, classes, scope, caller.
- `src/shell/actions_run.rs` (new): `run_action` on `Shell`, the approval gate, argument resolution.
- `src/main.rs`: module declarations.
- `GLOSSARY.md`: an **Action** entry.
- Tests in `#[cfg(test)] mod tests` at the bottom of `src/actions.rs` and `src/shell/actions_run.rs`.

**Approach:**
1. Model the registry on `core/src/cli.rs` `COMMANDS`: a static slice the tests and generators walk, with descriptions as `Text` keys so `l10n_lint` and `words_lint` cover them.
2. The gate returns a refusal for a command caller that is sandboxed, or for a guarded or irreversible action (KTD7); person callers skip it.
3. Classes for every entry follow KTD10.

**Patterns to follow:** `core/src/cli.rs` `COMMANDS` and its `agent_commands_have_a_hint_and_the_others_none` test; `Text` keys in `src/keymap.rs`.

**Test scenarios:**
- Every entry has a unique kebab-case name, a non-empty description and a class.
- A command caller asking for a plain action passes the gate; the same caller marked sandboxed gets `needs-approval`.
- A command caller asking for `quit` gets `needs-approval`; a person caller asking for `quit` passes.
- An unknown name gets `unknown-action` with the closest names (`spilt-right` suggests `split-right`).
- Numbered families accept their range and refuse `select-tab --n 9` with `bad-argument`.

**Verification:** The registry compiles under `--no-default-features --features extras` and with default features, and the tests above pass.

### U2. Shortcuts and the macOS menu run listed actions

**Goal:** Every `bound` keymap row names a registry entry, every key and menu handler calls `run_action`, and the person sees no change.

**Requirements:** R2, R11, R13; KTD3, KTD4, KTD9.

**Dependencies:** U1.

**Files:**
- `src/keymap.rs`: rows reference registry entries, local rows marked (KTD9).
- `src/palette/view.rs`: the `Palette`-context rows stay its own, marked local.
- `src/github_view/`, `src/shell/composer/` and the changes view: the `shown` rows that go on the list (KTD9) call `run_action`.
- `src/shell.rs` (handlers around lines 5044-5152), `src/shell/panes.rs`, `src/shell/session_tree/keys.rs`, `src/shell/new_dialog.rs`: handlers call `run_action`.
- `src/app_menu.rs`: Quit, Hide, Minimize, Zoom and full screen through the registry, macOS only.
- Tests at the bottom of `src/keymap.rs`.

**Approach:**
1. Replace the `Make` pointer with a reference to the entry; build each `KeyBinding` from the entry's gpui action.
2. The executor switches to the context's environment before an on-screen action (KTD4), then calls the same method the key handler calls today.
3. Keep `TogglePin`'s composer-focus propagation in its key handler.

**Patterns to follow:** existing `keymap.rs` tests `every_bound_row_has_an_action_per_key` and `the_docs_list_every_shortcut`.

**Test scenarios:**
- Every `bound` row resolves to a registry entry; a row without one fails, naming its label.
- Every row is either local or names a registry entry; a local row with a gpui action outside its own view's context fails.
- The GitHub tab's approve key and `arakun action run approve-pull --pull o/r#12` reach the same code; the command is refused with `needs-approval`.
- Covers AE1. Running `split-right` with the shown environment's context splits its pane as the key does.
- Running `split-right` with the context of an environment not on screen switches to that environment, splits it, and the reply names the switch.
- The generated `docs/shortcuts.md` table is unchanged by the migration.

**Verification:** Shortcut tests pass and `docs/shortcuts.md` shows no diff after blessing.

### U3. The palette runs listed actions

**Goal:** `run_palette_target` maps every `Target` to an action call through one exhaustive match, and the palette's own key labels come from the keymap.

**Requirements:** R2, R11, R13; KTD2, KTD3, KTD9.

**Dependencies:** U1, U2.

**Files:**
- `src/shell/palette.rs` (`run_palette_target` around 1579-1724, merge around 315-355).
- `src/palette/item.rs`, `src/palette/mod.rs` (the in-palette handling of `Todo`, `Merge`, `CloudTask` around 703-735).
- Tests at the bottom of `src/shell/palette.rs`.

**Approach:**
1. Resolve index targets to stable names before the call (KTD3, KTD6).
2. Merge keeps its confirm and passes the confirmed head as the action's `head` argument.
3. `team`/`coderlabs` targets and `Copy` keep their current path and are listed by name as exempt (KTD9).

**Patterns to follow:** the existing `match` in `run_palette_target`; pins keyed as `command:<key>`.

**Test scenarios:**
- Each non-exempt `Target` maps to a registry entry with arguments that resolve.
- A pinned `command:new-session` still opens a new session.
- Merge from the palette passes the head its confirm showed; a moved head is refused.
- The exempt list contains only `Copy`, `Nothing` and the private-feature targets.

**Verification:** Palette tests pass with default features and with `--no-default-features --features extras`.

### U4. Generated actions table

**Goal:** `docs/actions.md` lists every action, generated from the registry and checked by a test.

**Requirements:** R1, R5; KTD11.

**Dependencies:** U1, U2, U3.

**Files:**
- `docs/actions.md` (new), linked from `docs/cli.md` and `docs/shortcuts.md`.
- Test at the bottom of `src/actions.rs`.

**Approach:** Copy the marker-and-bless pattern of `the_docs_list_every_shortcut`; columns are name, what it does, arguments, class, shortcut.

**Test scenarios:**
- The table matches the registry; an added action without a blessed table fails.
- A name removed without an alias fails (KTD2).

**Verification:** `tools/check-doc-links.py` passes and the table is blessed.

### PR2: `arakun action` and agent-readable window state

Waits on: PR1, needed before this group can start because it builds on the registry and executor. It is its own pull request because a person approves every pull request here and PR1 alone is a full review.

### U5. The `action` request on the control socket

**Goal:** Carry a typed action request and the listener's `sandboxed` flag to the window, and return a code and data with the reply.

**Requirements:** R4, R7; KTD5, KTD7, KTD8.

**Dependencies:** U1.

**Files:**
- `src/control.rs` (`Request`, `Reply`, `answer`, `sandbox_allows`).
- `src/shell/commands.rs` (`listen_for_commands`, `run_command`).
- Tests at the bottom of `src/control.rs`.

**Approach:**
1. Add optional fields to `Request` and `Reply` so old ones still parse.
2. `answer` sets the flag on the incoming request from the socket it read, and `sandbox_allows` lets `action` through.
3. `run_command` hands action requests to `run_action` with a command caller.

**Patterns to follow:** the current `Request`/`Reply` serde defaults; ARAKUN-667's notes for where a typed variant fits later.

**Test scenarios:**
- A request from the sandbox socket reaches the window marked sandboxed even when its JSON claims otherwise.
- Old request JSON without the new fields still parses, and old replies still decode.
- Covers AE3. A sandboxed `action run focus-next-tab` gets `needs-approval`.
- Every action on the list, run from a sandboxed caller, gets `needs-approval`; a new action is covered without a new test.
- A sandbox-socket request whose `cwd` points at another environment still reaches the gate marked sandboxed.

**Verification:** Control tests pass; existing commands behave the same.

### U6. Stable arguments and `arakun ls --json`

**Goal:** Resolve every argument kind from the strings in KTD6, and list the ids they use.

**Requirements:** R4, R5, R10; KTD6.

**Dependencies:** U5.

**Files:**
- `src/shell/actions_run.rs` (argument resolution).
- `src/shell/commands.rs` (`ls` and `env_label` around line 555).
- `core/src/cli.rs` (`ls --json` in `COMMANDS`).
- Tests at the bottom of `src/shell/actions_run.rs` and `src/shell/commands.rs`.

**Approach:** Each argument kind owns its parse-and-resolve; resolution errors name what was looked up and where.

**Test scenarios:**
- An environment resolves by folder and by `project/env`; an unknown one gives `not-found` naming it.
- A tab id from `ls --json` resolves; an id of a closed tab gives `not-found`.
- A pull resolves from `owner/name#12`; `owner/name` alone gives `bad-argument`.
- `ls --json` lists tabs with ids, kind, title and focus, and panes per environment.
- With no project open, an environment action gives `not-now` with "no project open".

**Verification:** Resolution and listing tests pass.

### U7. `arakun action ls` and `arakun action run`

**Goal:** The command line lists and runs actions, with KTD8's replies, codes and exit codes, and agents learn about it from one hint line.

**Requirements:** R4, R5, R6, R7, R10; AE1-AE5; KTD8, KTD11.

**Dependencies:** U5, U6.

**Files:**
- `core/src/cli.rs` (`COMMANDS` entry with an agent hint line).
- `src/control.rs` (parsing `action ls|run` and printing replies).
- `core/src/agent/launch.rs` (hint text, if the hint line alone is not enough).
- `docs/cli.md` (regenerated), `docs/actions.md` (usage above the table).
- Tests at the bottom of `src/control.rs` and `core/src/cli.rs`.

**Approach:** Arguments are `--<name> <value>` taken from the action's declared arguments; `--env` is common to environment-scoped actions. `reply_wait` in `src/control.rs` (90 s today for most commands) gives `action run` 5 minutes plus a margin, like `run --ready` (KTD7).

**Test scenarios:**
- Covers AE1. `action run split-right` replies with one line naming the environment and exits 0.
- Covers AE2. `action run delete-environment --env old-spike` exits 3 with `needs-approval` and a message saying a person can do it in the window.
- Covers AE4. `action run quit` from any caller exits 3 with `needs-approval`.
- `arakun quit` still quits at once (Assumptions; see Outstanding Questions).
- `reply_wait` for `action run` exceeds 5 minutes; other commands keep theirs.
- Covers AE5. `action run spilt-right` exits 2 and suggests `split-right`.
- `action ls --json` lists name, description, arguments and class for every action, and filters by words.
- `--json` replies keep English codes under another interface language.
- An "unknown command" reply to `action` prints the restart message.

**Verification:** CLI tests pass; `docs/cli.md` is blessed. A smoke run against `arakun dev` lists actions, splits a pane in a second environment, and is refused for `quit`.

### PR3: Buttons go through the list

Waits on: PR2, merge order only, because both touch `src/main.rs` and the shell modules. It is its own pull request because a person approves every pull request here and it is a separate review: a lint and a baseline across the interface.

### U8. Button lint and the window-level buttons

**Goal:** A test fails on a new button that neither runs an action nor says why not, and the titlebar and rail buttons that duplicate shortcuts run actions.

**Requirements:** R12; KTD9.

**Dependencies:** U1, U2.

**Files:**
- `src/action_lint.rs` (new), `src/action_baseline.txt` (new), `src/a11y_lint.rs` (visibility only), `src/main.rs`.
- `src/shell/titlebar.rs` (new session, new browser tab, split), `src/shell/rail.rs` (rail and panel toggles), `src/shell/rail_blocks.rs`, `src/shell/composer/coach.rs` (existing `dispatch_action(NewSession)` calls).

**Approach:**
1. Reuse `blank` and `sources` from `src/a11y_lint.rs` and make its builder-chain walker `pub(crate)`; `src/action_lint.rs` holds only the executor-or-reason check and the baseline, with the same bless flow.
2. Pass a chain that calls the executor or carries `// action: none, <reason>`.
3. Skip items behind the `team` and `coderlabs` features.
4. Move the titlebar and rail buttons, keeping each one's current behavior (see Risks).

**Patterns to follow:** `src/a11y_lint.rs` and `src/a11y_baseline.txt`.

**Test scenarios:**
- Covers AE6. A snippet with `.on_click(` calling a `Shell` method directly fails; with the executor call or the reason comment it passes.
- A file over its baseline count fails with `file:line`; under it fails asking to lower the baseline.
- The titlebar new-session button opens a new session as before.

**Verification:** The lint passes against a blessed baseline, and the titlebar and rail buttons behave as before.

---

## Verification Contract

| When | Command |
|---|---|
| Every PR | `tools/rustfmt.sh --check` |
| Every PR | `cargo clippy --locked --all-targets --no-default-features --features extras -- -D warnings` |
| PR1 | `cargo test --locked --no-default-features --features extras <filter>` for each of `actions`, `keymap`, `palette` |
| PR2 | `cargo test --locked --no-default-features --features extras <filter>` for each of `control`, `commands`, `actions`; and `cargo test --locked --no-default-features -p arakun-core cli` |
| PR3 | `cargo test --locked --no-default-features --features extras action_lint` |
| Docs changed | `ARAKUN_BLESS=1` on the docs tests, then `tools/check-doc-links.py` |
| PR2 smoke | `arakun dev`, then `arakun action ls`, `arakun action run split-right --env <second env>` (switches to it and says so) and `arakun action run quit` (refused) against it |

The full suite, other feature sets and other platforms run in CI on each draft. Push with `LEFTHOOK_EXCLUDE=cargo-test git push` when the Git hooks are installed.

## Definition of Done

- Every requirement R1-R13 is met, apart from what Assumptions defers to #2215.
- Every shortcut and palette target a person uses does what it did before.
- Each PR's required checks pass and the PR is marked ready; nobody but a person merges.
- `docs/actions.md`, `docs/cli.md` and `GLOSSARY.md` describe the shipped behavior.
- No dead or experimental code from abandoned approaches remains in the diff.
- ARAKUN-925 has a comment naming the three pull requests.

