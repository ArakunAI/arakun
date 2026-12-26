# Issue tracker: Linear

Issues, specs and Wayfinder maps for this repository live in [Linear](https://linear.app/arakun), in
the **Arakun** team. Linear syncs both ways with GitHub issues on `ArakunAI/arakun`, so
an issue made in one shows up in the other with its comments, status and assignee.
AGENTS.md says when to open, claim and update an issue ("Every task"). This file says
how to fill one in, and how the skills map onto Linear.

Use the Linear MCP tools (`mcp__plugin_linear_linear__*`). Someone outside the
ArakunAI organization, or a session without Linear, uses `gh issue` on
`ArakunAI/arakun` instead, and the sync copies it into Linear.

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

## Settings

| Setting | Value |
| --- | --- |
| Linear workspace | Arakun (`3d5896d9-bd35-411c-b605-b62e034eaabf`) |
| Scope | The **Arakun** team, not one project: projects are epics (see **Epics**) |
| Default creation team | `ARAKUN` (`8b4b9034-fa97-447d-b9db-04ee52b0f360`) |
| GitHub PR repository | `ArakunAI/arakun` |
| Completed status | Done (`9b2c4172-42a3-43eb-9c1d-de1b36fcb43f`) |
| Canceled status | Canceled (`88d2e49f-cfa4-4bed-b29b-865eeec5a362`); Duplicate for duplicates |

If access, permissions or a required field is missing, say which operation it blocks.
Never switch to another tracker on your own.

## Conventions

- **Find before you create**: `list_issues` with `team: "Arakun"` and a `query`.
- **Create an issue**: `save_issue` without `id`, with `team: "Arakun"`, a title, a
  description, one type label (Bug, Feature or Improvement), the `area:` label,
  `priority` (never 0) and `estimate`, plus `project` when it belongs to an epic. Put
  long agent detail in a collapsible `+++ Agent notes` section at the end of the
  description. After an uncertain write, look for the issue before you retry.
- **Read an issue**: `get_issue` with the identifier (for example `ARAKUN-123`), then
  every page of `list_comments` for the discussion. A bare GitHub `#123` is not a
  Linear identifier.
- **List issues**: `list_issues` filtered by `team`, `state`, `label`, `assignee` or
  `project`. Follow the `cursor` while `hasNextPage` is true, and say so when a page
  failed.
- **Open issues**: status type `triage`, `backlog`, `unstarted` or `started`, and not
  archived. Done, Canceled and Duplicate are closed.
- **Comment**: `save_comment` on the issue. Edit the description with `patch` so the
  rest stays as it is.
- **Labels**: `addLabels` / `removeLabels` on `save_issue`. Never pass `labels`, which
  replaces the whole set. Don't touch `Migrated`, `enhancement` or `rust`; the sync
  sets them. The triage roles are in [triage-labels.md](triage-labels.md); they are
  labels, separate from the workflow status.
- **Status**: Backlog, Todo, In Progress, In Review, Done, Canceled, Duplicate. Set In
  Progress and `assignee: "me"` as soon as work starts. The linked pull request moves
  it on from there.
- **Close**: comment why. Done work goes to Done. Declined, out-of-scope or `wontfix`
  work goes to Canceled; a duplicate goes to Duplicate with the original linked.
- **Pull requests**: name both the GitHub issue and the Linear issue, as in
  [Linking a pull request](#linking-a-pull-request).

## Linking a pull request

Put two lines under Problem in the pull request body, one for each tracker:

```
Closes #3348
Closes ARAKUN-1541
```

- **Both lines are needed.** The first closes the GitHub issue on merge and works for
  readers without Linear. The second puts the pull request on the Linear issue and moves
  its status. The issue sync does not carry the link over.
- **The keyword goes directly before the identifier.** Linear does not link
  `Closes #3348 (ARAKUN-1541)`, or an identifier in a comment on the pull request.
- **Part of the work**: `Refs #<number>` and `Refs ARAKUN-<n>`. The issue still shows the
  pull request, and the merge leaves it open. In a stack where several pull requests
  share one issue, only the last one says `Closes`.
- **Several issues**: a pair of lines for each. To mention another issue without linking
  it, leave the keyword out.
- **No Linear access**: only the `#<number>` line.

**Finding the other number.** The Linear issue lists its synced GitHub issue. From the
GitHub side, the sync leaves a comment with the identifier:

```sh
gh issue view <number> --json comments --jq '.comments[].body | select(contains("linear-linkback"))'
```

A new Linear issue can take a moment to reach GitHub. Wait for its number; don't open a
second issue.

**Check the link** after you open the pull request. Linear comments on it within a
minute:

```sh
gh pr view <number> --json comments --jq '.comments[].body | select(contains("linear-linkback"))'
```

It should name every Linear issue you meant and no other. If one is missing, fix the
line in the body with `gh pr edit <number> --body-file -`. If it still does not link,
link the pull request from the Linear issue with the Linear tools, and say so to the user.

## Resolving implementation blockers

- **Sub-issue**: `save_issue` with `parentId` set to the parent issue. To list
  children, page through `list_issues` with `parentId` and `includeArchived: true`. A
  mention in the body does not make an issue a child.
- **Blocking**: after both issues exist, `save_issue` with `blockedBy` on the waiting
  issue, then read it back to check the relation.
- **Resolve blockers**: read the issue's incoming `blockedBy` relations and every issue
  named in a `Blocked by:` line. Only a blocker that is Done counts as finished;
  Canceled, open or unreadable blockers keep the issue blocked.

## Epics

Work that needs several pull requests is a Linear **project** in the Arakun team, not
one big issue or a tracking issue. Search the projects first. Otherwise create one with
a short summary, the goal in the description, the person running you as lead, and a
priority. Each part is its own issue in that project, one per pull request, with every
field above; split a part with steps into sub-issues.

## When a skill says "publish to the issue tracker"

Create a Linear issue in the Arakun team, as in **Create an issue** above.

## When a skill says "fetch the issue"

Read it as in **Read an issue** above.

## Wayfinding operations

Used by `/wayfinder`.

- **Map and child tickets**: the map is an issue labelled `wayfinder:map`, in the
  epic's project if there is one. Each child is a sub-issue of the map with a
  `wayfinder:research`, `wayfinder:prototype`, `wayfinder:grilling` or `wayfinder:task`
  label. Ask the user before creating these labels the first time. Add the blockers in
  a second pass, as in **Blocking**.
- **Frontier query**: the map's open, unblocked children with no assignee and no
  unreleased claim, in the map's order, else creation order.
- **Claim**: only the coordinator grants a ticket. Check it is still free, comment
  `Claimed by: <session id>`, then set `assignee: "me"` and In Progress. Read both back
  before the worker starts.
- **Release**: once the worker has stopped, set `assignee: null` and comment
  `Claim released: <session id>`.
- **Resolve**: comment the answer, set the issue to Done, then add the gist and a link
  to the map's Decisions so far.

## Shipping

The pull request closes each issue it resolves in both trackers, as in
[Linking a pull request](#linking-a-pull-request). After the merge and its checks, read
each of those Linear issues and move any that is not Done yet to Done.

## Pull requests as a triage surface

**PRs as a request surface: no.** _(Set to `yes` if this repository treats outside pull
requests as feature requests; `/triage` reads this flag.)_
