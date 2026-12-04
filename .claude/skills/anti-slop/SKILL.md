---
name: anti-slop
description: Use before committing or opening a pull request, and when the user calls something slop, verbose or AI-sounding - code, comments, docs, commit messages, issue and pull request text.
---

# anti-slop: every line earns its place

Slop is text or code that looks like work but tells the reader nothing: filler words,
comments that repeat the code, abstractions with one user, a pull request body that
replays the session. It costs every reader time, and reviewers learn to skim
everything you write.

Run this pass on your own diff before every commit that leaves your machine. `lfg`,
`review` and the other modes call it at that point.

## The pass

1. **List the suspects:**

   ```sh
   sh .claude/skills/anti-slop/slop-check.sh            # lines this branch adds
   sh .claude/skills/anti-slop/slop-check.sh --commits  # its commit messages
   gh pr view --json body --jq .body | sh .claude/skills/anti-slop/slop-check.sh --text -
   ```

   Each hit is a question, not a verdict: rewrite it, or keep it when the word is the
   right one (a quoted label, a technical term).

2. **Read the diff as a reviewer** (`git diff origin/main...`) for what a script can't
   see, and rewrite each case into the shape below.

## What it should look like

**Prose** (docs, commits, issues, pull requests, comments) follows the brand voice
(`arakun-brand`, "Voice"):
- One idea per sentence; the subject is the thing, not "this PR" or "I".
- Concrete names: the command, the file, the setting, the platform.
- Facts, then what the reader can do. Stop when that is said.
- Commit body and "More context": the why the diff can't show, nothing it can.
- Lists only for parallel items; a sentence for one thing.

**Comments** say why: the constraint, the bug it avoids, the platform quirk, the
issue number. A comment that restates the next line goes. A long explanation of an
obvious line means the code needs a better name instead.

**Code** is the smallest that does the job:
- No helper, trait or config option with one caller and no second one planned.
- No checks for states that can't happen; an error the caller can't act on is
  propagated with context, not logged and swallowed.
- No leftovers: debug prints, `dbg!`, commented-out code, `todo!()` outside a test,
  unused parameters, `#[allow(...)]` without the comment AGENTS.md asks for.
- Names from the glossary, not `data`, `info`, `helper`, `manager`, `util`.
- Tests assert behavior, not that a mock was called.

**Pull request body** follows the template, in about 150 words: who is affected and
what was wrong; what a person now sees; the commands actually run. No headings with
nothing under them ("- None." instead), no summary of the summary, no emoji beyond
the template's own heading.

**Facts you don't have** (rewriting someone else's text, or a test nobody ran) are
never invented: ask, or leave a `[bracketed]` gap and say so.

## Before and after

> This PR introduces a robust and seamless mechanism to ensure the terminal tab name
> is properly preserved across window resize events, enhancing the user experience.

> The terminal tab kept its name until the window was resized, then showed the shell's
> default. Resizing now keeps the name. Linux and macOS.

```rust
// Check if the title is empty
if title.is_empty() {
```

```rust
// macOS sends a resize before the first title, so an empty one is not a reset.
if title.is_empty() {
```

## Done when

`slop-check.sh` is clean or every remaining hit is a word you kept on purpose, and the
diff reads like the code and docs around it.
