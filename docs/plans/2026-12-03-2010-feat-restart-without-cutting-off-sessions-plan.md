---
title: Restart Without Cutting Off Sessions - Plan
type: feat
date: 2026-12-03
topic: restart-without-cutting-off-sessions
artifact_contract: ce-unified-plan/v1
product_contract_source: ce-brainstorm
execution: code
---

# Restart Without Cutting Off Sessions - Plan

## Goal Capsule

- **Objective:** When one session restarts Arakun, other sessions on the machine rarely lose work in progress. When a turn is still cut off, the agent picks up from a clear account of what was running, without having to investigate.
- **Means:** a capped wait inside the app before `arakun restart` quits (KTD1, KTD3), and a resume prompt built from what each session had running (KTD4).
- **Product authority:** the Product Contract below, then the Planning Contract. Keeping agent processes alive across a restart is not active scope.
- **Execution profile:** one pull request, closing Linear ARAKUN-926. Units run in order U1 → U4.
- **Stop conditions:** stop and report if the caller's session cannot be told apart from the others on Linux (KTD2). Stop too if the resume prompt would need data that is not saved in the transcript and cannot be added without a format break.
- **Open blockers:** none.
- **Product Contract preservation:** clarified, no scope change. R6's "says why" lands in the resume prompt of the sessions the restart cut off (KTD3). R8 also covers a session that was between turns with background commands still running (KTD5).

---

## Product Contract

### Summary

`arakun restart` waits, up to a limit, for other sessions' working turns to finish before it quits; `--now` skips the wait.
A turn that is still cut off resumes with a prompt that names what was running when Arakun went down.

### Problem Frame

Several environments (the main checkout and its worktrees) often share one running Arakun, each with its own agent.
An agent that changes the app installs its build and runs `arakun restart`. That quits the app at once, which stops every local agent process and the commands those agents started in the background.
The other sessions come back with one generic prompt, "Arakun restarted while you were working (a new build). Continue where you left off." (`core/src/agent/thread.rs`).
Each agent then spends turns working out which commands died, whether detached ones survived and where their output went. This happens again with every restart from any environment, so one busy afternoon can interrupt the same session several times.

### Key Decisions

- **Wait for idle, and resume more clearly. Agents do not survive restarts.** The two cheap fixes together remove most interruptions and make the remaining ones cheap to recover from. Governs R1–R10. (session-settled: user-directed — chosen over running agents outside the app so they survive restarts: that is a large architectural change; also chosen over either cheap fix alone.)
- **The wait is capped, then the restart goes ahead.** A turn can legitimately run for a long time, for example an agent watching CI. An unlimited wait could block every restart. Governs R3, R4. (session-settled: user-directed — chosen over waiting with no limit and over refusing at once when sessions are working: a cap keeps restarts predictable, and R6–R9 cover what it still cuts off.)
- **Only the CLI restart waits.** A person who clicks Restart in the update dialog or in Settings is choosing to restart now. Governs R5. (session-settled: user-approved — proposed in the scoping summary and confirmed.)

### Actors

- A1. The restarting agent: the session that runs `arakun restart`, usually after installing its own build.
- A2. Other sessions: local agents in any environment that has a turn running when the restart is requested.
- A3. The person: may restart from the app's update dialog or from Settings.

### Requirements

**Waiting before a restart**

- R1. `arakun restart` waits while any other local session is working on a turn, then restarts once none is.
- R2. A session waiting on the person (a permission prompt, a question, a secret) does not count as working, and neither does the session that runs the command.
- R3. The wait has a fixed limit of about 10 minutes. When it runs out, Arakun restarts anyway.
- R4. `arakun restart --now` restarts at once, as `arakun restart` does today.
- R5. Restarting from the update dialog or from Settings does not wait.
- R6. While it waits, `arakun restart` tells its caller which sessions it is waiting on and that it will restart when they finish or the limit runs out. Once it restarts, it says why: they finished, or the limit ran out.
- R7. A turn that starts while the restart is waiting does not extend the wait beyond the limit in R3.

**Resuming a cut-off turn**

- R8. The prompt a cut-off session gets after the restart names the tool calls that were still running when Arakun quit, and the background commands started that had not yet reported back.
- R9. The prompt says that those processes were stopped by the restart unless they were started detached from the agent, and that their results must be checked or the work redone.
- R10. A session whose turn was cut off with nothing running at the time still gets the current short prompt.

### Key Flows

- F1. Restart while others work
  - **Trigger:** A1 runs `arakun restart` while two other sessions have turns running.
  - **Steps:** The command reports that it is waiting on those two sessions (R6). One finishes, then the other. Arakun restarts. Sessions that were idle come back as before.
  - **Covered by:** R1, R2, R6
- F2. Limit runs out
  - **Trigger:** One other session is still working when the wait limit runs out.
  - **Steps:** Arakun restarts anyway (R3). That session resumes with a prompt that lists the tool calls and background commands that were running when Arakun quit (R8, R9).
  - **Covered by:** R3, R8, R9

### Acceptance Examples

- AE1. **Covers R2.** Given another session waiting on a permission prompt and no other turn running, when A1 runs `arakun restart`, Arakun restarts without waiting.
- AE2. **Covers R4.** Given three sessions working, when A1 runs `arakun restart --now`, Arakun restarts at once and all three resume per R8–R10.
- AE3. **Covers R5.** Given sessions working, when the person clicks Restart in the update dialog, Arakun restarts at once.
- AE4. **Covers R8, R9.** Given a session that started a background test run and was cut off before it reported back, when Arakun comes back, the session's resume prompt names that command and says it was stopped unless it ran detached.
- AE5. **Covers R10.** Given a session cut off between tool calls with nothing running, when Arakun comes back, it gets the current short "continue where you left off" prompt.

### Scope Boundaries

- Deferred: running agent processes outside the app so they survive a restart and the app reconnects to them.
- Deferred: an in-app notice while a restart is waiting.
- Not affected: sessions on an Arakun server; the server keeps its own agents running.
- Not changed: an unplanned quit or crash keeps its current behavior; queued prompts still wait for the person.

### Sources

- `src/shell/commands.rs`: the `restart` control command, which quits after 300 ms.
- `src/shell/sessions.rs`: `save_transcripts` marks cut-off turns to resume; `resume_after_restart` reopens them.
- `core/src/agent/thread.rs`: the `RESTARTED` prompt, `read_restored` (which marks running tools as failed) and `is_busy`, which counts `NeedsInput` as busy and so differs from "working" in R2.
- `docs/cli.md`, `docs/updates-and-verification.md`: where `arakun restart` is documented and should gain `--now` and the wait.

---

## Planning Contract

### Key Technical Decisions

- KTD1. **`arakun restart` answers at once and the app does the waiting.** The control socket gives up on a reply after 90 s by default, and an agent's shell command usually times out sooner. A reply that blocks for 10 minutes would be cut off long before the wait ends. The app keeps one pending restart with a deadline fixed when it was first asked for. A second `arakun restart` reports the pending wait and does not move the deadline (R7). `arakun restart --now` restarts at once, also during a wait (R4). Governs R1, R3, R4, R6, R7. (session-settled: user-directed — chosen over waiting with no limit and over refusing at once: long turns must not block restarts, and a cap keeps them predictable.)
- KTD2. **The calling session is found by process ancestry.** The CLI sends its own pid in a new optional `pid` field on `control::Request`, which older clients leave out. The app counts a session as the caller when the CLI process descends from that session's agent process. On Linux this walks parent pids through `/proc/<pid>/stat`, using the parser in `core/src/platform.rs` (`proc_cpu`). On macOS it uses `libc::proc_pidinfo`. A session's agent can be found because `ProcessTree` keeps the agent's pid as its process group. When no session matches, the caller is a person in a terminal and nothing is excluded. Session ids are not passed in the environment because an agent's session id only exists after its process has started. Governs R2.
- KTD3. **"Working" means a turn is running and the session is not waiting on the person.** A session counts as working when its status is `Working`, or when `Thread::left_work_running()` holds (held work or running subagents, which the agent comes back to by itself). Background commands alone don't count: a session that left a dev server or watcher running would otherwise hold every restart for the full 10 minutes. KTD5's resume prompt covers those commands instead. Sessions on a server (`env.remote`) are skipped; the server keeps its own agents running. The app checks every second until no session is working or the deadline passes. It then restarts through the existing path (`restarting = true`, `cx.quit()`), and records whether the deadline ran out so the resume prompt can say so (R6). Governs R1, R2, R3, R6.
- KTD4. **The resume prompt is built when the transcript is saved.** `save_transcripts` already runs before quitting, while the live state still exists. For each session it resumes, it now collects what was cut off: tool calls still `Pending` or `InProgress`, and the tool calls behind background tasks that `Tasks` still counts as running (`Tasks::work` maps task id to tool call id). For each, it keeps the tool's title and, for an execute call, its command from `raw_input`. These lines go into a new `Transcript::cut_off: Vec<String>` field, which is skipped when empty so older transcripts still read. `Thread::restored` puts together the `RESTARTED` prompt, the list and the restart reason. An empty list gives today's short prompt (R10). Governs R8, R9, R10.
- KTD5. **A session between turns that still has background commands running also resumes.** The restart stops those commands too. Without a prompt, the agent would never hear that they died, because their end normally wakes the agent. When restarting and `keeps_agent()` holds, `save_transcripts` sets both `interrupted` and `resume` and adds the session to the resume list. All three are needed: `Thread::restored` queues the prompt only when `interrupted && resume`, `read_restored` marks cut-off tools failed only when `interrupted`, and `resume_after_restart` reopens only listed sessions. Governs R8.
- KTD6. **The update dialog and Settings restart keep their current path.** `SettingsEvent::RestartToUpdate` and the update dialog set `restarting` and quit directly; neither goes through the control command. Governs R5. (session-settled: user-approved — chosen over making every restart wait: a person who clicks Restart is choosing to restart now.)

### Assumptions

- Claude Code's Bash tool runs commands as descendants of the agent process, so a CLI started from an agent's shell descends from that session's agent pid. A command started with `setsid`/`nohup … &` and then reparented to init would not match. Such a caller restarts without being excluded, so it waits for its own session too, up to the limit.
- The wait limit is a constant of 10 minutes (`RESTART_WAIT`), not a setting.

### High-Level Technical Design

```text
arakun restart [--now]  --(Request{cmd:"restart", args, pid})-->  Shell::restart_command
   --now, or nothing working  -> restarting=true; quit after 300 ms (today's path)
   otherwise                  -> PendingRestart{deadline, caller}; reply "waiting on: A, B …"
                                 every 1 s: none working  -> quit (reason: finished)
                                            past deadline -> quit (reason: limit)
quit -> save_transcripts: per session with keeps_agent(): resume=true, cut_off=[…], reason
start -> resume_after_restart -> Thread::restored: queue RESTARTED + reason + cut_off lines
```

*Directional sketch, not an implementation spec.*

---

## Implementation Units

### U1. Find the calling session by process ancestry

- **Goal:** the app can tell which local session, if any, ran an `arakun` command.
- **Requirements:** R2.
- **Dependencies:** none.
- **Files:** `core/src/platform.rs`, `core/src/agent/rpc.rs`, `core/src/agent/thread.rs`, `src/control.rs`.
- **Approach:** Add `ProcessTree::holds(pid) -> bool`, which walks the parent chain from `pid` up to 1 and looks for the tree's group pid. Linux reads `/proc/<pid>/stat` with the existing `proc_cpu::parse`; macOS uses `proc_pidinfo(PROC_PIDTBSDINFO)`; other platforms return false. Cap the walk at about 64 steps so a cycle cannot hang it. Expose it as `Connection::holds(pid)` and `Thread::runs_process(pid)`. Add `#[serde(default)] pub pid: Option<u32>` to `control::Request` and set it to `std::process::id()` in the CLI's `request` helper.
- **Test scenarios:**
  - A parent chain read from fixture stat lines finds an ancestor and misses an unrelated pid. Factor the walk over a `parent_of` closure so it can be tested without real processes.
  - A cycle in the parent chain ends the walk with false.
  - On Linux, a real child spawned with `ProcessTree::prepare` holds the test process's own child pid, and does not hold pid 1.
  - A `Request` without `pid` deserializes with `None`.
- **Verification:** `cargo test --locked --no-default-features --features extras -p arakun-core platform` and `cargo test … control`.

### U2. Wait for working sessions before restarting

- **Goal:** `arakun restart` waits, up to the limit, for other sessions that are working; `--now` skips the wait.
- **Requirements:** R1, R2, R3, R4, R6, R7.
- **Dependencies:** U1.
- **Files:** `src/control.rs`, `src/shell/commands.rs`, `src/shell.rs` (a `pending_restart` field), `src/shell/sessions.rs`, `core/src/cli.rs`, `docs/cli.md`, `docs/updates-and-verification.md`.
- **Approach:** The CLI accepts `restart` and `restart --now`; any other argument is a usage error. In the app, put the decision in a pure function: given the working sessions (excluding the caller) and whether a restart is already pending, return restart now, start waiting, or still waiting. `Shell` gets a `pending_restart: Option<PendingRestart>` holding the deadline, a 1 s polling task, and the reason recorded when it fires. The reply names the sessions by title and environment and says the restart follows when they finish or after 10 minutes. On firing, it sets `restarting` and calls `cx.quit()` as today. CLI replies carry `// l10n: CLI reply` comments, as their neighbours do. Update the `restart` help entry in `core/src/cli.rs` and regenerate `docs/cli.md` with `ARAKUN_BLESS=1`. Add a sentence on the wait and `--now` to `docs/updates-and-verification.md`.
- **Test scenarios:**
  - **Covers AE1.** A session in `NeedsInput` with nothing else working: restart now.
  - **Covers AE2.** `--now` with three working sessions: restart now.
  - The caller's own working session is excluded, so a lone caller restarts now.
  - A session between turns with only a background command running does not count, so the restart happens now.
  - Two working sessions: start waiting, and the reply names both.
  - A second request while waiting keeps the first deadline (R7); `--now` while waiting restarts now.
  - Past the deadline with a session still working: restart, with reason "limit".
  - CLI parsing: `restart --now` is accepted, `restart --later` is a usage error, and `restart --help` exits 0 (extend the existing help test).
  - `the_docs_list_every_command` passes after the bless.
- **Verification:** `cargo test --locked --no-default-features --features extras control` and the shell tests for the new decision function.

### U3. Tell a resumed session what the restart cut off

- **Goal:** a session cut off by a restart resumes knowing which tool calls and background commands were stopped, and why the restart happened.
- **Requirements:** R6, R8, R9, R10.
- **Dependencies:** U2 (for the reason).
- **Files:** `core/src/agent/thread.rs`, `core/src/agent/tasks.rs`, `src/shell/sessions.rs`.
- **Approach:** Add `Tasks::calls() -> impl Iterator<Item = &str>` for the tool call ids behind running background work. Add `Thread::cut_off() -> Vec<String>`, with one line per cut-off item: the title, plus the command for execute calls, trimmed to one line of about 200 characters. Add `Transcript::cut_off` and `Transcript::restart_reason: Option<String>`, both with `serde(default, skip_serializing_if)`. In `save_transcripts`, when `restarting`, set `interrupted` and `resume` for sessions with `keeps_agent()`, list them for resume (KTD5), and fill both fields. In `Thread::restored`, compose the prompt: `RESTARTED`, then the reason when it was the limit or `--now`, then the list and the note from R9 when the list is not empty. The prompt texts stay English constants with `// l10n: a prompt to the agent.`, like `RESTARTED`.
- **Test scenarios:**
  - **Covers AE4.** A transcript with a background task's tool call and one in-progress call resumes with a prompt naming both and saying they were stopped unless started detached.
  - **Covers AE5.** A cut-off transcript with an empty `cut_off` resumes with exactly `RESTARTED`.
  - A transcript written before this change (no new fields) reads and resumes as before.
  - A session between turns with one running background task is saved with `interrupted` and `resume`, and resumes with a prompt naming that command.
  - `Tasks::calls` lists running work and drops ended tasks.
  - `read_restored` still marks the cut-off tool calls failed.
- **Verification:** `cargo test --locked --no-default-features --features extras -p arakun-core agent::thread` and `agent::tasks`.

### U4. Check it end to end in a dev Arakun

- **Goal:** the wait and the resume prompt work in a running app.
- **Requirements:** R1, R6, R8.
- **Dependencies:** U1–U3.
- **Files:** none.
- **Approach:** Build and run a separate Arakun with its own `ARAKUN_STATE` (see `docs/headless.md` / `arakun dev`), never the user's running one. Start a session running `sleep 60`, run `arakun restart` from a second terminal, and check the reply and that the restart follows when the sleep ends. Repeat with `--now` and check the resumed prompt.
- **Test scenarios:** manual, as above. If a separate instance cannot be started in this environment, record that in the PR instead.
- **Verification:** what the reply printed and the resumed prompt, quoted in the PR.

---

## Verification Contract

- `tools/rustfmt.sh --check`
- `cargo clippy --locked --all-targets --no-default-features --features extras -- -D warnings`
- `cargo test --locked --no-default-features --features extras control`
- `cargo test --locked --no-default-features --features extras -p arakun-core agent::thread agent::tasks platform`
- `ARAKUN_BLESS=1 cargo test --locked --no-default-features --features extras control::tests::the_docs_list_every_command`, then the same test without `ARAKUN_BLESS`
- `words_lint`, `l10n_lint` pass (they run in the test suite).

## Definition of Done

- R1–R10 hold, and every unit's test scenarios are in `#[cfg(test)] mod tests` at the bottom of the files they test.
- `docs/cli.md` and `docs/updates-and-verification.md` describe the wait and `--now`.
- The checks in the Verification Contract pass locally; the rest is left to CI on the draft.
- No experimental or abandoned code remains in the diff.
