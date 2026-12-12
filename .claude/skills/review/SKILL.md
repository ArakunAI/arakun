---
name: review
description: Use when reviewing a diff, a branch or someone's pull request in this repository, or checking your own work before opening a pull request.
---

# review: read it as the reviewer will

Find what is wrong, in order of harm, with the line it is on and the case that breaks.
A finding you cannot point at a line and a failing case is a question, not a finding.

## Get the diff

```sh
gh pr diff <number>                       # someone's pull request
gh pr view <number> --json title,body,files,closingIssuesReferences
git diff origin/main...HEAD               # your own branch
```

Read the linked issue first: review against what it asked for, not only the code.

## Look for, in this order

1. **Correctness.** Wrong results, an unhandled error (`unwrap` on input, a `?` that
   drops context), a race between threads or with the UI, a missed platform
   (`cfg(windows)` / `cfg(target_os = "macos")` paths), an off-by-one, a panic in a
   render path.
2. **The never-list in AGENTS.md.** Code behind `team` or `coderlabs` touched; code
   copied between `cloud/` and the rest; a license added to `deny.toml`; a merge.
3. **Security and privacy.** Secrets in code or fixtures (TruffleHog fails a verified
   one; a fake one ends its line with `trufflehog:ignore`), user paths or data in logs,
   shell commands built from input, a new network call (`docs/privacy.md` must say so).
4. **The repository's rules.**
   - Tests at the bottom of the file they test, and a test for the change.
   - UI: colors, sizes, fonts from `theme` and `ui`; motion from `ui::motion`; every
     clickable element has a role and a name; text through `t!` with a key in
     `locales/en.arb`; the glossary's words. (The lints catch most; read for the rest.)
   - Shared code in `core/`, reached through `core/src/host.rs` where the app and the
     server differ.
   - An optional part behind its feature, in `shipped` or `extras`.
   - A changed command, flag, shortcut or storage path updates its docs; a new data
     file is in `core/src/paths.rs`.
   - Comments say why, not what.
5. **The pull request itself.** Title passes `tools/conventional-commits.sh title`;
   one fix or feature; the template filled in; "Ran" lists only what was run.
6. **Slop.** Duplicated helpers, a new abstraction with one user, dead code, comments
   that repeat the code, filler in docs and the description: the `anti-slop` skill's
   pass, `sh .claude/skills/anti-slop/slop-check.sh` on your own branch.
7. **Look.** A UI change gets the `design-review` pass on its screenshots.

## Report

Most severe first. For each: `file:line`, what is wrong, the input or state that
breaks it, and the fix in a sentence. End with what you did not check (a platform, a
feature build). On someone's pull request, post with `gh pr review <number> --comment`
only when the user asked you to post; never `--approve`: approving is a person's job.
