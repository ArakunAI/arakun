---
name: spike
description: Use when the user wants a quick throwaway experiment or prototype in Arakun to learn whether something works, not code to keep.
---

# spike: learn fast, keep nothing

A spike answers one question ("does GPUI let us…", "how slow is…"). Its code is thrown
away; what it taught is kept.

## Rules

- **Say the question first**, in one line, and what result would answer it.
- **Its own branch**, from `origin/main`: `git switch -c spike/<topic> origin/main`.
  No issue, no pull request, no tests unless a test is the fastest way to answer.
- **Time-box it.** If the answer doesn't come, stop and say what you learned so far.
- **Shortcuts are fine** here (`unwrap`, hard-coded values, a print), but the rules
  that protect other people still hold: no `team` / `coderlabs` code, nothing copied
  across the `cloud/` license line, no shared-state commands (`git stash`, `pkill -f`),
  no secrets in commits.
- **Run it** headless with `arakun dev` for app behavior, or a test, or `bench`.

## End

Report: the question, the answer, the evidence (numbers, a screenshot), and what a real
version would need. Ask whether to keep the branch. Building it for real is new work:
`plan` or `lfg`, from `origin/main`, not on the spike branch. Delete the spike branch
when the user is done with it.
