---
name: docs
description: Use when changing the README, docs/, the agent rules (AGENTS.md, CLAUDE.md, CONTRIBUTING.md), the glossary or ADRs, or the tables generated from code.
---

# docs: the written parts

## Which file

| Change | Where |
| --- | --- |
| A command, flag, shortcut or storage path | the README or its page in `docs/` (`docs/cli.md`, `docs/shortcuts.md`, `docs/storage-and-env.md`), and `docs/windows.md` if Windows differs |
| A new data file | `core/src/paths.rs`, then regenerate the tables (below) |
| A rule for contributors | `CONTRIBUTING.md` (the source of truth), then the short form in `AGENTS.md` |
| A word the project uses | `GLOSSARY.md`; for interface words, "Words in the interface" in `CONTRIBUTING.md` |
| A lasting decision and its why | a new ADR in `docs/adr/`, numbered after the last |
| Something a person sees in a release | `release-notes/` (the `release-notes` skill) |
| A cause someone will meet again | `docs/solutions/` |

## Generated tables

Don't edit them by hand; regenerate and commit what changes:

```sh
ARAKUN_BLESS=1 cargo test --no-default-features -p arakun-core paths   # storage paths
ARAKUN_BLESS=1 cargo test --no-default-features keymap                 # shortcuts
ARAKUN_BLESS=1 cargo test --no-default-features control                # commands
ARAKUN_BLESS=1 cargo test --no-default-features --features extras json_shape   # --json fields
```

## Writing

Plain, short sentences in the project's voice: the `arakun-brand` skill for anything
public, `ui-copy` for interface text. Use the glossary's words. Say why, not only what.

## Check

```sh
python3 tools/check-doc-links.py      # CI fails on a link or #anchor that no longer resolves
```

Renaming a heading breaks its `#anchor` everywhere: search for it
(`grep -rn '#<old-anchor>' --include='*.md' .`). The commit type is `docs`.
