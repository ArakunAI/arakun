<!-- Write this so a reader who opens no files still knows why the pull request is needed and what it does. Aim for 150 words or fewer; screenshots, code blocks and <details> blocks don't count. A section you have nothing for gets one bullet: "- None." -->

## Problem

<!-- First line: who is affected and what is wrong for them today. A fix says what breaks (and on which platform); a feature names the goal and what stands in the way; a chore says who is blocked. It should stay true under a different solution. The code path goes under Changes. -->

<!-- Required: every pull request links its issue (open one first if there is none). ISSUE_ID is the GitHub number, also for an issue opened in Linear. "Closes" lets merging close it; use "Refs" on both lines instead when it only does part of the work. The second line links the Linear issue: keep the keyword directly before the identifier, and delete the line if you have no Linear access. -->
Closes #ISSUE_ID
Closes ARAKUN-LINEAR_ID

## Changes

<!-- For each change a person can notice, say what they will now see or do differently, not only the code that does it. Mark the rest as mechanical so a reviewer knows nothing user-visible hides in it. -->

<!-- UI changes: add a before and after screenshot. A short GIF or animated WebP can replace the after screenshot for an interaction one picture can't show. `arakun dev start` and `arakun dev shot` take one without touching your own screen. -->

<!-- New CLI commands or flags (`arakun mem`, `arakun page`, `arakun agent`...): show the usage line and one example. -->

<!-- New dependency: name it and what uses it; the same note goes beside it in `Cargo.toml` or `package.json`. -->

<!-- Code for one platform: say which, and that it sits behind `cfg(...)`. -->

<!-- Breaking change (a CLI flag, a setting or a stored file format that no longer works as before): put `!` in the title, a `BREAKING CHANGE:` line in the commit message, and say here what people do instead. -->

<!-- Stacked on another pull request? End this section with "Stacked on #NUMBER." -->

## How did you test this?

<!-- Steps to reproduce and verify, and what you expected to see. Name the automated tests you added or changed and the regression each one catches; if none was needed, say what existing coverage applies or why a test would not help. Say what you could not try. -->
<!-- Agents: do NOT claim manual testing you haven't done. -->

**Tested on:** <!-- Linux (Wayland / X11), Windows, macOS; with or without the `browser` feature. For CI-only changes: "GitHub Actions only". -->

**Ran:**

<!-- Only the commands you ran yourself, one per bullet; CI runs the rest, so leave out what you did not run. Pick from "Before you commit" in AGENTS.md (and mobile/ or cloud/AGENTS.md) for the parts you changed:
- Rust: `tools/rustfmt.sh --check`, `cargo clippy --locked --all-targets --no-default-features --features extras -- -D warnings`, `cargo test --locked --no-default-features --features extras <module>`
- Code for one platform: clippy for another target too, such as `--target x86_64-pc-windows-gnu`
- UI: `tools/layout-audit.sh` (Linux with `Xvfb`)
- `cloud/`: its `npm` checks
- `mobile/`, `artifacts-kit/`: their `npm` checks, with the rebuilt `dist` committed
- Dependencies: `cargo deny check`, with `Cargo.lock` committed
Don't paste pass counts; long output goes in a <details> block. -->

- `command`

## Docs

<!-- Changed a command, flag, shortcut or storage path? Update the README or its page in docs/ (and docs/windows.md if it differs on Windows). Also the platform table, a CLI usage string, or a skill in .claude/skills if they changed. Name what you updated, or write "- None." -->

## 🤖 Agent context

<!-- Fill this in if an agent wrote or co-wrote this pull request. Delete it for fully human-written ones. -->

<!-- Keep one: "Human-driven (agent-assisted)" when a person directed the work, or "Fully autonomous" when no one did. -->

**Autonomy:** Human-driven (agent-assisted) - or - Fully autonomous

<!-- The tool and exact model, e.g. "Arakun + Claude Code, Opus 5.5". List each model that wrote code. -->

**Agent:** tool, model

<!-- Every skill that ran (e.g. /arakun-artifacts, /simplify), or "None". -->

**Skills:** `/skill`

<details>
<summary>More context for AI agents</summary>

<!-- Agents: collapsed by default and not counted toward the 150 words.
     Rewrite it on every push to describe the pull request at that commit; replace stale bullets, never append a log.
     One line per bullet, under 25 words, 8 bullets at most. Delete a field you have nothing for.
     Paraphrase the user's intent, never paste prompts. Leave out tool output and anything private from the session (keys, tokens, paths under your home directory, other people's data). -->

- **Decisions:** one bullet per decision, and why it beat the obvious alternative
- **Follow-ups:** work left for a later pull request
- **Read closely:** files or lines that need a careful review

</details>

<!-- Rules for agents opening a pull request here:
- Title: Conventional Commits, <type>(<scope>): <description>, as AGENTS.md and CONTRIBUTING.md describe. Pull requests are squashed, so the title becomes the commit on main, and CI fails a title that breaks the rules. Check one with `tools/conventional-commits.sh title "<title>"`.
  ✅ fix(terminal): keep the tab name on resize
  ❌ Fixed some terminal bugs.
- Voice: the subject of each sentence is the change, not its author. No "I" in the body; authorship is stated once, under Agent context.
- Body: describe the rationale, not a replay of the session. Pass it straight to `gh pr create --body-file -` on stdin so markdown and newlines survive.
- Ask first: open a pull request only after the user asks for it or approves it, and never with `--draft`. Get rustfmt, clippy and the tests of the modules you touched green locally, let CI run the rest, and wait for it to pass (`tools/wait-checks.sh`).
- Labels: don't set them; a workflow adds area labels from the changed paths.
- Split instead of stuffing: if the diff holds separable steps (a rename then a rewrite, a refactor then a feature), open them as separate pull requests. If a later step needs an earlier one, stack them (`--base` the branch below, "Stacked on #N." under Changes); see "Stacked pull requests" in CONTRIBUTING.md.
- Never write an @mention you have not verified this session (`gh api user`, `gh pr view --json author,assignees`); never guess a handle from a display name.
- This repository is public (AGPL-3.0): no secrets, private logs or other people's data in code, fixtures, commits or this description.
- Agent-written pull requests always need a human review; do not self-merge or approve.
-->
