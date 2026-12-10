# Move CI to Depot CI

## What and why

Most workflows already run on Depot runners, but GitHub Actions still runs them.
Depot CI is Depot's own engine for the same YAML: workflows live in
`.depot/workflows/`, Depot schedules them, and it reports back to GitHub as check
runs. Move every workflow it can run there, and add a workflow that keeps Depot
CI's secrets and variables in step with GitHub's.

## What Depot CI cannot do

From [Depot CI compatibility](https://depot.dev/docs/ci/compatibility), checked
2026-12-09:

- **No macOS or Windows** machines; a non-Depot label falls back to
  `depot-ubuntu-latest`.
- **No `jobs.<id>.environment`**: no protected environments, no required
  reviewers.
- **No `issues`, `check_run`, `release`** and the other GitHub-only triggers.
  `pull_request`, `pull_request_target`, `workflow_run`, `workflow_call`,
  `issue_comment`, `pull_request_review*`, `schedule` and `workflow_dispatch` work.
- A GitHub workflow cannot call a Depot one (`uses:`), and `workflow_run` only links
  workflows that run on the same system.

## Where each workflow goes

| Workflow | Goes to | Change |
| --- | --- | --- |
| conventional-commits, doc-links, release-notes, labels, deny, dependency-review, secrets, zizmor, rust-stable, bench-releases | Depot CI | none beyond `runs-on` |
| review-submitted, human-approval, reviewers, labeler, cla | Depot CI, together | reviewers drops `check_run`; the chain is linked by `workflow_run`, so it moves as one |
| ci (Linux jobs), pr-report | Depot CI, together | pr-report follows CI by `workflow_run` |
| ci (Windows, macOS, iOS jobs) | stays: new `ci-desktop.yml` | |
| cloud-check, cloud-health | Depot CI | no `cloud-watch` environment; their secrets are limited to these two workflows in Depot |
| runner-sizing | Depot CI | reads Depot CI's jobs instead of GitHub's runs API |
| release, ios-release, android-release, mobile-release, cloud-deploy | stays | macOS, Windows and signing environments with required reviewers; ios-release, android-release and cloud-deploy are only called from release.yml |
| issue-labeler | stays | `issues` trigger |
| codeql | stays | codeql-action looks up the GitHub Actions run it is in, which a Depot CI run doesn't have |
| scorecard | stays | publishing needs a GitHub-hosted runner |
| depot-sync (new) | stays | only a GitHub workflow can read GitHub secrets |

## Splitting ci.yml

- `.depot/workflows/ci.yml` (name `CI`): What changed, Clippy (no warnings), Clippy
  (Linux, browser), Tests (Linux, no browser), Server, Cloud, Android, Report and
  Release size. The job names stay the same, so the required checks keep their
  names.
- `.github/workflows/ci-desktop.yml` (name `CI desktop`): its own What changed job,
  Clippy (Windows), Tests (Windows, no browser), macOS and iOS.
- `release.yml` calls `ci-desktop.yml` as before. Its `main-ci` job checks main's
  Linux jobs by name through the check-runs API for the commit (any app), not the
  Actions runs API. When main's Depot CI did not pass for that commit, the release
  stops instead of running the Linux jobs again, because GitHub can no longer run
  them.
- `tools/wait-checks.sh` reads check runs, so it already works with any app; only its
  macOS, iOS and Android names need to match.

## Required checks

main's ruleset ties Clippy (no warnings), Tests (Linux, no browser),
cla-assistant and Human approval to the GitHub Actions app (15368). Each one
changes to **Any source** in the same change that moves its workflow, never
earlier. An admin makes this change in the ruleset; the pull request says so and
stays a draft until it is done. Any source also lets anyone with write access set a
status of that name: that is accepted, as the checks already run on code that
anyone with write access controls.

## Secrets: depot-sync.yml

- One-way, with GitHub as the source of truth. It runs on GitHub Actions on a Depot
  runner, by hand, every Monday, and on a push to main that changes the workflow.
- GitHub gives a workflow only the secrets it names, so the workflow lists each name
  that it copies. One job copies repository secrets and variables. Environment
  secrets need one job per environment (`environment: cloud-watch`), and they go to
  Depot limited with `--workflow` to the workflows that used the environment.
- Values go through stdin: `printf '%s' "$V" | depot ci secrets set NAME
  --from-stdin --repo ArakunAI/arakun`, and `depot ci vars add NAME --value`.
  They never appear on a command line or in the log.
- `DEPOT_TOKEN` is a repository secret of an organization token that can write
  Depot CI secrets. The job has `permissions: {}`, no checkout of pull request code,
  and runs only on main.
- Signing secrets (`release-signing`, `nightly-signing`, `release-tagging`,
  `production`) are not copied: the workflows that use them stay on GitHub.
- It lists the names Depot has for the repository, without deleting any, so a
  name added in Depot by hand shows up.

## Fork pull requests

Workflows that run on `pull_request` from a fork must not get the copied secrets.
Each one is checked against Depot's handling of fork pull requests before it moves.
The copied secrets are limited by workflow, so `ci.yml` and the pull request
workflows get none of them.

## Tooling that assumes .github/workflows

actionlint (`.github/actionlint.yaml`, its Depot labels), zizmor, the
`reviewers.yml` diff filters (`runs-on:.*macos`), `runner-sizing.mjs`, the AGENTS.md
and CONTRIBUTING "Checks" section and `.greptile/config.json` all point at
`.github/workflows/`. Each change updates the ones it touches; the change that
adds the first Depot workflow points actionlint and zizmor at `.depot/` too.

## Rollback

The GitHub workflow is deleted only in the change that adds its Depot copy. To go
back, revert that change and set the ruleset back to the GitHub Actions app.
