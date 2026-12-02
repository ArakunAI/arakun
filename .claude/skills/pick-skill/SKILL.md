---
name: pick-skill
description: Route a task to the matching SuperMatt skill or flow via ask-supermatt at task start or phase boundaries (idea, plan, build, QA, review, ship).
---

# Pick a skill

SuperMatt's router, `ask-supermatt`, maps a situation to the skill or flow that fits.
Only a person can type it, so read it through the script here.

## Steps

1. **Read the router** at the version pinned in `.claude/settings.json`:

   ```sh
   .claude/skills/pick-skill/router.sh
   ```

   It prints the router, then which skills you may run and which only the user may.
   Done when you have its whole output.

2. **Route**: name the flow the task is on and the step it is at, then the one skill
   for that step. Check the Arakun skills below first; where one does the same job,
   it wins.

3. **Act** on the route:
   - A skill you may run: call the Skill tool with `supermatt:<name>`, the prefixed
     form. The bare `code-review`, `tdd` and the like are other copies.
   - A user-only skill: give the user the exact `/supermatt:<name> <arguments>` line
     and one sentence on why it fits, then go on with what you can do without it.
   - No skill fits: say so in one line and carry on.

## Arakun skills win

| Job | Use | Instead of |
| --- | --- | --- |
| Commit, open the draft, wait for checks, mark ready | `ship-pr` | `supermatt:ship-pr`, `babysit-pr`, `commit` |
| A red check on a pull request | `triage-ci` | `supermatt:recover-ci` |
| Pull requests that build on each other | `stack-pr` | — |
| A version bump | `release-notes` | — |
| The interface, or the words in it | `ui-change`, `ui-copy` | — |

Our skills never merge. Where a SuperMatt step merges, stop at a ready pull request:
merging is a person's job (AGENTS.md).
