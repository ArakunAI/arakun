//! What every host of the engine decides the same way: the app's window and
//! the server's loop.

use super::run::{Run, RunState, StepRun, StepState};
use super::runner::StepEnd;
use super::{Automation, Step, TellMe};
use crate::agent::{Thread, ThreadEvent, ThreadStatus};
use crate::linear::events::{Event, Now, Step as Went, step};
use crate::t;

/// Whether a step works in a folder.
pub fn needs_folder(a: &Automation) -> bool {
    a.steps
        .iter()
        .any(|s| matches!(s, Step::Agent { .. } | Step::Run { .. }))
}

impl Run {
    /// The session the step of a run that goes on works in, to end it with
    /// the run.
    pub fn session_at_work(&self) -> Option<&str> {
        let goes = |s: &&StepRun| matches!(s.state, StepState::Running | StepState::WaitingOnYou);
        self.steps.iter().find(goes)?.session.as_deref()
    }
}

/// What an event of a session means for the agent step it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Turn {
    /// It is at work, or waits for a permission or an answer.
    Works {
        asks: bool,
    },
    Ended(StepEnd),
    /// The person stopped it.
    Stopped,
    /// Its subagents still work, and the agent goes on after them by itself.
    /// If it never does, the host's tick ends the step.
    LeftWorking,
    Nothing,
}

/// None for an event that says nothing about the turn. The same rules as for a
/// session delegated in Linear.
pub fn turn(t: &Thread, ev: &ThreadEvent) -> Option<Turn> {
    let ev = match ev {
        ThreadEvent::StatusChanged | ThreadEvent::NeedsPermission => Event::Status,
        ThreadEvent::Finished { stop_reason } => Event::Finished(stop_reason),
        _ => return None,
    };
    let status = t.status();
    // Waits for the person to agree to install its adapter.
    let installs = t.needs_install().is_some();
    let error = match &status {
        ThreadStatus::Error(why) if !installs => Some(why.to_string()),
        _ => None,
    };
    let now = Now {
        working: status == ThreadStatus::Working,
        failed: error.is_some(),
        asking: installs
            || status == ThreadStatus::NeedsInput
            || t.pending_permission().is_some()
            || t.pending_question().is_some(),
        continues: !t.queued().is_empty() && !t.queue_paused(),
        background: t.left_work_running(),
    };
    Some(match step(ev, now) {
        Went::Ask | Went::Working => Turn::Works { asks: now.asking },
        Went::Finished => Turn::Ended(StepEnd::Done),
        Went::Failed => {
            let why = error.unwrap_or_else(|| t!("automations-agent-stopped").to_string());
            Turn::Ended(StepEnd::Failed(why))
        }
        Went::Cancelled => Turn::Stopped,
        Went::Background => Turn::LeftWorking,
        Went::Nothing => Turn::Nothing,
    })
}

/// What the notice about a run that ended says, if the person wants one, and
/// whether the run went well.
pub fn end_notice(a: &Automation, run: &Run) -> Option<(bool, String)> {
    match (&run.state, a.tell_me) {
        (RunState::Failed(why), TellMe::Always | TellMe::OnlyProblems) => {
            let step = run
                .steps
                .iter()
                .enumerate()
                .find_map(|(i, s)| match &s.state {
                    StepState::Failed(why) => Some((i + 1, why.clone())),
                    _ => None,
                });
            let body = match step {
                Some((number, why)) => t!("automations-stopped-at", number = number, why = why),
                None => t!("palette-cmd-rule-stopped", reason = why.clone()),
            };
            Some((false, body.to_string()))
        }
        (RunState::Done, TellMe::Always) => Some((true, t!("automations-finished").to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Cause;

    const T0: u64 = 1_800_000_000;

    fn command() -> Step {
        Step::Run {
            command: "make".into(),
        }
    }

    fn run_with(a: &Automation, state: RunState, steps: Vec<StepState>) -> Run {
        let mut run = Run::new(1, a, Cause::ByHand, T0);
        run.state = state;
        run.steps = steps
            .into_iter()
            .map(|state| StepRun {
                state,
                ..Default::default()
            })
            .collect();
        run
    }

    #[test]
    fn stopping_a_run_ends_the_session_of_the_step_at_work() {
        let a = Automation::default();
        let steps = |now| vec![StepState::Done, now, StepState::NotStarted];
        let mut run = run_with(&a, RunState::Running, steps(StepState::Running));
        run.steps[0].session = Some("first".into());
        assert_eq!(run.session_at_work(), None);
        run.steps[1].session = Some("second".into());
        assert_eq!(run.session_at_work(), Some("second"));
        run.steps[1].state = StepState::WaitingOnYou;
        assert_eq!(run.session_at_work(), Some("second"));
        // What an earlier step did is over, so nothing of it is stopped.
        run.steps[1].state = StepState::Done;
        assert_eq!(run.session_at_work(), None);
    }

    #[test]
    fn a_run_tells_what_its_automation_is_set_to() {
        let mut a = Automation {
            name: "Tests".into(),
            steps: vec![command(), command()],
            ..Default::default()
        };
        let failed = run_with(
            &a,
            RunState::Failed("Step 2: exit code 1".into()),
            vec![StepState::Done, StepState::Failed("exit code 1".into())],
        );
        let gone = run_with(
            &a,
            RunState::Failed("Its environment is gone".into()),
            vec![],
        );
        let done = run_with(&a, RunState::Done, vec![StepState::Done, StepState::Done]);
        let stopped = run_with(&a, RunState::Stopped, vec![]);
        let body = |a: &Automation, run: &Run| end_notice(a, run).map(|(_, body)| body);
        assert_eq!(
            end_notice(&a, &failed),
            Some((false, "Stopped at step 2: exit code 1".into()))
        );
        assert_eq!(
            body(&a, &gone).as_deref(),
            Some("Stopped: Its environment is gone")
        );
        assert_eq!((body(&a, &done), body(&a, &stopped)), (None, None));
        a.tell_me = TellMe::Always;
        assert_eq!(end_notice(&a, &done), Some((true, "Finished".into())));
        assert!(end_notice(&a, &failed).is_some());
        assert_eq!(end_notice(&a, &stopped), None);
        a.tell_me = TellMe::Never;
        assert_eq!((body(&a, &done), body(&a, &failed)), (None, None));
    }
}
