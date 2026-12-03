//! The line at the top of the Session tab that names what the session's
//! task needs next, from what is known of it. The first rule that matches
//! wins, so a stuck pull request asks for its fix before anything else.

use super::*;
use crate::t;
use crate::ui::{Type, Typography as _};

/// The pull request as the line weighs it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PullFacts {
    pub merged: bool,
    pub closed: bool,
    pub draft: bool,
    pub conflicts: bool,
    pub failed: usize,
    pub running: usize,
    /// Review threads not marked resolved.
    pub threads: usize,
    /// Someone else opened it: the session reviews it.
    pub theirs: bool,
    /// Reading it in full failed: nothing is known to say, and the Pull
    /// request section says why.
    pub unreadable: bool,
}

impl PullFacts {
    /// A pull request not read in full yet: nothing to fix is known, so the
    /// line waits as it does while checks run.
    fn unread() -> Self {
        PullFacts {
            running: 1,
            ..Default::default()
        }
    }
}

/// What the line knows of the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Facts {
    /// The project's repository is on GitHub.
    pub github: bool,
    /// `gh` is installed and signed in, as far as anything read says.
    pub gh: bool,
    /// The agent is in a turn.
    pub working: bool,
    pub pull: Option<PullFacts>,
    /// Uncommitted changes, or commits a push would send.
    pub changes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    ConnectGitHub,
    ReviewWithAgent,
    Merged,
    Closed,
    FixConflicts,
    FixChecks(usize),
    AddressComments(usize),
    ChecksRunning,
    MarkReady,
    ReadyForReview,
    OpenPullRequest,
}

impl Step {
    /// Whether the line is a button that does it, or only says where things are.
    pub fn acts(self) -> bool {
        !matches!(
            self,
            Step::Merged | Step::Closed | Step::ChecksRunning | Step::ReadyForReview
        )
    }

    fn label(self) -> SharedString {
        match self {
            Step::ConnectGitHub => t!("session-pr-connect-github"),
            Step::ReviewWithAgent => t!("session-pr-review"),
            Step::Merged => t!("session-next-merged"),
            Step::Closed => t!("session-next-closed"),
            Step::FixConflicts => t!("session-next-conflicts"),
            Step::FixChecks(n) => t!("session-next-checks", count = n),
            Step::AddressComments(n) => t!("session-next-comments", count = n),
            Step::ChecksRunning => t!("session-next-checks-running"),
            Step::MarkReady => t!("session-pr-mark-ready"),
            Step::ReadyForReview => t!("session-next-ready"),
            Step::OpenPullRequest => t!("session-next-open-pr"),
        }
    }
}

/// What the session's task needs next; None when nothing does.
pub(super) fn next_step(f: &Facts) -> Option<Step> {
    if !f.github {
        return None;
    }
    if !f.gh {
        return Some(Step::ConnectGitHub);
    }
    if let Some(p) = f.pull
        && p.theirs
        && !p.merged
        && !p.closed
    {
        return Some(Step::ReviewWithAgent);
    }
    if f.pull.is_some_and(|p| p.unreadable) {
        return None;
    }
    // A fix offered mid-turn would start a second one on the same files.
    if f.working {
        return None;
    }
    let Some(p) = f.pull else {
        return f.changes.then_some(Step::OpenPullRequest);
    };
    Some(if p.merged {
        Step::Merged
    } else if p.closed {
        Step::Closed
    } else if p.conflicts {
        Step::FixConflicts
    } else if p.failed > 0 {
        Step::FixChecks(p.failed)
    } else if p.threads > 0 {
        Step::AddressComments(p.threads)
    } else if p.running > 0 {
        Step::ChecksRunning
    } else if p.draft {
        Step::MarkReady
    } else {
        Step::ReadyForReview
    })
}

impl Shell {
    /// The facts of the session on screen and, when it was read, its pull
    /// request in full.
    fn next_step_facts(
        &self,
        card: Option<(&str, u64)>,
        cx: &App,
    ) -> (Facts, Option<std::sync::Arc<super::panel_pr::PrFacts>>) {
        let env = self.env();
        let working = self
            .active_session_id()
            .and_then(|id| env.session_index(&id))
            .is_some_and(|i| env.sessions[i].status == Status::Working);
        let read = card.and_then(|(repo, n)| self.pr_reads.get(repo, n).cloned());
        let signed_out = matches!(read, Some(super::panel_pr::PrRead::SignedOut));
        let full = match &read {
            Some(super::panel_pr::PrRead::Ready(f)) => Some(f.clone()),
            _ => None,
        };
        let pull = card.map(|_| match &full {
            Some(f) => PullFacts {
                merged: f.pull.merged(),
                closed: f.pull.state == "CLOSED",
                draft: f.pull.is_draft,
                conflicts: f.conflicts,
                failed: f.failed,
                running: f.running,
                threads: f.threads,
                theirs: !self.authored(f, cx),
                unreadable: false,
            },
            None if matches!(read, Some(super::panel_pr::PrRead::Failed(_))) => PullFacts {
                unreadable: true,
                ..Default::default()
            },
            None => PullFacts::unread(),
        });
        let out = Facts {
            github: env.sync.github,
            gh: env.sync.gh && !signed_out,
            working,
            pull,
            changes: !env.changes.is_empty() || env.sync.ahead > 0,
        };
        (out, full)
    }

    /// The line at the top of the Session tab; None when nothing is next.
    pub(super) fn render_next_step(
        &self,
        card: Option<(&str, u64)>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The line needs the full read even while the Pull request section
        // is folded and asks for none.
        if let Some((repo, n)) = card
            && self.pr_reads.wants(&(repo.to_string(), n))
        {
            let shell = cx.entity().downgrade();
            let repo = repo.to_string();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |this, cx| this.ensure_pr_read(&repo, n, false, cx));
            });
        }
        let (facts, pull) = self.next_step_facts(card, cx);
        let step = next_step(&facts)?;
        let row = div()
            .flex()
            .items_center()
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(6.));
        if !step.acts() {
            return Some(
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(step.label()),
                )
                .into_any_element(),
            );
        }
        let marking =
            card.is_some_and(|(r, n)| self.pr_reads.marking.as_ref() == Some(&(r.to_string(), n)));
        let button = ui::button(
            "session-next-step",
            step.label(),
            ui::ButtonKind::Primary,
            !(step == Step::MarkReady && marking),
        )
        .h(px(26.))
        .on_click(cx.listener(move |this, _, window, cx| {
            let pull = pull.clone();
            match (step, pull) {
                (Step::ConnectGitHub, _) => this.sign_in_to_github(window, cx),
                (Step::OpenPullRequest, _) => this.git_pull_request(window, cx),
                (Step::ReviewWithAgent, Some(f)) => this.review_here(&f, window, cx),
                (Step::FixConflicts, Some(f)) => this.fix_conflicts_here(&f, window, cx),
                (Step::FixChecks(_), Some(f)) => this.fix_checks_here(&f, window, cx),
                (Step::AddressComments(_), Some(f)) => this.address_comments_here(&f, window, cx),
                (Step::MarkReady, Some(f)) => this.mark_ready_here(&f, cx),
                _ => {}
            }
        }));
        Some(row.child(button).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            github: true,
            gh: true,
            ..Default::default()
        }
    }

    fn with(pull: PullFacts) -> Facts {
        Facts {
            pull: Some(pull),
            ..facts()
        }
    }

    #[test]
    fn changes_without_a_pull_request_ask_for_one() {
        let f = Facts {
            changes: true,
            ..facts()
        };
        assert_eq!(next_step(&f), Some(Step::OpenPullRequest));
        assert_eq!(next_step(&facts()), None, "nothing to open yet");
    }

    #[test]
    fn failed_checks_ask_for_a_fix() {
        let f = with(PullFacts {
            failed: 2,
            draft: true,
            ..Default::default()
        });
        assert_eq!(next_step(&f), Some(Step::FixChecks(2)));
    }

    #[test]
    fn a_clean_draft_is_marked_ready() {
        let f = with(PullFacts {
            draft: true,
            ..Default::default()
        });
        assert_eq!(next_step(&f), Some(Step::MarkReady));
        assert_eq!(
            next_step(&with(PullFacts::default())),
            Some(Step::ReadyForReview)
        );
    }

    #[test]
    fn a_running_agent_is_left_alone() {
        let f = Facts {
            working: true,
            ..with(PullFacts {
                failed: 1,
                ..Default::default()
            })
        };
        assert_eq!(next_step(&f), None);
    }

    #[test]
    fn running_checks_are_only_said() {
        let f = with(PullFacts {
            running: 3,
            draft: true,
            ..Default::default()
        });
        assert_eq!(next_step(&f), Some(Step::ChecksRunning));
        assert!(!Step::ChecksRunning.acts());
    }

    #[test]
    fn conflicts_come_before_checks_and_comments() {
        let f = with(PullFacts {
            conflicts: true,
            failed: 1,
            threads: 2,
            ..Default::default()
        });
        assert_eq!(next_step(&f), Some(Step::FixConflicts));
        let f = with(PullFacts {
            threads: 2,
            ..Default::default()
        });
        assert_eq!(next_step(&f), Some(Step::AddressComments(2)));
    }

    #[test]
    fn a_pull_request_that_could_not_be_read_gets_no_line() {
        let f = with(PullFacts {
            unreadable: true,
            ..Default::default()
        });
        assert_eq!(next_step(&f), None);
    }

    #[test]
    fn merged_and_closed_offer_nothing() {
        let merged = with(PullFacts {
            merged: true,
            failed: 1,
            ..Default::default()
        });
        assert_eq!(next_step(&merged), Some(Step::Merged));
        assert!(!Step::Merged.acts());
        let closed = with(PullFacts {
            closed: true,
            ..Default::default()
        });
        assert_eq!(next_step(&closed), Some(Step::Closed));
    }

    #[test]
    fn someone_elses_pull_request_is_reviewed() {
        let f = with(PullFacts {
            theirs: true,
            failed: 4,
            ..Default::default()
        });
        assert_eq!(next_step(&f), Some(Step::ReviewWithAgent));
    }

    #[test]
    fn without_github_there_is_no_line_and_signed_out_asks_to_connect() {
        let f = Facts {
            github: false,
            changes: true,
            ..facts()
        };
        assert_eq!(next_step(&f), None);
        let f = Facts {
            gh: false,
            ..facts()
        };
        assert_eq!(next_step(&f), Some(Step::ConnectGitHub));
    }
}
