# Spaces and focus: plan

Spec: [2026-12-04-spaces-and-focus-design.md](../specs/2026-12-04-spaces-and-focus-design.md).
Three stacked pull requests, one Linear issue each, in one Linear project.

## PR 1: spaces, plain folders without git

1. `ProjectKind { Repo, Space }` on `Project` (`src/model.rs`) and `ProjectState`
   (`src/state.rs`), `#[serde(default)]`. Test: an old state file loads as Repo; a
   space round-trips.
2. `new_space(path)` next to `new_project` (`src/state.rs`): one environment, the
   folder, `is_checkout = true`, no branch.
3. `refresh_project` (`src/shell.rs`): skip `git::worktrees` and `sync_worktrees` for a
   space. Test: a space with no `.git` keeps its one environment.
4. Picker (`src/picker.rs`): for `NotRepo`, add "Add as a space" beside "Initialize
   and add". New `t!` keys in `locales/en.arb`.
5. `send_prompt` (`src/shell/sessions.rs`): in a space, never call
   `quick_create_env_then`; start the session in the folder. Test: a second session in
   a space makes no worktree.
6. Turn off for spaces: Changes panel and `refresh_status`, `name_after_first_prompt`,
   pull request and CI watch, the check command and the base branch setting.
7. GLOSSARY.md "Space", CONTRIBUTING.md words table, `docs/features.md`, README.
8. Checks: `tools/rustfmt.sh --check`, clippy, `cargo test ... model state picker
   sessions`, the UI lints.

## PR 2: focus for each session

1. `core/src/agent/focus.rs`: `Focus { Code, Talk, Research, Write, Plan }`, serde
   lower case, `hint(&self) -> Option<&str>` and `default_permission`. Tests for each.
2. `Session.focus` and `SessionState.focus` (default Code); `Project` default focus:
   Code for Repo, Talk for Space.
3. Pass the focus into `launch::agent_hint` and `thread.rs`'s `claude_system_hint`, so
   every agent gets the focus text where it gets the hint today. Test: the Talk hint
   is in Claude's `_meta.systemPrompt.append` and Codex's developer instructions.
4. `workers_ai::system_prompt`: the opening line and rules depend on focus; Code stays
   byte-for-byte the same (test).
5. Deferred: the default permission level per focus (see the spec, "Decided while
   building").
6. Composer chip to pick the focus before the first prompt; read-only after. Roles and
   names for `a11y_lint`, keys in `locales/en.arb`. Screenshots with `arakun dev`.
7. GLOSSARY.md "Focus", docs.
8. `bench`: run a Talk and a Research task on Claude and Workers AI against main.

## PR 3: Chats

1. `paths::CHATS` in `core/src/paths.rs`; regenerate the tables
   (`ARAKUN_BLESS=1 cargo test --no-default-features -p arakun-core paths`).
2. A built-in space for it, made on first use, not listed in state as a user's
   project, not removable.
3. Sidebar piece "Chats" (`src/sidebar.rs`) in the default preset, and an action
   `new-chat` with a shortcut (`src/keymap.rs`, `src/actions.rs`); regenerate the
   shortcut tables.
4. `new_session` no longer returns early with no projects: it opens a chat. The
   welcome screen gets a "New chat" button.
5. `docs/privacy.md`, `docs/storage-and-env.md`, `docs/shortcuts.md`, README.
6. `design-review` on the sidebar and welcome screen.
