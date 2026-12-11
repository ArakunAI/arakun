---
name: refactor
description: Use when changing the structure of Arakun code without changing what it does - extracting, moving to core, renaming, splitting a module, removing duplication.
---

# refactor: same behavior, better shape

A refactor changes no behavior, so the tests that pass before pass after, untouched.
Its commits use the `refactor` type, and its pull request has nothing a person notices
("Changes: mechanical").

Outside `lfg`, AGENTS.md "Every task" still applies: find or open the issue and
claim it, branch from `origin/main`, and at the end ask the user before you open
the pull request.

## Steps

1. **Pin the behavior.** Run the tests of the modules you will touch, and read them.
   Where the code you move has no test, write one first, against what it does now, and
   commit it on its own (`test(<scope>): …`; it passes, so bisect stays clean).

2. **Pick the moves.** Name each one: extract, inline, move to `core/`, rename, split.
   One kind of move per commit, so each diff reads at a glance. A refactor that needs a
   behavior change is two pull requests: the refactor, then the change on top (the
   `stack` skill when the second needs the first unmerged).

3. **Move in small steps** with the tests green after each:
   - **To `core/`:** what both the app and `arakun-server` need. The item becomes
     `pub`; the app reaches it as `crate::<module>`. Where the two differ, core asks
     through `core/src/host.rs`, never a `#[path]` include.
   - **Renames:** to the glossary's words (`GLOSSARY.md`). A renamed setting key, CLI
     flag or stored file is a breaking change, not a refactor: keep reading the old name.
   - **Splitting a module:** keep its public items where they were (`pub use`), so
     callers don't change in the same commit.
   - **Feature gates:** code only an optional part uses stays behind its `cfg(feature)`.
     Build with `--no-default-features --features extras` and without features.

4. **Check.** `sh .claude/skills/lfg/checks.sh --run`, and the same tests as in step 1,
   which still pass without edits. A test you had to change means behavior changed:
   find out why.

5. **Format** with `tools/rustfmt.sh`, not `cargo fmt`.

## Don't

- Mix a refactor with a fix or a feature in one pull request.
- Touch code behind `team` or `coderlabs`, or copy code between `cloud/` and the rest.
- Reformat or reorder code you are not moving: it hides the real diff.
