---
name: triage
description: Use when sorting, labelling or grooming issues in the Arakun team in Linear, or deciding what an incoming issue needs.
---

# triage: sort the issues

Issues live in Linear (the Arakun team), synced with GitHub. The fields are in
`docs/agents/issue-tracker.md`, the state labels in `docs/agents/triage-labels.md`.

## For each issue

1. **Read it** with every comment (`get_issue`, then every page of `list_comments`),
   and the screenshots (`extract_images`).
2. **Duplicate?** `list_issues` with `team: "Arakun"`, a `query`, and closed states
   too. A duplicate goes to Duplicate with `duplicateOf` and a comment linking it.
3. **Fields.** One type label (Bug, Feature or Improvement), the `area:` label,
   priority (never 0; Urgent only when it is broken for people now), estimate on the
   T-shirt scale. Change labels with `addLabels` / `removeLabels`, never `labels`.
   Don't touch `Migrated`, `enhancement` or `rust`.
4. **State label**, one of: `needs-info` (ask the reporter a specific question in a
   comment), `ready-for-agent` (fully specified: what is wrong, where, and how to know
   it is fixed), `ready-for-human` (needs judgment, design or access an agent lacks),
   `wontfix` (comment why, move to Canceled). Remove `needs-triage` when one is set.
5. **Too big?** An XL estimate means sub-issues (`parentId`), or a project if it needs
   several pull requests.

## Report

A short table: issue, what you set, and why for anything not obvious. Ask the user
before creating a label, team or cycle, before closing anything someone else opened
recently, and before raising anything to Urgent.
