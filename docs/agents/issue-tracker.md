# Issue tracker: Linear

Issues and specs for this repository live in [Linear](https://linear.app/arakun), in
the **Arakun** team. Linear syncs both ways with GitHub issues on `ArakunHQ/arakun`, so
an issue made in one shows up in the other with its comments, status and assignee.
AGENTS.md says when to open, claim and update an issue ("Every task"). This file says
how to fill one in, and how the skills map onto Linear.

Use the Linear MCP tools (`mcp__plugin_linear_linear__*`). Someone outside the
ArakunHQ organization, or a session without Linear, uses `gh issue` on
`ArakunHQ/arakun` instead, and the sync copies it into Linear.

## Fields

Fill in more than the title and body, so the issue can be sorted and planned. Set the
fields when you create it, and update them when the plan changes.

- **Team:** Arakun for everything in this repository. Its Website sub-team is only for
  the website, which lives in its own repository.
- **Labels:** one type, Bug, Feature or Improvement, plus the `area:` label for the
  code it touches (`area: app`, `area: cloud`, `area: phone`, `area: browser`,
  `area: artifacts`). Add `documentation` or `accessibility` when they fit.
- **Priority:** Urgent (`1`) when it is broken for people now: a crash, lost data, a
  security problem or a release blocker. High (`2`) for what comes next, such as a bug
  many people hit. Medium (`3`) for planned work; the usual choice. Low (`4`) for nice
  to have. Never No priority (`0`). A priority the user named wins.
- **Estimate:** the size of the plan on the team's T-shirt scale: XS (`1`) a small
  change in one place, S (`2`) a few files, M (`3`) a day or so, L (`5`) several days,
  XL (`8`) too big: split it into sub-issues.
- **Status:** In Progress once work starts; the linked pull request moves it on.
- **Links:** the parent for a sub-issue, and blocked by when it waits on another issue.

Unsure of a value? Choose the closest and say why in a comment; leave none blank. Ask
the user before creating a team, label or cycle.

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
one big issue or a tracking issue. Search the projects first. Otherwise create one with
a short summary, the goal in the description, the person running you as lead, and a
priority. Each part is its own issue in that project, one per pull request, with every
field above; split a part with steps into sub-issues.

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
