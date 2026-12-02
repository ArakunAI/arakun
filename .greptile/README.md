# Greptile settings

Greptile, the review bot, reads this folder. JSON holds no comments, so the
reasons for the settings are here. The fields are in Greptile's
[file reference](https://www.greptile.com/docs/code-review/greptile-config-reference).

- `config.json`: review settings, auto-approval, the instructions and the rules.
- `files.json`: files Greptile reads for context, such as AGENTS.md.

Greptile reads the folder from the pull request's branch, so a change to the rules
applies to the pull request that makes it. `autoApprove` is the exception: it comes
from the base branch, so a pull request can't loosen its own approval. Settings
here win over the dashboard, and the dashboard and this file merge
strictest-wins for `autoApprove`.

The rules come from AGENTS.md and CONTRIBUTING.md; keep them in step. The
Reviewers workflow (`.github/workflows/reviewers.yml`) starts on Greptile's
"Greptile Review" check run and reads `greptile-apps[bot]`'s approval.

## Why these settings

- `strictness` 2 and only `logic` and `syntax` comments: fewer, surer findings.
  Every comment still has to be answered (AGENTS.md).
- `autoReview` with `push`: Greptile reviews every push to a ready pull request.
  The Reviewers workflow waits for that check run, so keep `statusCheck` on.
- Drafts are skipped, to save credits: agents push to a draft while CI runs. Greptile
  reviews once the pull request is marked ready, after the required checks pass
  (`tools/wait-checks.sh`). Comment `@greptileai` to review a draft by hand.
- `autoApprove`: Greptile approves a pull request from the team after a clean 5/5
  review of its latest commit, unless it touches a path in `excludePaths`. Those
  are the parts where a mistake costs the most (security, credentials, stored
  formats, what runs on users' machines), and a person approves them. Merging
  still takes a person with write access. `includeAuthors` must match the TEAM
  list in `reviewers.yml` and `human-approval.yml`; the Reviewers workflow also
  dismisses an approval of a pull request from outside the team, and one given
  while review threads are still open.
- The confidence score section stays on: auto-approval reads its 5/5 score.
