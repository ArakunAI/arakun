//! Automations: work Arakun starts for you. An automation is a trigger, the
//! steps that run when it happens, and where they run; every time they ran, or
//! were skipped, is a [`Run`].
//!
//! These are the shapes the app, the server and the command line share. All of
//! them are saved, so a field added later needs a default: a file from an
//! older Arakun must still load.

pub mod approval;
mod check;
pub mod cli;
pub mod cli_text;
mod commits;
mod engine;
mod event;
pub mod exit_file;
mod facts;
mod github;
pub mod host;
mod keys;
pub mod limits;
mod memory;
mod moved;
pub mod remote;
mod run;
mod runner;
mod runs;
pub mod sentence;
mod step;
mod store;
mod trigger;
pub mod worktree;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use check::{Firing, GRACE_SECS, Outcome, check, merge_blocker};
pub use commits::{Makers, Worked, who_made};
pub use engine::{Engine, Folder, Host, News, NoFolder, NotRun};
pub use event::{Event, EventKind, prompt_with};
pub use exit_file::ExitFile;
pub use facts::{BranchHead, ByRun, Checks, Facts, FailedRun, PullFacts, SessionFacts};
pub use github::{Reading, ToRun, Wanted, Watched, args as github_args};
pub use memory::{KEYS_KEPT, Memory};
pub use moved::move_old;
pub use run::{Cause, Run, RunState, Skip, StepRun, StepState};
pub use runner::{Active, Job, Journal, Runner, Started, StepEnd};
pub use runs::Runs;
pub use step::Step;
pub use store::{Entry, Store};
pub use trigger::Trigger;

use crate::schedule::{LEAST_MINUTES, Schedule};
use crate::t;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Automation {
    /// Never changes and is never given to another one; the name can change.
    pub id: u64,
    pub name: String,
    pub trigger: Trigger,
    pub repeat: Repeat,
    /// Run in order; the first that fails stops the rest.
    pub steps: Vec<Step>,
    /// The project's folder. None only when every step is a notice.
    pub project: Option<PathBuf>,
    pub runs_in: RunsIn,
    pub place: Place,
    pub on: bool,
    pub if_running: IfRunning,
    pub if_missed: IfMissed,
    pub tell_me: TellMe,
    /// Unix seconds after which it stops waiting; None never does.
    pub ends: Option<u64>,
    pub made_by: MadeBy,
    /// Unix seconds.
    pub made: u64,
}

impl Default for Automation {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            trigger: Trigger::default(),
            repeat: Repeat::default(),
            steps: Vec::new(),
            project: None,
            runs_in: RunsIn::default(),
            place: Place::default(),
            on: true,
            if_running: IfRunning::default(),
            if_missed: IfMissed::default(),
            tell_me: TellMe::default(),
            ends: None,
            made_by: MadeBy::default(),
            made: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    /// Done after its first run.
    Once,
    #[default]
    EveryTime,
}

/// The environment the steps run in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunsIn {
    /// The project's main checkout.
    #[default]
    Main,
    Environment(PathBuf),
    /// A fresh environment from the default branch for each run.
    NewEachTime,
    /// The environment on the pull request's branch, made if there is none.
    PullRequest,
}

/// The computer that owns an automation, the only one that runs it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    #[default]
    ThisComputer,
    /// A paired server, by the id the app keeps it under. Two servers can have
    /// one name, and a name can change. On the server itself its automations
    /// are [`Place::ThisComputer`].
    Server(String),
}

/// What happens when it fires while its last run still goes. For an event
/// that is the last run on the same pull request, branch or session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfRunning {
    #[default]
    Skip,
    /// One run waits at most (for an event, one for each of those); a second
    /// is skipped.
    Wait,
}

/// What happens to a run that Arakun was closed for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfMissed {
    #[default]
    Skip,
    /// Run once when Arakun is open again, however many were missed.
    RunOnce,
}

/// When a run ends with a notice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TellMe {
    Always,
    /// When it fails or waits on you.
    #[default]
    OnlyProblems,
    Never,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MadeBy {
    #[default]
    You,
    /// The session whose agent added it, by id.
    Session(String),
}

/// Why an automation can't run as it is. The editor shows it beside Save and
/// `arakun automation add` prints it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    NoName,
    NoSteps,
    /// The step at this index has no prompt, command or text.
    EmptyStep(usize),
    /// A merge step with a trigger that leaves nothing to merge.
    NothingToMerge,
    /// Runs in the pull request's environment, but no pull request starts it.
    NoPullRequest,
    NoProject,
    /// The trigger does not allow this [`Repeat`].
    Repeat(Repeat),
    /// A schedule on chosen days with none chosen.
    NoDays,
    /// More often than every [`LEAST_MINUTES`] minutes.
    TooOften,
    /// On a server, which reads no CI runs.
    ServerWatchesCi,
    /// On a server, which merges nothing.
    ServerMerges,
    /// On a server, which can't see the sessions of this computer.
    ServerSeesSessions,
}

impl Invalid {
    /// What to do about it, or what does not fit.
    pub fn describe(&self) -> String {
        match *self {
            Self::NoName => t!("automations-invalid-name"),
            Self::NoSteps => t!("automations-invalid-steps"),
            Self::EmptyStep(index) => t!("automations-invalid-empty-step", number = index + 1),
            Self::NothingToMerge => t!("automations-invalid-merge"),
            Self::NoPullRequest => t!("automations-invalid-pull-request"),
            Self::NoProject => t!("automations-invalid-project"),
            Self::Repeat(Repeat::Once) => t!("automations-invalid-once"),
            Self::Repeat(Repeat::EveryTime) => t!("automations-invalid-every-time"),
            Self::NoDays => t!("automations-invalid-days"),
            Self::TooOften => t!("automations-invalid-too-often", count = LEAST_MINUTES),
            Self::ServerWatchesCi => t!("automations-invalid-server-ci"),
            Self::ServerMerges => t!("automations-invalid-server-merge"),
            Self::ServerSeesSessions => t!("automations-invalid-server-session"),
        }
        .to_string()
    }
}

impl Trigger {
    /// What is wrong with a schedule that has no next time.
    pub fn never_starts(&self) -> Option<Invalid> {
        match self {
            Self::Schedule(Schedule::Days { days, .. }) if days.is_empty() => Some(Invalid::NoDays),
            Self::Schedule(Schedule::Minutes { count }) if *count < LEAST_MINUTES => {
                Some(Invalid::TooOften)
            }
            _ => None,
        }
    }
}

impl Automation {
    /// Whether it can be saved and run, or the first thing in the way.
    pub fn validate(&self) -> Result<(), Invalid> {
        if self.name.trim().is_empty() {
            return Err(Invalid::NoName);
        }
        if let Some(why) = self.trigger.never_starts() {
            return Err(why);
        }
        if !self.trigger.repeats().contains(&self.repeat) {
            return Err(Invalid::Repeat(self.repeat));
        }
        if self.steps.is_empty() {
            return Err(Invalid::NoSteps);
        }
        if let Some(index) = self.steps.iter().position(Step::is_empty) {
            return Err(Invalid::EmptyStep(index));
        }
        let merges = self.steps.iter().any(|s| matches!(s, Step::Merge { .. }));
        if merges && !self.trigger.can_merge() {
            return Err(Invalid::NothingToMerge);
        }
        if self.runs_in == RunsIn::PullRequest && !self.trigger.from_pull() {
            return Err(Invalid::NoPullRequest);
        }
        let only_notices = self.steps.iter().all(|s| matches!(s, Step::Notify { .. }));
        if self.project.is_none() && !only_notices {
            return Err(Invalid::NoProject);
        }
        if matches!(self.place, Place::Server(_)) {
            self.fits_server()?;
        }
        Ok(())
    }

    /// Whether a server can run it, whatever its place is now, or why not. The
    /// editor, the command line and the server itself all ask here.
    pub fn fits_server(&self) -> Result<(), Invalid> {
        match self.trigger {
            Trigger::CiFailed { .. } => return Err(Invalid::ServerWatchesCi),
            Trigger::SessionDone { .. } => return Err(Invalid::ServerSeesSessions),
            _ => {}
        }
        if self.steps.iter().any(|s| matches!(s, Step::Merge { .. })) {
            return Err(Invalid::ServerMerges);
        }
        Ok(())
    }

    /// The pull request a run by hand merges, without waiting for its checks:
    /// the person is asked first.
    pub fn merges_now(&self) -> Option<u64> {
        let merges = |s: &Step| matches!(s, Step::Merge { .. });
        let (_, number) = self.trigger.pull()?;
        (self.trigger.can_merge() && self.steps.iter().any(merges)).then_some(number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::Days;

    fn agent(prompt: &str) -> Step {
        Step::Agent {
            prompt: prompt.into(),
            agent: None,
            model: None,
        }
    }

    fn notice() -> Step {
        Step::Notify {
            text: "Stand up".into(),
        }
    }

    fn merge() -> Step {
        Step::Merge {
            method: "squash".into(),
        }
    }

    fn checks_pass() -> Trigger {
        Trigger::PrChecksPass {
            repo: "ArakunAI/arakun".into(),
            number: 64,
        }
    }

    fn opened() -> Trigger {
        Trigger::PrOpened {
            repo: "ArakunAI/arakun".into(),
            by_others: true,
        }
    }

    /// One that can run: weekdays at nine, an agent in the main checkout.
    fn brief() -> Automation {
        Automation {
            id: 7,
            name: "Morning brief".into(),
            trigger: Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
            steps: vec![agent("What waits on me?")],
            project: Some("/code/arakun".into()),
            made: 1_767_600_000,
            ..Default::default()
        }
    }

    #[test]
    fn a_complete_automation_is_valid() {
        assert_eq!(brief().validate(), Ok(()));
    }

    #[test]
    fn it_needs_a_name_and_steps_that_say_something() {
        let mut a = brief();
        a.name = "  ".into();
        assert_eq!(a.validate(), Err(Invalid::NoName));

        let mut a = brief();
        a.steps.clear();
        assert_eq!(a.validate(), Err(Invalid::NoSteps));

        let mut a = brief();
        a.steps.push(Step::Run {
            command: " ".into(),
        });
        assert_eq!(a.validate(), Err(Invalid::EmptyStep(1)));
    }

    #[test]
    fn a_merge_needs_a_pull_request_that_is_still_open() {
        let with = |trigger, repeat| Automation {
            trigger,
            repeat,
            steps: vec![merge()],
            ..brief()
        };
        assert_eq!(with(checks_pass(), Repeat::Once).validate(), Ok(()));
        assert_eq!(
            with(opened(), Repeat::EveryTime).validate(),
            Err(Invalid::NothingToMerge)
        );
        let merged = Trigger::PrMerged {
            repo: "ArakunAI/arakun".into(),
            number: 64,
        };
        assert_eq!(
            with(merged, Repeat::Once).validate(),
            Err(Invalid::NothingToMerge)
        );
    }

    #[test]
    fn the_pull_requests_environment_needs_a_pull_request() {
        let mut a = brief();
        a.runs_in = RunsIn::PullRequest;
        assert_eq!(a.validate(), Err(Invalid::NoPullRequest));
        a.trigger = opened();
        assert_eq!(a.validate(), Ok(()));
    }

    #[test]
    fn only_notices_run_without_a_project() {
        let mut a = brief();
        a.project = None;
        assert_eq!(a.validate(), Err(Invalid::NoProject));
        a.steps = vec![notice(), notice()];
        assert_eq!(a.validate(), Ok(()));
        a.steps.push(agent("And then?"));
        assert_eq!(a.validate(), Err(Invalid::NoProject));
    }

    #[test]
    fn it_repeats_only_as_its_trigger_allows() {
        let mut a = brief();
        a.repeat = Repeat::Once;
        assert_eq!(a.validate(), Err(Invalid::Repeat(Repeat::Once)));
        a.trigger = Trigger::At { at: 1_767_700_000 };
        assert_eq!(a.validate(), Ok(()));
        a.repeat = Repeat::EveryTime;
        assert_eq!(a.validate(), Err(Invalid::Repeat(Repeat::EveryTime)));
    }

    #[test]
    fn a_schedule_must_come_and_not_too_often() {
        let with = |schedule| Automation {
            trigger: Trigger::Schedule(schedule),
            ..brief()
        };
        assert_eq!(
            with(Schedule::Minutes { count: 4 }).validate(),
            Err(Invalid::TooOften)
        );
        assert_eq!(with(Schedule::Minutes { count: 5 }).validate(), Ok(()));
        assert_eq!(
            with(Schedule::Days {
                days: Days::default(),
                hour: 9,
                minute: 0
            })
            .validate(),
            Err(Invalid::NoDays)
        );
    }

    #[test]
    fn a_server_runs_what_it_can_see_and_never_merges() {
        let on_server = |trigger: Trigger, steps| Automation {
            repeat: trigger.default_repeat(),
            trigger,
            steps,
            place: Place::Server("studio".into()),
            ..brief()
        };
        let ci = Trigger::CiFailed {
            project: Some("/code/arakun".into()),
            branch: "main".into(),
        };
        let session = Trigger::SessionDone {
            id: "1a2b".into(),
            title: "Docs".into(),
        };
        let run = || vec![agent("Go")];
        for (a, why) in [
            (on_server(ci, run()), Invalid::ServerWatchesCi),
            (on_server(session, run()), Invalid::ServerSeesSessions),
            (
                on_server(checks_pass(), vec![merge()]),
                Invalid::ServerMerges,
            ),
        ] {
            assert_eq!(a.validate(), Err(why));
            assert_eq!(a.fits_server(), Err(why));
            let here = Automation {
                place: Place::ThisComputer,
                ..a
            };
            assert_eq!(here.validate(), Ok(()), "{why:?}");
        }
        let mine = Trigger::ChecksFailOnMine {
            repo: "ArakunAI/arakun".into(),
        };
        for trigger in [
            brief().trigger,
            Trigger::ByHand,
            opened(),
            checks_pass(),
            mine,
        ] {
            assert_eq!(on_server(trigger, run()).validate(), Ok(()));
        }
    }

    #[test]
    fn what_is_wrong_reads_as_a_sentence() {
        for (invalid, text) in [
            (Invalid::NoName, "Give it a name"),
            (Invalid::NoSteps, "Add a step"),
            (Invalid::EmptyStep(1), "Step 2 is empty"),
            (
                Invalid::NothingToMerge,
                "A merge step needs a trigger that waits for a pull request's checks to pass",
            ),
            (
                Invalid::NoPullRequest,
                "Only a pull request trigger can run in the pull request's environment",
            ),
            (Invalid::NoProject, "Choose a project"),
            (Invalid::Repeat(Repeat::Once), "This trigger can't run once"),
            (
                Invalid::Repeat(Repeat::EveryTime),
                "This trigger runs only once",
            ),
            (Invalid::NoDays, "Choose at least one day"),
            (Invalid::TooOften, "Every 5 minutes is the most often"),
            (
                Invalid::ServerWatchesCi,
                "A server can't watch CI yet. Run it on this computer",
            ),
            (
                Invalid::ServerMerges,
                "A server can't merge pull requests yet. Run it on this computer",
            ),
            (
                Invalid::ServerSeesSessions,
                "A server can't see this computer's sessions. Run it on this computer",
            ),
        ] {
            assert_eq!(invalid.describe(), text);
        }
    }

    #[test]
    fn it_saves_readably_and_loads_the_same() {
        let a = Automation {
            trigger: opened(),
            steps: vec![
                Step::Agent {
                    prompt: "Read it".into(),
                    agent: Some("claude".into()),
                    model: None,
                },
                notice(),
            ],
            runs_in: RunsIn::Environment("/code/arakun-docs".into()),
            place: Place::Server("studio".into()),
            made_by: MadeBy::Session("1a2b".into()),
            ..brief()
        };
        let json = serde_json::json!({
            "id": 7,
            "name": "Morning brief",
            "trigger": {"type": "pr_opened", "repo": "ArakunAI/arakun", "by_others": true},
            "repeat": "every_time",
            "steps": [
                {"type": "agent", "prompt": "Read it", "agent": "claude"},
                {"type": "notify", "text": "Stand up"},
            ],
            "project": "/code/arakun",
            "runs_in": {"environment": "/code/arakun-docs"},
            "place": {"server": "studio"},
            "on": true,
            "if_running": "skip",
            "if_missed": "skip",
            "tell_me": "only_problems",
            "ends": null,
            "made_by": {"session": "1a2b"},
            "made": 1_767_600_000,
        });
        assert_eq!(serde_json::to_value(&a).unwrap(), json);
        assert_eq!(serde_json::from_value::<Automation>(json).unwrap(), a);
    }

    #[test]
    fn missing_and_unknown_fields_still_load() {
        let a: Automation =
            serde_json::from_str(r#"{"id":7,"name":"Tests","color":"amber"}"#).unwrap();
        assert_eq!(
            a,
            Automation {
                id: 7,
                name: "Tests".into(),
                ..Default::default()
            }
        );
        assert!(a.on);
        assert_eq!(a.trigger, Trigger::ByHand);
    }
}
