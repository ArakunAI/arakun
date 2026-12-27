use serde::{Deserialize, Serialize};

use crate::agent::AgentKind;
use crate::t;

/// One thing an automation does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
    /// A new session with this prompt.
    Agent {
        prompt: String,
        /// The id of an agent (`AgentKind::from_id`); None takes the
        /// environment's own, as does `model`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// A shell command in a terminal of the environment.
    Run { command: String },
    /// A notice with this text.
    Notify { text: String },
    /// Merges the trigger's pull request.
    Merge {
        /// `squash`, `merge` or `rebase`.
        #[serde(default = "squash")]
        method: String,
    },
}

fn squash() -> String {
    "squash".into()
}

impl Step {
    /// Whether it lacks the prompt, command or text it needs.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Agent { prompt: text, .. }
            | Self::Run { command: text }
            | Self::Notify { text } => text.trim().is_empty(),
            Self::Merge { .. } => false,
        }
    }

    /// "Run `cargo test`", "Squash and merge".
    pub fn describe(&self) -> String {
        match self {
            Self::Agent {
                prompt,
                agent: Some(agent),
                ..
            } => t!(
                "automations-step-ask",
                agent = AgentKind::from_id(agent).label(),
                prompt = prompt.as_str()
            ),
            Self::Agent { prompt, .. } => {
                t!("palette-rule-step-agent", prompt = prompt.as_str())
            }
            Self::Run { command } => t!("palette-rule-step-run", command = command.as_str()),
            Self::Notify { text } => t!("automations-step-notice", text = text.as_str()),
            Self::Merge { method } => match method.as_str() {
                "merge" => t!("palette-rule-step-merge"),
                "rebase" => t!("palette-rule-step-rebase"),
                _ => t!("palette-rule-step-squash"),
            },
        }
        .to_string()
    }

    /// The name of its icon in `assets/icons`.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Agent { .. } => "sparkles",
            Self::Run { .. } => "computer-terminal01",
            Self::Notify { .. } => "alarm-clock",
            Self::Merge { .. } => "git-merge",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(agent: Option<&str>) -> Step {
        Step::Agent {
            prompt: "Fix it".into(),
            agent: agent.map(Into::into),
            model: None,
        }
    }

    fn merge(method: &str) -> Step {
        Step::Merge {
            method: method.into(),
        }
    }

    fn all() -> Vec<Step> {
        vec![
            ask(None),
            ask(Some("claude")),
            Step::Run {
                command: "cargo test".into(),
            },
            Step::Notify {
                text: "Stand up".into(),
            },
            merge("squash"),
            merge("merge"),
            merge("rebase"),
        ]
    }

    #[test]
    fn steps_read_as_sentences() {
        let said: Vec<String> = all().iter().map(Step::describe).collect();
        assert_eq!(
            said,
            [
                "Ask an agent: Fix it",
                "Ask Claude Code: Fix it",
                "Run `cargo test`",
                "Show a notice: Stand up",
                "Squash and merge",
                "Merge",
                "Rebase and merge",
            ]
        );
    }

    #[test]
    fn every_step_has_an_icon_that_exists() {
        for s in all() {
            let path = format!("icons/{}.svg", s.icon());
            assert!(crate::assets::Assets::get(&path).is_some(), "{s:?}: {path}");
        }
    }

    #[test]
    fn a_step_without_its_text_is_empty() {
        assert!(all().iter().all(|s| !s.is_empty()));
        assert!(
            Step::Run {
                command: "\n".into()
            }
            .is_empty()
        );
        assert!(
            Step::Notify {
                text: String::new()
            }
            .is_empty()
        );
    }

    #[test]
    fn steps_in_a_0_51_rules_file_load() {
        for (json, step) in [
            (r#"{"type":"agent","prompt":"Fix it"}"#, ask(None)),
            (r#"{"type":"run","command":"cargo test"}"#, all().remove(2)),
            (r#"{"type":"notify","text":"Stand up"}"#, all().remove(3)),
            (r#"{"type":"merge","method":"rebase"}"#, merge("rebase")),
            (r#"{"type":"merge"}"#, merge("squash")),
        ] {
            assert_eq!(serde_json::from_str::<Step>(json).unwrap(), step);
        }
    }
}
