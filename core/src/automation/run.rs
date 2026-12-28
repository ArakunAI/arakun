use serde::{Deserialize, Serialize};

use crate::t;

/// One time an automation's steps ran, or were skipped, and how it went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: u64,
    /// The automation's id.
    pub automation: u64,
    /// Unix seconds. For a skipped run, when it would have started.
    pub started: u64,
    #[serde(default)]
    pub ended: Option<u64>,
    pub cause: Cause,
    pub state: RunState,
    /// One for each step of the automation, in order.
    #[serde(default)]
    pub steps: Vec<StepRun>,
}

/// What started a run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Cause {
    Schedule,
    ByHand,
    /// `arakun automation run`, and the session that ran it; None from a
    /// terminal of the person's own.
    Command {
        #[serde(default)]
        session: Option<String>,
    },
    Event {
        /// Names the event, so it fires once: `pull:owner/repo#64:opened`.
        // Not a secret: it tells events apart.
        key: String,
        /// The event in one line: `#412 opened`.
        #[serde(default)]
        line: String,
    },
}

impl Cause {
    /// Whether a person asked for this run: with Run now, or in a terminal of
    /// their own. An agent that runs one from its session is not that person.
    pub fn by_a_person(&self) -> bool {
        matches!(self, Self::ByHand | Self::Command { session: None })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// In line for its turn.
    Queued,
    Running,
    /// Its session waits for a permission or an answer.
    WaitingOnYou,
    Done,
    /// With the reason, already in the reader's words.
    Failed(String),
    Skipped(Skip),
    /// Cut short by the person or by a restart. Never run again by itself.
    Stopped,
}

/// Why a run was skipped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    ArakunClosed,
    /// The last run was still going.
    StillRunning,
    UsageNearLimit,
    EnvironmentGone,
    /// It is about the code of someone who can't push to the repository: pull
    /// request `.0`, or a CI run. Anyone can open one, so it is no failure.
    StrangersFork(Option<u64>),
    /// Whether the CI run it is about is a fork's could not be checked: why,
    /// or None when its address is not known any more.
    Unchecked(Option<String>),
    Other(String),
}

impl Skip {
    pub fn describe(&self) -> String {
        match self {
            Self::ArakunClosed => t!("automations-skipped-closed").to_string(),
            Self::StillRunning => t!("automations-skipped-still-running").to_string(),
            Self::UsageNearLimit => t!("automations-skipped-usage").to_string(),
            Self::EnvironmentGone => t!("automations-skipped-environment-gone").to_string(),
            Self::StrangersFork(Some(number)) => {
                t!("automations-fork", number = *number).to_string()
            }
            Self::StrangersFork(None) => t!("automations-fork-ci").to_string(),
            Self::Unchecked(None) => t!("automations-skipped-unchecked").to_string(),
            Self::Unchecked(Some(why)) => {
                t!("automations-skipped-unchecked-why", why = why.as_str()).to_string()
            }
            Self::Other(why) => why.clone(),
        }
    }
}

/// How one step of a run went, and what it started.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepRun {
    pub state: StepState,
    /// The id of the session an agent step started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The ids that session had before the person handed it to another agent.
    /// What it left at work still carries one of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub handed_over: Vec<String>,
    /// The terminal a command step runs in: its id on a server, its number in
    /// the dock in the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Not reached: an earlier step still runs, failed or was stopped.
    #[default]
    NotStarted,
    Running,
    WaitingOnYou,
    Done,
    /// With the reason, already in the reader's words.
    Failed(String),
    Stopped,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_run_is_not_a_persons() {
        let command = |session: Option<&str>| Cause::Command {
            session: session.map(Into::into),
        };
        assert!(Cause::ByHand.by_a_person());
        assert!(command(None).by_a_person());
        assert!(!command(Some("1a2b")).by_a_person());
        assert!(!Cause::Schedule.by_a_person());
    }

    #[test]
    fn a_run_saves_readably_and_loads_the_same() {
        let run = Run {
            id: 31,
            automation: 7,
            started: 1_767_600_000,
            ended: Some(1_767_600_060),
            cause: Cause::Event {
                key: "pull:ArakunAI/arakun#412:opened".into(),
                line: "#412 opened".into(),
            },
            state: RunState::Failed("Step 2: exit code 1".into()),
            steps: vec![
                StepRun {
                    state: StepState::Done,
                    session: Some("1a2b".into()),
                    ..Default::default()
                },
                StepRun {
                    state: StepState::Failed("Exit code 1".into()),
                    terminal: Some("3".into()),
                    exit_code: Some(1),
                    ..Default::default()
                },
                StepRun::default(),
            ],
        };
        let json = serde_json::json!({
            "id": 31,
            "automation": 7,
            "started": 1_767_600_000,
            "ended": 1_767_600_060,
            "cause": {
                "type": "event",
                "key": "pull:ArakunAI/arakun#412:opened",
                "line": "#412 opened",
            },
            "state": {"failed": "Step 2: exit code 1"},
            "steps": [
                {"state": "done", "session": "1a2b"},
                {"state": {"failed": "Exit code 1"}, "terminal": "3", "exit_code": 1},
                {"state": "not_started"},
            ],
        });
        assert_eq!(serde_json::to_value(&run).unwrap(), json);
        assert_eq!(serde_json::from_value::<Run>(json).unwrap(), run);
    }

    #[test]
    fn a_skipped_run_needs_no_steps_or_end() {
        let run: Run = serde_json::from_str(
            r#"{"id":1,"automation":7,"started":5,"cause":{"type":"command"},"state":{"skipped":"arakun_closed"}}"#,
        )
        .unwrap();
        assert_eq!(run.state, RunState::Skipped(Skip::ArakunClosed));
        assert_eq!(run.cause, Cause::Command { session: None });
        assert_eq!((run.ended, run.steps.len()), (None, 0));
        let other = RunState::Skipped(Skip::Other("GitHub is signed out".into()));
        let json = serde_json::to_string(&other).unwrap();
        assert_eq!(json, r#"{"skipped":{"other":"GitHub is signed out"}}"#);
        assert_eq!(serde_json::from_str::<RunState>(&json).unwrap(), other);
    }

    #[test]
    fn skipped_runs_say_why() {
        for (skip, text) in [
            (Skip::ArakunClosed, "Arakun was closed"),
            (Skip::StillRunning, "The last run was still going"),
            (Skip::UsageNearLimit, "The plan's limit is nearly used"),
            (Skip::EnvironmentGone, "Its environment is gone"),
            (
                Skip::StrangersFork(Some(64)),
                "#64 comes from a fork. Use Run now to let this work on its code",
            ),
            (
                Skip::StrangersFork(None),
                "The failed run is of a pull request from a fork, so nothing works on it by itself",
            ),
            (
                Skip::Unchecked(None),
                "Arakun could not check whether the failed run is of a fork",
            ),
            (
                Skip::Unchecked(Some("no network".into())),
                "Arakun could not check whether the failed run is of a fork: no network",
            ),
            (Skip::Other("No network".into()), "No network"),
        ] {
            assert_eq!(skip.describe(), text);
        }
    }
}
