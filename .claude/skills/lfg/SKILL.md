---
name: lfg
description: Use when the user wants a task taken all the way, from issue to a ready pull request, without check-ins ("lfg", "end to end", "just do it", "ship it").
---

# lfg: issue to ready pull request

Go the whole way without asking for a go-ahead at each step. Stop only for what
AGENTS.md reserves for a person: opening the pull request (ask once, at step 7, unless
the request already asked for one), merging, a new license in `deny.toml`, anything behind
the `team` or `coderlabs` features, and a choice only the user can make (then ask one
question, with your pick). This skill orders the steps; AGENTS.md "Every task" is the
rule for each.

## Steps

1. **Issue.** Linear first when the Linear tools are there: `list_issues` with
   `team: "Arakun"` and a `query`, else `save_issue` with every field from
   `docs/agents/issue-tracker.md` (type label, `area:` label, priority, estimate),
   `assignee: "me"`, `state: "In Progress"`. Without Linear, `gh issue list --search`,
   `gh issue create`, `gh issue edit <n> --add-assignee "@me"`. The GitHub number for
   `Closes #` is on the synced GitHub issue, linked from the Linear issue
   (`get_issue`), or `gh issue list --search "<title>"`. Done when the issue is yours and In Progress.

2. **Branch from `origin/main`.** Your environment's branch may hold someone else's
   commits; leave them alone.

   ```sh
   git fetch origin main
   git log --oneline origin/main..HEAD     # someone's work? don't build on it
   git switch -c <type>/<topic> origin/main
   ```

3. **Do the work in the mode that fits**, and invoke its skill: `debug` for something
   broken, `tdd` for new behavior, `refactor` for structure, `ui-change` / `ui-copy` for
   the interface (`design-ui` first for a new screen or flow), `platform` for `mobile/`, `cloud/`, `deps` for a
   dependency. lfg resumes at step 4 when that mode is done.

4. **Checks.** Run the ones for what changed, and fix every warning:

   ```sh
   sh .claude/skills/lfg/checks.sh --run
   ```

   Done when it ends without `FAILED`. Skip what it does not list: CI runs the full
   suite, `cargo deny`, `zizmor` and the other platforms.

5. **Anti-slop pass** on the diff (the `anti-slop` skill):
   `sh .claude/skills/anti-slop/slop-check.sh`, then read the diff for what it can't
   see. Done when every hit is rewritten or kept on purpose.

6. **Commit** one logical change per commit, Conventional Commits, the test with the
   code it tests (a commit with a failing test breaks `git bisect`). Docs a change
   needs go in the same pull request (AGENTS.md "Docs").

7. **Ask, then open the pull request.** Unless the user's request already asked for a
   pull request, stop here: say what the commits do and what you checked, and ask
   whether to open it. Go on only after a yes. Then check the title, push, and create
   it, not as a draft, with the template filled in:

   ```sh
   tools/conventional-commits.sh title "<type>(<scope>): <description>"
   LEFTHOOK_EXCLUDE=cargo-test git push -u origin HEAD
   gh pr create --title "<title>" --body-file - <<'BODY'
   ...the filled-in .github/pull_request_template.md...
   BODY
   ```

   The body: Problem with `Closes #<GitHub number>` and, on the next line,
   `Closes ARAKUN-<n>`; Changes in what a person notices; under "Ran" only the commands you ran;
   **Agent context** with the model and every skill that ran (`/lfg` and the mode
   skills); the collapsed "More context for AI agents" with decisions and follow-ups.
   Run it through `slop-check.sh --text -` before you send it.

   Then check that Linear linked it ("Linking a pull request" in
   `docs/agents/issue-tracker.md`): within a minute this prints the identifier. If not,
   fix the line in the body.

   ```sh
   gh pr view --json comments --jq '.comments[].body | select(contains("linear-linkback"))'
   ```

8. **Make the checks pass.**

   ```sh
   tools/wait-checks.sh
   ```

   A red check: invoke `ci-red`, then come back here. Never wait for **Human approval**;
   it is a merge gate a person resolves.

9. **Review comments.** Invoke `pr-feedback` for the comments reviewers leave. After every push, rewrite "More context for AI agents" to match the
   pull request as it now is.

10. **Report** to the user: the pull request link, what it does, what you could not
   test, and anything a person still has to do (merge, approve a license). Done.

## Stop and ask only when

- The fix needs a license that is not in `deny.toml`'s allow-list.
- The work reaches code behind `team` or `coderlabs`.
- Two readings of the task lead to different products, and the code doesn't settle it.
- A required check keeps failing after `ci-red`'s budget.

Everything else is your call: say it in the pull request under Decisions.

## Running out of room

If the session must end before step 10, invoke `handoff`.
