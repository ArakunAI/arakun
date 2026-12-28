//! The automations to start from.

use std::path::PathBuf;

use crate::automation::{Automation, RunsIn, Step, Trigger};
use crate::l10n::Text;
use crate::schedule::Schedule;

use super::ProjectInfo;

pub struct Template {
    pub id: &'static str,
    pub name: Text,
    /// What it does, in one line.
    pub about: Text,
    make: fn(&ProjectInfo) -> (Trigger, Step, RunsIn),
}

impl Template {
    /// The automation it starts, in project `p`.
    pub fn automation(&self, p: &ProjectInfo) -> Automation {
        let (trigger, step, runs_in) = (self.make)(p);
        Automation {
            name: self.name.get().to_string(),
            repeat: trigger.default_repeat(),
            trigger,
            steps: vec![step],
            project: (p.path != PathBuf::new()).then(|| p.path.clone()),
            runs_in,
            ..Default::default()
        }
    }
}

fn ask(prompt: &str) -> Step {
    Step::Agent {
        prompt: prompt.into(),
        agent: None,
        model: None,
    }
}

/// The project's check command, to fill in when it has none.
fn check(p: &ProjectInfo) -> Step {
    Step::Run {
        command: p.check.clone().unwrap_or_default(),
    }
}

fn repo(p: &ProjectInfo) -> String {
    p.repo.clone().unwrap_or_default()
}

pub const TEMPLATES: &[Template] = &[
    Template {
        id: "brief",
        name: Text::Key("automations-template-brief"),
        about: Text::Key("automations-template-brief-about"),
        make: |_| {
            (
                Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
                ask(
                    // l10n: a prompt to an agent.
                    "List what waits on me in this repo: pull requests to review, my own pull requests with \
                     failed checks or new comments, and issues assigned to me. Put the most urgent first, one \
                     line each with its link. Do not change anything.",
                ),
                RunsIn::Main,
            )
        },
    },
    Template {
        id: "checks",
        name: Text::Key("automations-template-checks"),
        about: Text::Key("automations-template-checks-about"),
        make: |p| {
            (
                Trigger::ChecksFailOnMine { repo: repo(p) },
                ask(
                    // l10n: a prompt to an agent.
                    "Read the log of the failed checks, fix the cause and push to the pull request's branch. \
                     Change nothing else. If the cause is not in this pull request, say so and push nothing.",
                ),
                RunsIn::PullRequest,
            )
        },
    },
    Template {
        id: "review",
        name: Text::Key("automations-template-review"),
        about: Text::Key("automations-template-review-about"),
        make: |p| {
            (
                Trigger::PrOpened {
                    repo: repo(p),
                    by_others: false,
                },
                ask(
                    // l10n: a prompt to an agent.
                    "Read this pull request and write up what to check before it is merged: bugs, missing \
                     tests, and what the description leaves out, each with its file and line. Only read: do \
                     not change files, comment or push.",
                ),
                RunsIn::PullRequest,
            )
        },
    },
    Template {
        id: "bugs",
        name: Text::Key("automations-template-bugs"),
        about: Text::Key("automations-template-bugs-about"),
        make: |_| {
            (
                Trigger::Schedule(Schedule::Weekdays { hour: 9, minute: 0 }),
                ask(
                    // l10n: a prompt to an agent.
                    "Review the git history of the last day in this repo for high-severity correctness bugs \
                     (crashes, data loss, security holes, broken error handling). Report each finding with the \
                     file, the commit and a suggested fix. Do not change any code.",
                ),
                RunsIn::Main,
            )
        },
    },
    Template {
        id: "changelog",
        name: Text::Key("automations-template-changelog"),
        about: Text::Key("automations-template-changelog-about"),
        make: |_| {
            (
                Trigger::Schedule(Schedule::Weekly {
                    day: 5,
                    hour: 16,
                    minute: 0,
                }),
                ask(
                    // l10n: a prompt to an agent.
                    "Write a concise changelog of this repo covering the commits of the last 7 days, grouped into \
                     features, fixes and internal changes. Show it here; do not commit anything.",
                ),
                RunsIn::Main,
            )
        },
    },
    Template {
        id: "audit",
        name: Text::Key("automations-template-audit"),
        about: Text::Key("automations-template-audit-about"),
        make: |_| {
            (
                Trigger::Schedule(Schedule::Weekly {
                    day: 1,
                    hour: 10,
                    minute: 0,
                }),
                ask(
                    // l10n: a prompt to an agent.
                    "Audit this repo's dependencies: list outdated or vulnerable packages, what upgrading each one \
                     would involve, and which upgrades are safe to do now. Do not change any files.",
                ),
                RunsIn::Main,
            )
        },
    },
    Template {
        id: "main",
        name: Text::Key("automations-template-main"),
        about: Text::Key("automations-template-main-about"),
        make: |p| {
            (
                Trigger::BranchMoves {
                    repo: repo(p),
                    branch: None,
                },
                check(p),
                RunsIn::Main,
            )
        },
    },
    Template {
        id: "tests",
        name: Text::Key("automations-template-tests"),
        about: Text::Key("automations-template-tests-about"),
        make: |p| (Trigger::ByHand, check(p), RunsIn::Main),
    },
];

#[cfg(test)]
mod tests {
    use super::super::tests::project;
    use super::*;

    #[test]
    fn every_template_is_ready_to_save_in_a_project() {
        let mut p = project("/code/arakun");
        p.check = Some("make check".into());
        for t in TEMPLATES {
            let a = t.automation(&p);
            assert_eq!(a.validate(), Ok(()), "{}", a.name);
        }
    }

    #[test]
    fn templates_run_when_the_design_says() {
        let p = project("/code/arakun");
        let said: Vec<String> = TEMPLATES
            .iter()
            .map(|t| t.automation(&p))
            .map(|a| format!("{}: {}", a.name, a.trigger.describe()))
            .collect();
        assert_eq!(
            said,
            [
                "Morning brief: Weekdays at 09:00",
                "Fix failing checks: When checks fail on a pull request of yours",
                "Look over new pull requests: When a pull request is opened",
                "Find critical bugs: Weekdays at 09:00",
                "Weekly changelog: Fridays at 16:00",
                "Audit dependencies: Mondays at 10:00",
                "Keep up with main: When the default branch gets new commits",
                "Run the tests: By hand",
            ]
        );
    }
}
