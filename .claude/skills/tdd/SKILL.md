---
name: tdd
description: Use when building a behavior or fixing a reproducible bug test-first in this repository ("tdd", "test-first", "red-green"), in Rust, the web parts or the apps.
---

# tdd: test first

Red, green, refactor: watch the test fail for the right reason before writing the code,
then write only enough code to pass it. A skill pack of your own for TDD discipline
still applies; this skill adds where tests live here and how to run them.

Outside `lfg`, AGENTS.md "Every task" still applies: find or open the issue and
claim it, branch from `origin/main`, and at the end ask the user before you open
the pull request.

## Where the test goes

| Code | Test | Run it |
| --- | --- | --- |
| The app, `src/<module>…` | `#[cfg(test)] mod tests` at the bottom of the same file | `cargo test --locked --no-default-features --features extras --bin arakun <module>` |
| Core, `core/src/<module>…` | the same, in the core file | `cargo test --locked --no-default-features -p arakun-core <module>` |
| Lienzo, `crates/lienzo` | the same | `cargo test --locked -p lienzo` |
| The Canvas engine and commands, `crates/canvas` | the same | `cargo test --locked -p arakun-canvas` |
| The Canvas tab, `src/canvas*` | the same | `cargo test --locked --no-default-features --features canvas --bin arakun canvas` |
| `cloud/`, `artifacts-kit/` | next to the code, as that folder already does (Vitest) | `(cd <dir> && npm test)` |
| `mobile/` | next to the code (Jest) | `(cd mobile && npm test)` |
| `mobile/modules/push/ios` | `Tests/` there | `swift test` there, on macOS |

The filter is a substring: `<module>::` or the test's name narrows it when the module
name is common. Never a separate `tests/` file for a Rust module: AGENTS.md puts tests at the bottom of
the file they test. Look at the module's existing tests first and copy their helpers
and naming.

## The cycle

1. **Red.** Write one test for one behavior, named for the behavior
   (`keeps_the_tab_name_on_resize`). Run it. Done when it fails **and** the failure says
   the behavior is missing: a compile error or a panic in setup is not red yet. For a
   new function, add a stub (`todo!()`) so the test compiles and fails on the assertion.

2. **Green.** The smallest change that passes. Run the module's tests, not only the new
   one. Done when they all pass.

3. **Refactor** with the tests green: duplication, names (the glossary's words), the
   shared code in `core/` if both the app and the server need it. Run them again.

4. Next behavior: back to 1. Edge cases are their own tests (zero, empty, the largest
   value, a non-ASCII name, Windows paths behind `cfg(windows)`).

5. **Finish.** Inside `lfg`, hand back at its step 4 (checks, anti-slop, commit).
   On its own: `sh .claude/skills/lfg/checks.sh --run`, the `anti-slop` pass, then
   commit the test together with the code that makes it pass: a commit with a failing
   test breaks `git bisect`.

## Traps here

- **Reuse before you add.** Search first (`grep -rn "fn <likely_name>" src core/src`):
  helpers are often copied privately in several modules. Move one to `core/` and point
  the callers at it rather than adding another copy.
- **UI behavior** is tested on the model or state, not by pixels; a visual check is
  the `ui-change` skill's headless screenshot.
- **Tests that read this machine** (Claude Code, the Cloudflare sign-in) are
  `#[ignore]`, so CI skips them. Don't make a new test depend on the machine.
- **Lint tests** (`design_lint`, `a11y_lint`, `words_lint`, `l10n_lint`) fail on UI
  code that skips `theme`, a role or `t!`; they are part of green.
- **Interface text** a helper returns (a size, a count) goes through `t!` with ICU
  in the view, not `format!` (AGENTS.md "Interface text").
- **A bug fix** starts with the test that reproduces the report; if you cannot make
  one fail, switch to `debug`.
