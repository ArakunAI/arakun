---
name: ci-red
description: Use when a check on a pull request or a workflow on main has failed, or the user asks why CI is red.
---

# ci-red: a failed check

Read the failure before you change anything. Budget: **one** rerun for a failure that
is not the change's fault, and **two** fix-and-push rounds for the red check. Past
that, stop and report. A global `recover-ci` skill does the same job; in this
repository, use this one.

With review comments open too (`pr-feedback`): fix the red check first, then the
comments, and push them together when you can. CodeRabbit re-reviewing a push does not
count against the budget.

## Steps

1. **Name the check.** Take the names from GitHub; never guess them.

   ```sh
   gh pr checks <number>                  # without a number: this branch's pull request
   gh run list --branch main -L 10        # a workflow on main
   ```

2. **Read the log** of the failed job, from the first error, not the last line:

   ```sh
   gh run view <run id> --log-failed | grep -nE 'error|FAILED|panicked|warning:' | head -50
   ```

3. **Sort it:**

   | Looks like | It is | Do |
   | --- | --- | --- |
   | clippy or rustfmt on lines the pull request changed | the change | fix |
   | a test the pull request touches, or its module | the change | fix (the `debug` skill if not obvious) |
   | **Pull request title** | the title | check with `tools/conventional-commits.sh title "<new title>"`, then `gh pr edit --title "<new title>"` |
   | **Changelog entry** | a version bump without its entry | the `release-notes` skill |
   | **Secrets** (TruffleHog) | a secret, or a fake one in a new file | remove and rotate a real one (tell the user); end a fake one's line with `trufflehog:ignore` |
   | `cargo deny` | a dependency, advisory or license | the `deps` skill; a license needs the user |
   | a doc link (`check-doc-links.py`) | a moved file or heading | fix the link |
   | a runner, network or registry timeout, a cancelled job | not the change | one rerun: `gh run rerun <run id> --failed` |
   | the same failure on `main` | not the change | say so on the pull request with the `main` run link; don't fix it here |

4. **Reproduce locally** before you push a fix: the command from the log, or
   `sh .claude/skills/lfg/checks.sh --run`. Build as CI does:
   `--no-default-features --features extras`. iOS needs macOS; on Linux, read the log
   and leave the build to CI.

5. **Fix, commit, push** (`LEFTHOOK_EXCLUDE=cargo-test git push`), then
   `tools/wait-checks.sh`. Done when it exits 0. A draft someone else opened stays as
   it is; marking it ready is their call.

## Out of budget

Comment on the pull request: the check, the first error, what you tried, and what you
think is wrong. Tell the user. Don't mark a draft ready, don't `#[ignore]` a
failing test to get green, and never skip a check.

## On main

A red workflow on `main` after a merge: find the commit that broke it
(`gh run list --workflow <name> --branch main`), open a Bug issue with the run link,
and fix it in its own pull request.
