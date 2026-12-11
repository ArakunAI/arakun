---
name: explore
description: Use when the user asks how something in Arakun works, where code lives, or why it behaves a certain way, and no change is wanted yet.
---

# explore: answer from the code

Read only: no edits, no issue, no branch. Answer the question asked, with the code to
back it.

## Where to look

- **The map:** `CONTRIBUTING.md` "Checks" notes describe the packages: the app in
  `src/`, the shared `arakun-core` in `core/`, `arakun-server` in `server/`, lienzo in
  `crates/lienzo`, the Worker in `cloud/`, the phone page in `phone/`, the Expo app for
  iOS and Android in `mobile/`.
- **The words:** `GLOSSARY.md` and the ADRs in `docs/adr/` for why it is the way it is.
- **The docs:** `docs/` per feature (`docs/features.md` first), and the specs in
  `docs/superpowers/specs/`.
- **The history:** `git log --oneline -S '<symbol>'` and `gh pr view <number>` for why
  a line changed.
- **Behind a feature:** check the `cfg(feature = …)` around the code. Don't read into
  `team` or `coderlabs` code for the user; say it is private.

## Answer

Lead with the answer in a sentence or two, then the path through the code as
`file:line` references, in the order it runs. Use the glossary's words. Say what you
did not check. When a diagram explains better (a flow across modules), make an
artifact (`arakun-artifacts`).

If the question turns into a change, say which mode fits (`debug`, `tdd`, `plan`) and
ask before switching.
