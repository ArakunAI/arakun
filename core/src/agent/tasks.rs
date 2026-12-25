//! The work an agent keeps running after its turn, as Claude's adapter reports
//! it when the client takes JetBrains AIR `asyncTasks`: commands sent to the
//! background, monitors and workflows, and the turns Claude takes with no prompt
//! open, for example once a background task finished.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long an agent that says nothing of the turns it takes by itself may be
/// quiet before its turn counts as over. Long enough for a slow reply.
pub(super) const QUIET: Duration = Duration::from_secs(30);

/// What a task update changed for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Nothing,
    /// The agent started a turn of its own.
    TurnStarted,
    /// The turn the agent started by itself ended.
    TurnEnded,
    /// A background task started or ended.
    Work,
    /// The agent said what woke it for the turn it takes by itself.
    Cause,
}

/// A background task that runs.
struct Work {
    /// The tool call that started it, if any.
    call: Option<String>,
    /// What the agent calls it: "npm test", a workflow's name.
    name: String,
    /// Unix seconds.
    started: u64,
    /// A command or monitor left in the background, such as a dev server,
    /// which may run for as long as the session does.
    open_ended: bool,
}

/// The running tasks of one session.
#[derive(Default)]
pub(super) struct Tasks {
    /// Running tasks by id.
    work: HashMap<String, Work>,
    /// The task that stands for the turn the agent takes by itself.
    turn: Option<String>,
    /// What woke the agent for that turn, as it says it.
    cause: Option<String>,
    /// Tasks that ended: a late update must not bring one back.
    ended: HashSet<String>,
    /// When the last background task ended. The agent's turn about it comes
    /// a moment later, and the agent must still be there to take it.
    last_end: Option<Instant>,
    /// The agent set itself a wake-up, which ends with its process.
    alarm: bool,
}

impl Tasks {
    /// Notes a tool call that sets a wake-up: `/loop` and scheduled prompts.
    pub(super) fn note_tool(&mut self, u: &Value) {
        let name = u["_meta"]["claudeCode"]["toolName"].as_str();
        self.alarm |= matches!(name, Some("ScheduleWakeup" | "CronCreate"));
    }

    /// Whether the agent may wake by itself at a time it set. Nothing says when
    /// the last wake-up is over, so it holds until the process ends.
    pub(super) fn alarm(&self) -> bool {
        self.alarm
    }

    /// Applies an `async_task_spawned` or `async_task_state_update`.
    pub(super) fn update(&mut self, u: &Value) -> Change {
        let Some(id) = u["asyncTaskId"].as_str().filter(|id| !id.is_empty()) else {
            return Change::Nothing;
        };
        if self.ended.contains(id) {
            return Change::Nothing;
        }
        match u["sessionUpdate"].as_str() {
            Some("async_task_spawned") if u["taskType"].as_str() == Some("turn") => {
                if self.turn.is_some() {
                    return Change::Nothing;
                }
                self.turn = Some(id.to_string());
                self.cause = cause_of(&u["description"]);
                Change::TurnStarted
            }
            // The agent names what woke it once it knows, for a turn already open.
            Some("async_task_progress") if self.turn.as_deref() == Some(id) => {
                match cause_of(&u["description"]) {
                    Some(cause) if self.cause.as_ref() != Some(&cause) => {
                        self.cause = Some(cause);
                        Change::Cause
                    }
                    _ => Change::Nothing,
                }
            }
            Some("async_task_spawned") => {
                if self.work.contains_key(id) {
                    return Change::Nothing;
                }
                let text = |k: &str| u[k].as_str().map(str::trim).filter(|t| !t.is_empty());
                let work = Work {
                    call: u["toolCallId"].as_str().map(str::to_string),
                    name: text("name").or(text("description")).unwrap_or("").into(),
                    started: super::rpc::unix_now(),
                    open_ended: open_ended(u["taskType"].as_str()),
                };
                self.work.insert(id.to_string(), work);
                Change::Work
            }
            Some("async_task_state_update") if ends(u["state"].as_str()) => {
                self.ended.insert(id.to_string());
                if self.turn.as_deref() == Some(id) {
                    self.turn = None;
                    self.cause = None;
                    return Change::TurnEnded;
                }
                match self.work.remove(id) {
                    Some(_) => {
                        if self.work.is_empty() {
                            self.last_end = Some(Instant::now());
                        }
                        Change::Work
                    }
                    None => Change::Nothing,
                }
            }
            _ => Change::Nothing,
        }
    }

    /// How many background tasks run.
    pub(super) fn running(&self) -> usize {
        self.work.len()
    }

    /// The background tasks that run, oldest first: each one's name, when it
    /// started (Unix seconds), and whether it may run without end.
    pub(super) fn running_work(&self) -> Vec<(String, u64, bool)> {
        let mut work: Vec<(String, u64, bool)> = self
            .work
            .values()
            .map(|w| (w.name.clone(), w.started, w.open_ended))
            .collect();
        work.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        work
    }

    /// The last background task ended less than [`QUIET`] before `now`, so
    /// the turn the agent may take about it has not come yet.
    pub(super) fn lingering(&self, now: Instant) -> bool {
        self.work.is_empty()
            && self
                .last_end
                .is_some_and(|at| now.duration_since(at) < QUIET)
    }

    /// What woke the agent for the turn it takes by itself, when it said.
    pub(super) fn turn_cause(&self) -> Option<&str> {
        self.cause.as_deref()
    }

    /// The agent says when the turn it took by itself ends.
    pub(super) fn owns_turn(&self) -> bool {
        self.turn.is_some()
    }

    /// Whether the tool call `id` started a background task that still runs:
    /// its card stays open while the task does, which is not a turn at work.
    pub(super) fn is_background_call(&self, id: &str) -> bool {
        self.work.values().any(|w| w.call.as_deref() == Some(id))
    }

    /// The agent went away, and its tasks with it.
    pub(super) fn clear(&mut self) {
        self.work.clear();
        self.turn = None;
        self.cause = None;
        self.last_end = None;
        self.alarm = false;
    }
}

/// What woke the agent, from its turn task's description: the summary of the
/// task that ended, or a wakeup. Claude's adapter 0.118.1 says
/// [`NO_CAUSE`] when it knows nothing (`dist/async-tasks.js:359`).
fn cause_of(description: &Value) -> Option<String> {
    let text = description.as_str()?.trim();
    let text = text.strip_suffix('.').unwrap_or(text).trim();
    (!text.is_empty() && text != NO_CAUSE.trim_end_matches('.')).then(|| text.to_string())
}

/// The description Claude's adapter gives a turn when nothing names its cause.
// l10n: the adapter's own words, matched, never shown.
const NO_CAUSE: &str = "Claude Code started a turn without a prompt.";

/// Whether a task of `kind` may run without end: a command sent to the
/// background (a dev server) or a monitor. Claude's adapter 0.118.1 names
/// them `shell` and `monitor` (`dist/async-tasks.js:922`); the raw kinds
/// come from older ones.
fn open_ended(kind: Option<&str>) -> bool {
    matches!(
        kind,
        Some("shell" | "monitor" | "local_bash" | "local_monitor" | "mcp")
    )
}

fn ends(state: Option<&str>) -> bool {
    matches!(state, Some("completed" | "failed" | "stopped"))
}

/// Whether output of `kind` that came with no prompt running means the agent
/// took a turn by itself. Updates to calls already shown don't: a command sent
/// to the background reports its end on its call well after the turn.
pub(super) fn starts_turn(kind: &str) -> bool {
    matches!(
        kind,
        "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "plan"
    )
}

/// Where the session stands when output comes, for [`wakes`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Rest {
    /// A prompt of ours runs and the agent works on it (not held).
    pub prompted: bool,
    /// The agent already works on a turn of its own.
    pub auto_turn: bool,
    /// A stop is on its way.
    pub cancelling: bool,
    /// The status is idle, failed or waiting on the person, not working.
    pub resting: bool,
}

/// Whether output now means the agent took a turn by itself.
pub(super) fn wakes(r: Rest) -> bool {
    r.resting && !r.prompted && !r.auto_turn && !r.cancelling
}

/// Whether a turn the agent took by itself is over for being quiet: nothing
/// came for [`QUIET`], no call runs, and the agent does not report the turn's
/// end itself.
pub(super) fn quiet_over(
    quiet_for: Option<Duration>,
    calls_running: bool,
    owns_turn: bool,
) -> bool {
    quiet_for.is_none_or(|q| q >= QUIET) && !calls_running && !owns_turn
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spawned(id: &str, kind: &str) -> Value {
        json!({"sessionUpdate": "async_task_spawned", "asyncTaskId": id,
               "name": id, "taskType": kind, "toolCallId": format!("call-{id}")})
    }

    fn state(id: &str, state: &str) -> Value {
        json!({"sessionUpdate": "async_task_state_update", "asyncTaskId": id, "state": state})
    }

    #[test]
    fn a_turn_task_starts_and_ends_the_agents_own_turn() {
        let mut t = Tasks::default();
        assert_eq!(t.update(&spawned("turn-1", "turn")), Change::TurnStarted);
        assert!(t.owns_turn());
        assert_eq!(t.running(), 0, "a turn is not background work");
        assert_eq!(t.update(&state("turn-1", "running")), Change::Nothing);
        assert_eq!(t.update(&state("turn-1", "completed")), Change::TurnEnded);
        assert!(!t.owns_turn());
        // A late update of the ended turn starts nothing.
        assert_eq!(t.update(&spawned("turn-1", "turn")), Change::Nothing);
    }

    #[test]
    fn a_background_command_runs_until_its_task_ends() {
        let mut t = Tasks::default();
        assert_eq!(t.update(&spawned("b1", "local_bash")), Change::Work);
        assert_eq!(t.update(&spawned("b1", "local_bash")), Change::Nothing);
        assert_eq!(t.update(&spawned("m1", "monitor")), Change::Work);
        assert_eq!(t.running(), 2);
        assert!(t.is_background_call("call-b1"));
        assert_eq!(t.update(&state("b1", "paused")), Change::Nothing);
        assert_eq!(t.running(), 2, "a paused task still runs");
        assert_eq!(t.update(&state("b1", "completed")), Change::Work);
        assert_eq!(t.update(&state("m1", "stopped")), Change::Work);
        assert_eq!(t.running(), 0);
        assert!(!t.is_background_call("call-b1"));
        assert_eq!(t.update(&state("b1", "failed")), Change::Nothing);
    }

    #[test]
    fn a_turn_task_says_what_woke_the_agent() {
        let mut t = Tasks::default();
        let mut turn = spawned("turn-1", "turn");
        turn["description"] = json!("Agent \"cuota\" completed.");
        assert_eq!(t.update(&turn), Change::TurnStarted);
        assert_eq!(t.turn_cause(), Some("Agent \"cuota\" completed"));
        let progress = |d: &str| json!({"sessionUpdate": "async_task_progress", "asyncTaskId": "turn-1", "description": d});
        assert_eq!(
            t.update(&progress("A scheduled wakeup fired.")),
            Change::Cause
        );
        assert_eq!(t.turn_cause(), Some("A scheduled wakeup fired"));
        assert_eq!(
            t.update(&progress("A scheduled wakeup fired.")),
            Change::Nothing
        );
        t.update(&state("turn-1", "completed"));
        assert_eq!(t.turn_cause(), None);
        // Nothing named: the adapter's stand-in is no cause.
        let mut bare = spawned("turn-2", "turn");
        bare["description"] = json!(NO_CAUSE);
        t.update(&bare);
        assert_eq!(t.turn_cause(), None);
    }

    #[test]
    fn a_running_task_keeps_its_name_until_it_ends() {
        let mut t = Tasks::default();
        t.update(&spawned("b1", "local_bash"));
        let mut workflow = spawned("w1", "workflow");
        workflow["name"] = json!("");
        workflow["description"] = json!("Review the diff");
        t.update(&workflow);
        let names: Vec<String> = t.running_work().into_iter().map(|w| w.0).collect();
        assert_eq!(names, ["Review the diff", "b1"]);
        let open: Vec<bool> = t.running_work().into_iter().map(|w| w.2).collect();
        assert_eq!(open, [false, true], "a background command may never end");
        t.update(&state("b1", "completed"));
        let names: Vec<String> = t.running_work().into_iter().map(|w| w.0).collect();
        assert_eq!(names, ["Review the diff"]);
        let started = t.running_work()[0].1;
        assert!(crate::agent::rpc::unix_now().abs_diff(started) < 5);
    }

    #[test]
    fn the_agent_stays_a_while_after_its_last_background_task_ends() {
        let mut t = Tasks::default();
        let before = Instant::now();
        assert!(!t.lingering(before), "nothing ran");
        t.update(&spawned("b1", "local_bash"));
        t.update(&spawned("b2", "local_bash"));
        t.update(&state("b1", "completed"));
        assert!(!t.lingering(Instant::now()), "b2 still runs");
        t.update(&state("b2", "completed"));
        let now = Instant::now();
        assert!(t.lingering(now));
        assert!(!t.lingering(now + QUIET), "its turn would have come by now");
        t.clear();
        assert!(!t.lingering(now));
    }

    #[test]
    fn a_task_that_ends_before_it_is_seen_running_counts_for_nothing() {
        let mut t = Tasks::default();
        assert_eq!(t.update(&state("b2", "completed")), Change::Nothing);
        assert_eq!(t.update(&spawned("b2", "local_bash")), Change::Nothing);
        assert_eq!(t.running(), 0);
    }

    #[test]
    fn an_update_without_an_id_changes_nothing() {
        let mut t = Tasks::default();
        let u = json!({"sessionUpdate": "async_task_spawned", "taskType": "turn"});
        assert_eq!(t.update(&u), Change::Nothing);
        assert!(!t.owns_turn());
    }

    #[test]
    fn output_wakes_only_a_resting_session_with_no_prompt_running() {
        let idle = Rest {
            resting: true,
            ..Rest::default()
        };
        assert!(wakes(idle));
        // Held for subagents, the prompt runs but the agent's own part is over.
        assert!(wakes(Rest {
            prompted: false,
            ..idle
        }));
        assert!(!wakes(Rest {
            prompted: true,
            ..idle
        }));
        assert!(!wakes(Rest {
            auto_turn: true,
            ..idle
        }));
        assert!(!wakes(Rest {
            cancelling: true,
            ..idle
        }));
        assert!(
            !wakes(Rest {
                resting: false,
                ..idle
            }),
            "it works already"
        );
    }

    #[test]
    fn a_turn_of_its_own_ends_after_a_quiet_stretch() {
        let long = Some(QUIET);
        assert!(quiet_over(long, false, false));
        assert!(quiet_over(None, false, false));
        assert!(!quiet_over(Some(QUIET / 2), false, false), "a slow reply");
        assert!(!quiet_over(long, true, false), "a call still runs");
        assert!(
            !quiet_over(long, false, true),
            "the agent says when it ends"
        );
    }

    #[test]
    fn a_wake_up_the_agent_set_holds_until_its_process_ends() {
        let call = |name: &str| json!({"_meta": {"claudeCode": {"toolName": name}}});
        let mut t = Tasks::default();
        t.note_tool(&call("Bash"));
        t.note_tool(&json!({}));
        assert!(!t.alarm());
        t.note_tool(&call("ScheduleWakeup"));
        t.note_tool(&call("Read"));
        assert!(t.alarm());
        t.clear();
        assert!(!t.alarm());
    }

    #[test]
    fn only_new_output_starts_a_turn() {
        for kind in [
            "agent_message_chunk",
            "agent_thought_chunk",
            "tool_call",
            "plan",
        ] {
            assert!(starts_turn(kind), "{kind}");
        }
        for kind in ["tool_call_update", "usage_update", "subagent_update", ""] {
            assert!(!starts_turn(kind), "{kind}");
        }
    }
}
