# Issue tracker: Linear

Issues and specs for this repository live in [Linear](https://linear.app/arakun), in
the **Arakun** team. Linear syncs both ways with GitHub issues on `ArakunHQ/arakun`, so
an issue made in one shows up in the other with its comments, status and assignee.
The rules for filling in an issue are under "Tracking work in issues" in AGENTS.md;
follow them. This file only says how the skills map onto Linear.

Use the Linear MCP tools (`mcp__plugin_linear_linear__*`). Someone outside the
ArakunHQ organization, or a session without Linear, uses `gh issue` on
`ArakunHQ/arakun` instead, and the sync copies it into Linear.

## Conventions

- **Find before you create**: `list_issues` with `team: "Arakun"` and a `query`.
- **Create an issue**: `save_issue` without `id`, with `team: "Arakun"`, a title, a
  description, one type label (Bug, Feature or Improvement), the `area:` label,
  `priority` (never 0) and `estimate`. Put long agent detail in a collapsible
  `+++ Agent notes` section at the end of the description.
- **Read an issue**: `get_issue` with the identifier (for example `ARAKUN-123`), then
  `list_comments` for the discussion.
- **List issues**: `list_issues` filtered by `team`, `state`, `label`, `assignee` or
  `project`. Follow the `cursor` while `hasNextPage` is true.
- **Sub-issue**: `save_issue` with `parentId` set to the parent issue.
- **Blocking**: `save_issue` with `blockedBy` on the waiting issue. An issue is
  unblocked when every blocker is Done or Canceled.
- **Comment**: `save_comment` on the issue.
- **Labels**: `addLabels` / `removeLabels` on `save_issue`. Never pass `labels`, which
  replaces the whole set. Don't touch `Migrated`, `enhancement` or `rust`; the sync
  sets them.
- **Status**: Backlog, Todo, In Progress, In Review, Done, Canceled, Duplicate. Set In
  Progress and `assignee: "me"` as soon as work starts. The linked pull request moves
  it on from there.
- **Close without doing it**: comment why, then set the status to Canceled (or
  Duplicate, with the duplicate linked).
- **Pull requests**: link with `Closes #<number>` using the number of the GitHub issue
  the sync made, not the Linear identifier.

## Epics

Work that needs several pull requests is a Linear **project** in the Arakun team, not
one big issue. Each part is its own issue in that project, one per pull request.

## When a skill says "publish to the issue tracker"

Create a Linear issue in the Arakun team, as in **Create an issue** above.

## When a skill says "fetch the relevant ticket"

Read it as in **Read an issue** above.

## Wayfinding operations

Used by `/wayfinder`.

- **Map**: a Linear project in the Arakun team. The project description holds the
  Notes / Decisions so far / Fog.
- **Child ticket**: an issue in that project. Add a label for its kind only if one
  exists; don't create `wayfinder:*` labels without asking.
- **Frontier query**: the project's open issues (Backlog or Todo) with no open blocker
  and no assignee; the first in the project's order wins.
- **Claim**: set `assignee: "me"` and status In Progress, the session's first write.
- **Resolve**: comment the answer, set the issue to Done, then add a line with the gist
  and a link to the project's Decisions so far.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repository treats outside pull
requests as feature requests; `/triage` reads this flag.)_
