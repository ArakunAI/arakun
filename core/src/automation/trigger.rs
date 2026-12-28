use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{IfMissed, Repeat};
use crate::model::unix_now;
use crate::schedule::{self, Schedule};
use crate::t;

/// What starts an automation. A `repo` is `owner/name` on GitHub.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// Only you, or `arakun automation run`.
    #[default]
    ByHand,
    Schedule(Schedule),
    /// A moment, such as a reminder's. Unix seconds.
    At {
        at: u64,
    },
    PrChecksPass {
        repo: String,
        number: u64,
    },
    PrMerged {
        repo: String,
        number: u64,
    },
    /// The session's turn ends after it was seen working. `title` is kept to
    /// name it once it is gone.
    #[serde(alias = "session_finished")]
    SessionDone {
        id: String,
        #[serde(default)]
        title: String,
    },
    CiFailed {
        branch: String,
        /// The project whose CI it watches: the same branch of another
        /// project must not fire it, so without one it never fires.
        #[serde(default)]
        project: Option<PathBuf>,
    },
    PrOpened {
        repo: String,
        /// Leaves out the pull requests you open.
        #[serde(default = "yes")]
        by_others: bool,
    },
    /// Checks go to failed on any open pull request you wrote.
    ChecksFailOnMine {
        repo: String,
    },
    /// The branch gets new commits on GitHub.
    BranchMoves {
        repo: String,
        /// None is the default branch, whatever its name.
        #[serde(default)]
        branch: Option<String>,
    },
}

fn yes() -> bool {
    true
}

impl Trigger {
    /// The repeats that make sense for it, the usual one first.
    pub fn repeats(&self) -> &'static [Repeat] {
        match self {
            Self::At { .. }
            | Self::PrChecksPass { .. }
            | Self::PrMerged { .. }
            | Self::SessionDone { .. } => &[Repeat::Once],
            Self::CiFailed { .. } => &[Repeat::EveryTime, Repeat::Once],
            Self::ByHand
            | Self::Schedule(_)
            | Self::PrOpened { .. }
            | Self::ChecksFailOnMine { .. }
            | Self::BranchMoves { .. } => &[Repeat::EveryTime],
        }
    }

    /// The repeat it gets unless the person picks another.
    pub fn default_repeat(&self) -> Repeat {
        self.repeats().first().copied().unwrap_or_default()
    }

    /// What happens when it was missed, unless the person picks another. A
    /// moment comes only once: nobody wants a reminder dropped.
    pub fn default_if_missed(&self) -> IfMissed {
        match self {
            Self::At { .. } => IfMissed::RunOnce,
            _ => IfMissed::Skip,
        }
    }

    /// The one pull request it names: repository and number.
    pub fn pull(&self) -> Option<(&str, u64)> {
        match self {
            Self::PrChecksPass { repo, number } | Self::PrMerged { repo, number } => {
                Some((repo, *number))
            }
            _ => None,
        }
    }

    /// Whether a merge step has something to merge: one pull request, not
    /// merged yet.
    pub fn can_merge(&self) -> bool {
        matches!(self, Self::PrChecksPass { .. })
    }

    /// Whether a pull request starts it, named or not, so its steps can run
    /// in that pull request's environment.
    pub fn from_pull(&self) -> bool {
        self.pull().is_some()
            || matches!(self, Self::PrOpened { .. } | Self::ChecksFailOnMine { .. })
    }

    /// Whether it is about any pull request, so a run by hand has to be told
    /// which.
    pub fn wants_pull(&self) -> bool {
        self.from_pull() && self.pull().is_none()
    }

    /// Whether it learns what happened from GitHub, so it waits while GitHub
    /// is signed out.
    pub fn needs_github(&self) -> bool {
        self.from_pull() || matches!(self, Self::CiFailed { .. } | Self::BranchMoves { .. })
    }

    /// `Weekdays at 09:00`, `When #64 is merged`.
    pub fn describe(&self) -> String {
        match self {
            Self::ByHand => t!("automations-trigger-by-hand"),
            Self::Schedule(schedule) => return schedule.describe(),
            Self::At { at } => t!(
                "automations-trigger-at",
                when = schedule::when(*at, unix_now())
            ),
            Self::PrChecksPass { number, .. } => {
                t!("automations-trigger-checks-pass", number = *number)
            }
            Self::PrMerged { number, .. } => t!("automations-trigger-merged", number = *number),
            Self::SessionDone { title, .. } => {
                t!("automations-trigger-session", title = title.as_str())
            }
            Self::CiFailed { branch, .. } => {
                t!("automations-trigger-ci-failed", branch = branch.as_str())
            }
            Self::PrOpened {
                by_others: true, ..
            } => t!("automations-trigger-opened-by-others"),
            Self::PrOpened { .. } => t!("automations-trigger-opened"),
            Self::ChecksFailOnMine { .. } => t!("automations-trigger-checks-fail"),
            Self::BranchMoves {
                branch: Some(branch),
                ..
            } => t!("automations-trigger-branch", branch = branch.as_str()),
            Self::BranchMoves { .. } => t!("automations-trigger-default-branch"),
        }
        .to_string()
    }

    /// The name of its icon in `assets/icons`.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::ByHand => "play",
            Self::Schedule(_) => "calendar03",
            Self::At { .. } => "alarm-clock",
            Self::PrChecksPass { .. } | Self::PrMerged { .. } | Self::ChecksFailOnMine { .. } => {
                "github"
            }
            Self::SessionDone { .. } => "message01",
            Self::CiFailed { .. } => "activity01",
            Self::PrOpened { .. } => "git-pull-request",
            Self::BranchMoves { .. } => "git-branch",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "ArakunAI/arakun";

    fn all() -> Vec<Trigger> {
        let repo = || REPO.to_string();
        vec![
            Trigger::ByHand,
            Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
            Trigger::At { at: unix_now() },
            Trigger::PrChecksPass {
                repo: repo(),
                number: 64,
            },
            Trigger::PrMerged {
                repo: repo(),
                number: 64,
            },
            Trigger::SessionDone {
                id: "1a2b".into(),
                title: "Fix the tests".into(),
            },
            Trigger::CiFailed {
                branch: "main".into(),
                project: Some("/code/arakun".into()),
            },
            Trigger::PrOpened {
                repo: repo(),
                by_others: true,
            },
            Trigger::ChecksFailOnMine { repo: repo() },
            Trigger::BranchMoves {
                repo: repo(),
                branch: None,
            },
        ]
    }

    #[test]
    fn each_trigger_repeats_as_the_design_says() {
        use Repeat::*;
        let allowed: Vec<&[Repeat]> = all().iter().map(|t| t.repeats()).collect();
        assert_eq!(
            allowed,
            [
                &[EveryTime][..],
                &[EveryTime],
                &[Once],
                &[Once],
                &[Once],
                &[Once],
                &[EveryTime, Once],
                &[EveryTime],
                &[EveryTime],
                &[EveryTime],
            ]
        );
        assert_eq!(Trigger::At { at: 1 }.default_repeat(), Once);
    }

    #[test]
    fn pull_request_triggers_know_their_pull_request() {
        let named: Vec<_> = all().iter().map(|t| t.pull().is_some()).collect();
        let from: Vec<_> = all().iter().map(Trigger::from_pull).collect();
        let merges: Vec<_> = all().iter().map(Trigger::can_merge).collect();
        let at = |on: &[usize]| (0..10).map(|i| on.contains(&i)).collect::<Vec<_>>();
        assert_eq!(named, at(&[3, 4]));
        assert_eq!(from, at(&[3, 4, 7, 8]));
        assert_eq!(merges, at(&[3]));
        assert_eq!(all()[3].pull(), Some((REPO, 64)));
    }

    #[test]
    fn triggers_read_as_sentences() {
        let mut said: Vec<String> = all().iter().map(Trigger::describe).collect();
        // The moment is this minute, so only its day is known here.
        assert!(said.remove(2).starts_with("Once, today "));
        assert_eq!(
            said,
            [
                "By hand",
                "Weekdays at 09:00",
                "When checks pass on #64",
                "When #64 is merged",
                "When “Fix the tests” finishes",
                "When CI fails on main",
                "When someone else opens a pull request",
                "When checks fail on a pull request of yours",
                "When the default branch gets new commits",
            ]
        );
        let anyone = Trigger::PrOpened {
            repo: REPO.into(),
            by_others: false,
        };
        assert_eq!(anyone.describe(), "When a pull request is opened");
        let branch = Trigger::BranchMoves {
            repo: REPO.into(),
            branch: Some("release".into()),
        };
        assert_eq!(branch.describe(), "When release gets new commits");
    }

    #[test]
    fn every_trigger_has_an_icon_that_exists() {
        for t in all() {
            let path = format!("icons/{}.svg", t.icon());
            assert!(crate::assets::Assets::get(&path).is_some(), "{t:?}: {path}");
        }
    }

    #[test]
    fn triggers_save_readably_and_load_the_same() {
        for t in all() {
            let json = serde_json::to_string(&t).unwrap();
            assert_eq!(serde_json::from_str::<Trigger>(&json).unwrap(), t, "{json}");
        }
        assert_eq!(
            serde_json::to_string(&all()[1]).unwrap(),
            r#"{"type":"schedule","every":"weekdays","hour":9,"minute":0}"#
        );
        assert_eq!(
            serde_json::from_str::<Trigger>(r#"{"type":"pr_opened","repo":"a/b"}"#).unwrap(),
            Trigger::PrOpened {
                repo: "a/b".into(),
                by_others: true
            }
        );
    }

    #[test]
    fn triggers_in_a_0_51_rules_file_load() {
        for (json, t) in [
            (
                r#"{"type":"pr_checks_pass","repo":"ArakunAI/arakun","number":64}"#,
                all().remove(3),
            ),
            (
                r#"{"type":"pr_merged","repo":"ArakunAI/arakun","number":64}"#,
                all().remove(4),
            ),
            (
                r#"{"type":"session_finished","id":"1a2b","title":"Fix the tests"}"#,
                all().remove(5),
            ),
            (
                r#"{"type":"ci_failed","branch":"main","project":"/code/arakun"}"#,
                all().remove(6),
            ),
            (
                r#"{"type":"at","at":1767700000}"#,
                Trigger::At { at: 1_767_700_000 },
            ),
        ] {
            assert_eq!(serde_json::from_str::<Trigger>(json).unwrap(), t);
        }
    }
}
