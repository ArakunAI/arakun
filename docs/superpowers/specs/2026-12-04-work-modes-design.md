# Work modes for agents, routed automatically

ARAKUN-971.

## Why

Agents in this repository follow AGENTS.md well on their own, but each one finds the
steps for a kind of task anew, and people have to name a skill to get one. Baseline
runs without the skills showed the gaps: issues opened on GitHub with no Linear
fields while Linear was available, a CI check name guessed instead of read, a
handoff committed with a `wip:` type and `--no-verify`, a failing test committed on
its own, and lint tools run for files that did not change.

## What

- **Modes**, one skill each in `.claude/skills`: `lfg`, `tdd`, `debug`, `plan`,
  `spike`, `explore`, `refactor`, `review`, `pr-feedback`, `ci-red`, `stack`, `deps`,
  `platform`, `docs`, `handoff`, `triage`, plus `anti-slop` and the design skills
  `design-ui`, `design-system` and `design-review`. Each holds the steps specific to
  Arakun and links to AGENTS.md and CONTRIBUTING.md instead of copying them.
- **Router.** A `UserPromptSubmit` hook (`.claude/hooks/route-mode.sh`) matches the
  message against `routes.tsv` and adds one `Route:` line; the first matching route
  wins, and up to two more are named as also relevant. A `SessionStart` hook prints
  the table of modes, for messages no rule matches. `mode: <name>` forces a route and
  `mode: none` turns it off. A message that matches nothing gets nothing.
- **Other agents** read the same table in AGENTS.md "Work modes" and the skills
  through `.agents/skills`, a link to `.claude/skills`.
- **Helpers.** `lfg/checks.sh` prints (or runs) the checks from "Before you commit"
  for the changed paths; `anti-slop/slop-check.sh` lists filler, narrating comments
  and leftovers in the lines a branch adds.
- **Test.** `route-mode.test.sh` checks the routes against sample messages, and that
  every route has a skill, every skill a route, and AGENTS.md names each one.

## Approaches

- **Keyword hook plus a session table** (chosen): cheap, predictable, testable, and
  silent when it has nothing to say.
- **Session table or AGENTS.md alone:** no per-message cost, but agents follow a
  table read at the start less reliably than a line on the message itself.
- **A model call to classify each message:** better recall, but slow, costs on every
  message and is hard to test.

## Not in scope

- A skills plugin or marketplace: #2234 made the pack each person's choice. These are
  plain project skills, and a personal pack still applies for the general practice.
- Merging, in any mode.

## Decisions left to the builder

- Phrases in `routes.tsv` grow as real messages show misses; the test gets a case for
  each.
