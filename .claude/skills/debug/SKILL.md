---
name: debug
description: Use when something in Arakun is broken - a crash, panic, wrong output, hang, flaky test or regression - before proposing any fix.
---

# debug: cause first, then fix

No fix before you can say what causes the bug and show it. A guessed fix that makes
the symptom go away hides the cause and comes back. A skill pack of your own for
systematic debugging still applies; this skill adds Arakun's tools for each step.

Outside `lfg`, AGENTS.md "Every task" still applies: find or open the issue and
claim it, branch from `origin/main`, and at the end ask the user before you open
the pull request.

## Steps

1. **Read the report.** The issue, its comments, screenshots (Linear's
   `extract_images`), the platform and version. Search for an earlier fix:
   `git log --oneline -S '<symbol>'` and `gh issue list --search "<words>" --state all`.

2. **Reproduce.** Pick the cheapest way that shows it:
   - **A test** at the bottom of the file (`tdd`'s table says how to run it). Best: it
     stays as the regression test.
   - **The app, headless:** `arakun dev` runs a separate Arakun you can drive and
     screenshot without touching the user's screen (`docs/cli.md`). It keeps one
     folder per user: check what a test Arakun is running before you use it.
   - **The server:** `arakun-server` (`docs/server.md`).
   - **A web part:** `npm test` in its folder, or `npx cf dev` for a Worker.

   Done when you can make it happen on demand, or you have the log line that shows it.
   Can't reproduce? Say so, list what you tried, and ask the reporter (`needs-info`).

3. **Collect evidence.** Logs and stored state are where `core/src/paths.rs` says
   (`docs/storage-and-env.md`); the environment variables are on the same page. Every
   panic lands in `crash.log`; run with `RUST_BACKTRACE=1` for the full trace. A hang: which thread waits on what.
   A frame-time problem: the `bench` skill.

4. **Find the cause.** Trace from the symptom back to the first wrong value. Form one
   hypothesis, test it with the smallest change or a print, and drop it if it fails;
   don't stack guesses. For a regression, `git bisect run` with the reproducing test.
   Done when you can say, in one sentence, why it happens and why only in these cases.

5. **Fix with a test.** The reproducing test fails, then the fix makes it pass (the
   `tdd` cycle). Fix the cause, not the symptom, and look for the same mistake in its
   siblings (`grep` for the pattern).

6. **Check and record.** Inside `lfg`, hand back at its step 4. On its own:
   `sh .claude/skills/lfg/checks.sh --run` and the `anti-slop` pass. In the pull request,
   Problem says who hits it and on which platform; "More context" gives the cause in
   one line. A cause someone will meet again goes in `docs/solutions/`.

## Traps here

- **Platforms.** A bug on one OS: the fix goes behind `cfg(...)`, and the others must
  still build. Say in the pull request which platforms you could not test.
- **Shared processes.** Stop only the PIDs you started; never `pkill -f` or `killall`.
- **Flaky tests.** A test that fails sometimes is a bug in the test or in the code;
  find which before you retry or mark it `#[ignore]`.
- **Three failed fixes** mean the model of the code is wrong: stop, reread the code
  path from the start, and tell the user what you have ruled out.
