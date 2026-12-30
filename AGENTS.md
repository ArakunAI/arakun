# Instructions for coding agents

This is the short form of [CONTRIBUTING.md](CONTRIBUTING.md), with the rules that cost
the most when broken first. CONTRIBUTING.md is the source of truth: when the two
disagree it is right, and you update this file to match. `mobile/` and
`cloud/` have an AGENTS.md of their own; read it before you change code there.

## Never

- **Merge.** Merging is a person's job: no `gh pr merge`, no `gh stack merge`. You
  open the pull request once the user says so, and make its checks pass.
- **Open a pull request the user has not asked for or approved.** Commit the work,
  tell the user it is ready, and ask; push and open it only after a yes.
- **Open a draft.** Open the pull request ready for review, not as a draft.
- **Resolve a review thread you did not fix.** Resolve the ones a pushed commit fixes;
  leave a declined one open, with your reason, for the reviewer.
- **Touch code behind the private `team` or `coderlabs` features.**
- **Copy code between `cloud/` and the rest of the repository.** `cloud/` is under
  the PolyForm Noncommercial License, the rest under AGPL-3.0.
- **Add a license to the allow-list in `deny.toml`** without asking the user.
- **Run bare `git stash` / `git stash pop`, `pkill -f` or `killall`.** They reach into other
  environments; see [Working alongside other environments](#working-alongside-other-environments).

## Every task

1. **Issue first.** Before you change anything, find the issue or open one: what is
   wrong or missing, and the plan. One issue per fix or feature. For an ArakunAI
   member with a Linear tool, use Linear (Arakun team) and fill in every field as
   [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md) says; otherwise
   `gh issue list --search` and `gh issue create`. The two sync both ways.
2. **Claim it** before any code, without being asked: assign it to the person running
   you and set it to In Progress (in Linear: `assignee: me`, `state: In Progress`; on
   GitHub: `gh issue edit <number> --add-assignee "@me"`).
3. **Keep it current.** Edit the body when the plan changes; comment decisions,
   blockers and what a reader would need.
4. **Commit** in [Conventional Commits](https://www.conventionalcommits.org/) form:
   `<type>(<scope>): <imperative, lower case, no period, under ~70 chars>`. Types:
   `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`,
   `revert`; pick the one that matches the effect for the user. Scopes and breaking
   changes: [Pull requests](CONTRIBUTING.md#pull-requests). One logical change per
   commit, one fix or feature per pull request.
5. **Ask, then open the pull request.** When the work is committed and the checks
   below pass, tell the user what it does and ask whether to open the pull request.
   Only after they ask for it or approve it: push, then
   `gh pr create --body-file -` (never `--draft`) with
   [the template](.github/pull_request_template.md) filled in, and under "How did you
   test this?" only the commands you ran. Link the issue in both trackers, each on its
   own line: `Closes #<GitHub number>` and `Closes ARAKUN-<n>` (`Refs` on both for part
   of the work). `Closes #12 (ARAKUN-34)` does not link in Linear; see
   [Linking a pull request](docs/agents/issue-tracker.md#linking-a-pull-request). The
   title is the squash commit on `main`; check it with
   `tools/conventional-commits.sh title "<title>"`.
6. **Make the checks pass**: `tools/wait-checks.sh` waits for the required checks
   only; fix any that fail. The **Human approval** status is a merge gate that a
   person resolves.
7. **Answer every review comment**: fix and push, or reply why not. Resolve the
   threads you fixed right after the push.
8. **Stopping before it is done**: comment where you stopped and what is left, unassign
   yourself and move the issue back to Todo.

A change that needs an unmerged one below it is a stack: see
[Stacked pull requests](CONTRIBUTING.md#stacked-pull-requests). A version bump also
adds `release-notes/v<version>.md`.

## Work modes

Each kind of task has a skill in `.claude/skills` with the steps for it here; pick the
one that fits before you start, and follow it together with the rules above. In Claude
Code a hook picks it for you from each message (`.claude/hooks/route-mode.sh`, rules in
`routes.tsv`); other agents find the same skills in `.agents/skills`. A message that
starts with `mode: <name>` forces a mode, and `mode: none` turns routing off.

| The task                                                                  | Mode                               |
| ------------------------------------------------------------------------- | ---------------------------------- |
| From issue to ready pull request, without check-ins                       | `lfg`                              |
| New behavior, or a bug fix, test first                                    | `tdd`                              |
| Something broken: find the cause before the fix                           | `debug`                            |
| Large or unclear work: design and plan first                              | `plan`                             |
| A throwaway experiment                                                    | `spike`                            |
| A question about the code, no change                                      | `explore`                          |
| New structure, same behavior                                              | `refactor`                         |
| Review a diff or a pull request                                           | `review`                           |
| Review comments to answer                                                 | `pr-feedback`                      |
| A failed check                                                            | `ci-red`                           |
| Build on a pull request that is not merged yet                            | `stack`                            |
| Add or update a dependency                                                | `deps`                             |
| `mobile/`, `cloud/`, one operating system                                 | `platform`                         |
| Docs, agent rules, generated tables                                       | `docs`                             |
| Stop before the work is done                                              | `handoff`                          |
| Sort and label issues                                                     | `triage`                           |
| Design a new screen, dialog or flow before building it                    | `design-ui`                        |
| A new design token or reusable component                                  | `design-system`                    |
| Look over a UI change: visual QA and polish                               | `design-review`                    |
| Build the interface, and the words in it                                  | `ui-change`, `ui-copy`             |
| Cut filler from code and text before it ships (before every pull request) | `anti-slop`                        |
| Speed, memory or agent quality                                            | `bench`                            |
| A version bump                                                            | `release-notes`                    |
| A diagram, report or deck; the brand                                      | `arakun-artifacts`, `arakun-brand` |

`sh .claude/skills/lfg/checks.sh` prints the checks below that apply to what your branch
changed (`--run` runs them).

## Before you commit

CI is the gate: run the quick checks for what you changed, fix every warning, and
leave the full suite, `cargo deny`, `zizmor` and the other platforms to CI on the
pull request. Build as CI does, without the browser: `--no-default-features --features extras`.

```sh
# Rust changed
tools/rustfmt.sh --check
cargo clippy --locked --all-targets --no-default-features --features extras -- -D warnings
cargo test --locked --no-default-features --features extras <module>   # only the modules you touched
# the Canvas tab (src/canvas*, crates/canvas, the `canvas` feature) or crates/lienzo changed
cargo clippy --locked --all-targets --no-default-features --features arakun/canvas -p arakun -p arakun-canvas -p lienzo -- -D warnings
cargo test --locked -p lienzo
cargo test --locked -p arakun-canvas
cargo test --locked --no-default-features --features canvas --bin arakun canvas
# cloud/ or mobile/dist changed
(cd cloud && npm ci && npm run check)
(cd cloud/admin && npm ci && npm run check && npm test && npm run build)
(cd cloud/artifacts && npm ci && npm run check && npm test && npm run build)
(cd cloud/canvas && npm ci && npm run check && npm test)
# mobile/ changed: see mobile/AGENTS.md; commit the rebuilt mobile/dist with it
(cd mobile && npm ci && npm run check && npm test && npm run build:web)
# assets/icons changed: regenerate the Expo app's icon table
tools/mobile-icons.py
# artifacts-kit/ changed: commit the rebuilt artifacts-kit/dist with it
(cd artifacts-kit && npm ci && npm test && npm run build)
# design/tokens.json changed: regenerate the Expo and Wear OS tokens, then
# rebuild mobile/dist and run the theme test
tools/design-tokens.py
cargo test --locked --no-default-features -p arakun-core theme
# mobile/modules/push/ios or mobile/targets changed, on macOS: `swift test` in that folder
```

- **Qlty**: run `qlty check` (installed at `~/.qlty/bin/qlty`) to lint the scripts,
  workflows, Dockerfiles and Python you changed. The repository is clean, so
  fix what it finds, or turn the rule off in `.qlty/qlty.toml` with the reason. It is
  not a CI check and does not replace the commands above. See [Checks](CONTRIBUTING.md#checks).
- A new or updated dependency: commit `Cargo.lock` with it.
- The Rust version in `rust-toolchain.toml` changes only in its own pull request that
  also fixes the new lints.
- With the Git hooks installed, push with `LEFTHOOK_EXCLUDE=cargo-test git push`.

## Code

- **Shared code** lives in the `arakun-core` crate (`core/`); the app reaches it as
  `crate::agent` and so on, and a core item the app uses is `pub`. Where the app and
  `arakun-server` differ, core asks through `core/src/host.rs`, never a `#[path]`
  include from another package.
- **Tests** go in a `#[cfg(test)] mod tests` at the bottom of the file they test.
- **Format** with `tools/rustfmt.sh`; plain `cargo fmt` stops at missing private modules.
- **UI** follows the shared patterns in [docs/design.md](docs/design.md) on every
  surface, takes colors, sizes and fonts from `theme` and `ui`, motion from `ui::motion`,
  gives every clickable element a role and a name, uses the glossary's words, and
  shows new text with `t!`. `design_lint`, `a11y_lint`, `words_lint` and `l10n_lint`
  fail the tests otherwise. Before a UI
  change, read [UI changes](CONTRIBUTING.md#ui-changes), [Motion](CONTRIBUTING.md#motion)
  and [Words in the interface](CONTRIBUTING.md#words-in-the-interface).
- **Interface text**: add a key and its `"@key"` description to `locales/en.arb`, show
  it with `t!("key", name = value)`, and put counts and names in the message as ICU
  (`{name}`, `{count, plural, …}`), never in `format!`. Keep the key when the wording
  changes a little. Never edit `locales/<language>.arb`: POEditor exports those. See
  [Words in other languages](CONTRIBUTING.md#words-in-other-languages).
- **Platforms**: code for one platform goes behind `cfg(...)`; the others still build.
- **Optional parts** sit behind a cargo feature, with everything only they use gated;
  a new feature goes in `shipped` if releases have it, `extras` if not (see
  [Optional parts](CONTRIBUTING.md#optional-parts)).
- **Comments** say why, not what, in plain, short sentences.
- **Docs**: a changed command, flag, shortcut or storage path updates the README or its
  page in `docs/` (and `docs/windows.md` if Windows differs). A new data file goes in
  `core/src/paths.rs`; then regenerate the tables with
  `ARAKUN_BLESS=1 cargo test --no-default-features -p arakun-core paths`. The shortcut
  and command tables come from `src/keymap.rs` and `src/control.rs` the same way.
  A field a command prints with `--json` is not renamed or removed within a major
  version; a new one goes in `docs/json-output.md` with `ARAKUN_BLESS=1 cargo test --no-default-features --features
  extras json_shape`.

## Working alongside other environments

Several environments (the main checkout and its git worktrees) often run on one
machine at once, each with its own agent. They share one `.git` folder and one set of
processes.

- **Stash** is shared. Set work aside with a WIP commit. If you must stash, use
  `git stash push -u -m <unique tag>`, restore with `git stash apply <sha>`, and drop
  your entry by finding its tag again.
- **Branches** are shared. `git rebase --update-refs` moves every branch in the
  rebased range, other environments' too: check `git for-each-ref --contains <base>`
  first. `gh stack` state is shared as well.
- **Your environment's branch** may hold someone's unmerged commits. Check
  `git log origin/main..HEAD` and branch from `origin/main` for a new pull request.
- **Processes** are shared. Stop only the PIDs you started; `pkill -f` and `killall`
  match other environments' servers too. `arakun dev` keeps one folder per user, so
  check what a test Arakun is running before you take shots in it.

## Where to find more

- **Setup**: if a tool or library is missing, run `tools/setup-dev.sh --yes --relay`
  (`--check` only reports), or on Windows
  `powershell -ExecutionPolicy Bypass -File tools\setup-dev.ps1 -Yes -Relay`. If it
  asks for a sudo password, give the user the command it prints.
- **First build in a new worktree on a Mac**: run `tools/warm-target.sh` before it, to
  reuse the crates another worktree compiled
  ([Faster builds on a Mac](CONTRIBUTING.md#faster-builds-on-a-mac)).
- **Issues**: [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md) (Linear
  fields, epics) and [docs/agents/triage-labels.md](docs/agents/triage-labels.md).
- **Domain words**: [GLOSSARY.md](GLOSSARY.md) and `docs/adr/`;
  [docs/agents/domain.md](docs/agents/domain.md) says how to use them.
- **Everything else** is in CONTRIBUTING.md: [Checks](CONTRIBUTING.md#checks) (what
  CI runs), [Git hooks](CONTRIBUTING.md#git-hooks),
  [Writing code](CONTRIBUTING.md#writing-code),
  [Pull requests](CONTRIBUTING.md#pull-requests) and
  [Stacked pull requests](CONTRIBUTING.md#stacked-pull-requests). When you change a
  rule there or here, run `tools/check-doc-links.py`: CI fails on a link or `#anchor` that no longer resolves.
