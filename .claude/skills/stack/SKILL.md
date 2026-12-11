---
name: stack
description: Use when new work needs a pull request that is not merged yet, or when changing, syncing or untangling a chain of stacked pull requests.
---

# stack: pull requests that build on each other

The rules and commands are in CONTRIBUTING.md under "Stacked pull requests"; read that
section first. This skill adds the checks that keep a stack from hurting other
environments, which share this `.git`.

## Before you stack

- **Does it depend on it?** If the new work doesn't need the unmerged change, branch
  from `origin/main` instead, so each can merge alone.
- **Is the lower pull request settled?** If its approach is still under discussion, wait:
  a change there rewrites everything above.
- **Depth:** about four at most. Get the bottom ones merged first.
- Read the lower one:
  `gh pr view <number> --json headRefName,baseRefName,state,reviewDecision,isCrossRepository`.
  A pull request from a fork (`isCrossRepository: true`) can't be in a `gh stack`;
  use the steps without it.

## Build on it

With `gh stack` (`gh extension list` shows it; else `gh extension install github/gh-stack`),
and only when the lower branch is yours: `gh stack` state is shared with the other
environments, so don't adopt someone else's branch into it.

```sh
git fetch origin
gh stack init <lower branch>           # adopts the existing branch
gh stack add pr/<topic>                # your branch on top
```

Otherwise, with Git: `git switch -c pr/<topic> origin/<lower branch>`, and push it
(`LEFTHOOK_EXCLUDE=cargo-test git push -u origin pr/<topic>`) before you open the
pull request.

Then the usual issue, work and checks (the `lfg` steps). Ask the user before you open
the pull request (AGENTS.md "Every task"). Once they say yes, open it against the
branch below with `gh pr create --base <lower branch>` (not `--draft`, whatever
CONTRIBUTING.md's examples show), a full title and the filled-in template ending
Changes with `Stacked on #<number>.`. Link with
`gh stack submit --auto` **after** creating the pull requests yourself; never let
`gh stack submit` create them (they come out ready, with titles that fail the check),
and never pass `--open`.

## Before any rebase

Branches are shared with the other environments on this machine.

```sh
git for-each-ref --contains <base> --format='%(refname:short)' refs/heads
git worktree list
```

`git rebase --update-refs` moves **every** branch in the range, including someone
else's: if that list holds a branch that is not yours, rebase without `--update-refs`
and move your branches one by one. A branch checked out in another worktree is skipped
silently.

## When the bottom one merges

`gh stack sync --prune`, or the manual `--onto` steps in CONTRIBUTING.md, taking the
merged head from GitHub, not your local branch. Check that the next pull request now
targets `main` (`gh pr edit <next number> --base main` if not).

## Never

Merge, `gh stack merge` (the hook blocks it), or merge a pull request into the branch
below it: its title then never reaches `main` and the release notes lose it.
