---
name: handoff
description: Use when stopping before a task is done - end of day, out of context, blocked, or passing it to someone else - so the next person or agent can pick it up.
---

# handoff: leave it ready to pick up

Whoever comes next reads the issue, the branch and the pull request if there is one. Put everything
they need there, not in this chat. With no issue yet, open one first (AGENTS.md
"Every task"): it is where the handoff lives.

## Steps

1. **Save the work** as a commit, never a stash (the stash is shared with other
   environments). Use a valid Conventional Commits type so the Git hooks accept it,
   and don't skip them with `--no-verify`:

   Look at `git status` first, and add only the work: no scratch files, logs or
   anything with a secret in it.

   ```sh
   git add <the files>
   git commit -m "chore(<scope>): wip, <what state it is in>"
   LEFTHOOK_EXCLUDE=cargo-test git push -u origin HEAD
   ```

   Commits inside a pull request don't reach `main` (it is squashed), so a WIP commit
   is fine. If the hooks fail on half-done code, say which in the comment below.

2. **No new pull request.** Don't open one to give the branch a home: the pushed
   branch and the issue comment are enough. If the user asks for one anyway, use
   `Refs #<n>` and `Refs ARAKUN-<n>` (not `Closes`, since it is not done) and say in the
   body what is left.

3. **Comment on the issue** (Linear `save_comment`, or `gh issue comment`):

   ```markdown
   Stopped at: <the last thing that works, and the commit>
   Left: <the remaining steps, in order>
   Open questions: <what needs a decision, and from whom>
   Gotchas: <what cost time: a flaky test, a misleading name, a dead end ruled out>
   Branch: <branch> (pull request #<number>, if there is one)
   ```

4. **Release the issue**: unassign yourself and move it back to Todo. In Linear:
   `assignee: null`, `state: "Todo"`. With GitHub only, unassign
   (`gh issue edit <n> --remove-assignee "@me"`); the sync moves the Linear status.

5. **Clean up** what you started: stop the processes you started by their PID (never
   `pkill -f` or `killall`), and remove a temporary worktree you added.

6. **Tell the user** in two or three lines: where it stopped and the link to the issue.

Done when someone who has never seen this chat can continue from the issue alone.
