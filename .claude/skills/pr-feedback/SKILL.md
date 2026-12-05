---
name: pr-feedback
description: Use when a pull request has review comments to answer - Greptile's or a person's - or the user asks to address feedback or resolve threads.
---

# pr-feedback: answer every comment

Every comment gets an answer: a pushed fix, or a reply with the reason you won't.
**Resolve only the threads a pushed commit fixed.** A declined one stays open, with
your reason, for the reviewer (AGENTS.md "Never").

## Steps

1. **Fetch the open threads** with their ids, paths and lines:

   ```sh
   gh api graphql -F n=<number> -f query='
     query($n: Int!) { repository(owner: "ArakunAI", name: "arakun") {
       pullRequest(number: $n) { reviewThreads(first: 100) { nodes {
         id isResolved path line
         comments(first: 20) { nodes { author { login } body url } } } } } } }' \
     --jq '.data.repository.pullRequest.reviewThreads.nodes[] | select(.isResolved | not)'
   ```

   Also read the review summaries (`gh pr view <number> --comments`): Greptile puts a
   confidence score and the P0–P2 labels there.

2. **Judge each comment** on the code, not on who wrote it. Read the lines and what
   calls them. Real problem → fix. Wrong, or out of scope → decline with a reason a
   reviewer can check ("`size` is never 0 here: `new` rejects it at line 40"). Out of
   scope but real → decline and open an issue for it, linked in the reply. If the user
   told you a comment is wrong, check it anyway; if Greptile is right, tell them before
   you decline.

3. **Fix**, one commit per comment or per related group, and run
   `sh .claude/skills/lfg/checks.sh --run` and `sh .claude/skills/anti-slop/slop-check.sh`.
   Replies are short and specific too. Push:
   `LEFTHOOK_EXCLUDE=cargo-test git push`.

4. **Right after the push**, resolve the fixed threads and reply on the declined ones:

   ```sh
   gh api graphql -f id=<thread id> -f query='
     mutation($id: ID!) { resolveReviewThread(input: { threadId: $id }) { thread { isResolved } } }'
   gh api repos/ArakunAI/arakun/pulls/<number>/comments/<comment id>/replies -f body='<reason>'
   ```

   The comment id is the number at the end of the comment's `url` (`#discussion_r<id>`).

5. **Update the description**: rewrite "More context for AI agents" to describe the pull
   request as it now is (replace bullets; never append a log).

6. **Greptile re-reviews each push** of a ready pull request; to ask for one, comment
   `@greptileai`. Repeat from step 1 for its new comments. Done when every thread is
   resolved by a fix or answered with a reason, and the required checks pass.

## Notes

- The Reviewers workflow asks people only once every Greptile comment is answered or
  resolved, so an unanswered one stalls the pull request.
- A 👍 or 👎 on a Greptile comment teaches it; use them on comments that were notably
  useful or wrong.
- Its review rules are in `.greptile/`. A comment that keeps coming back and is wrong
  for this repository may need a rule there: suggest it, don't change it on your own.
