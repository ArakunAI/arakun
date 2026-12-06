//! What the Session tab knows of a session's pull request beyond the card:
//! its failed checks, open review threads, conflicts and author, read in
//! full with `gh` at most once a minute, and the actions that act on it.
//! Fixes and reviews go to the session on screen, on the pull request's branch.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::github::pr::{self, ItemKind, ItemRef, Pull};
use crate::t;

/// The pull request is read again once this old.
const FRESH: Duration = Duration::from_secs(60);

/// A full read of a pull request, as the panel needs it.
pub(super) struct PrFacts {
    pub item: ItemRef,
    pub pull: Pull,
    pub failed: usize,
    pub running: usize,
    /// Review threads not marked resolved.
    pub threads: usize,
    pub conflicts: bool,
    /// The GitHub Actions runs behind the failed checks.
    pub failed_runs: Vec<u64>,
}

impl PrFacts {
    /// `host` is the host `gh` talks to: only its runs can be started again.
    fn from_pull(item: ItemRef, pull: Pull, host: &str) -> Self {
        let checks = pr::checks_summary(&pull);
        // As the GitHub tab does: a run with a check still going can't be
        // started again yet.
        let failed_runs = pr::rerunnable(&checks, &item.repo, host);
        PrFacts {
            failed: checks.failed,
            running: checks.running,
            threads: pr::open_threads(&pull).len(),
            conflicts: pull.mergeable == "CONFLICTING",
            failed_runs,
            item,
            pull,
        }
    }
}

/// One read: what it found, or why it found nothing.
#[derive(Clone)]
pub(super) enum PrRead {
    Ready(Arc<PrFacts>),
    SignedOut,
    Failed(String),
}

#[derive(Default)]
pub(super) struct PrReads {
    reads: HashMap<(String, u64), (Instant, PrRead)>,
    reading: std::collections::HashSet<(String, u64)>,
    /// The pull request being marked ready, until its next read lands.
    pub marking: Option<(String, u64)>,
    /// Why the last Mark ready failed, for the pull request it was for.
    pub mark_failed: Option<((String, u64), String)>,
    /// Marked ready, waiting for a read started after it: a read already
    /// under way when it landed still says draft.
    marked: std::collections::HashSet<(String, u64)>,
}

impl PrReads {
    pub fn get(&self, repo: &str, number: u64) -> Option<&PrRead> {
        self.reads.get(&(repo.to_string(), number)).map(|(_, r)| r)
    }

    /// Whether the pull request should be read (again).
    pub fn wants(&self, key: &(String, u64)) -> bool {
        !self.reading.contains(key)
            && self
                .reads
                .get(key)
                .is_none_or(|(at, _)| at.elapsed() >= FRESH)
    }
}

impl Shell {
    /// Reads the pull request `repo`#`number` unless a fresh read is known.
    pub(super) fn ensure_pr_read(
        &mut self,
        repo: &str,
        number: u64,
        again: bool,
        cx: &mut Context<Self>,
    ) {
        let key = (repo.to_string(), number);
        if !again && !self.pr_reads.wants(&key) || self.pr_reads.reading.contains(&key) {
            return;
        }
        self.pr_reads.reading.insert(key.clone());
        // This read starts after the pull request was marked ready, so it
        // is the one that can say it is.
        let settles_marking = self.pr_reads.marked.remove(&key);
        let item = ItemRef {
            repo: repo.to_string(),
            number,
            kind: ItemKind::Pull,
        };
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(crate::guard::task_or(
                    async move {
                        match pr::fetch_pull(&item) {
                            Ok(pull) => PrRead::Ready(Arc::new(PrFacts::from_pull(
                                item,
                                pull,
                                &pr::gh_host(),
                            ))),
                            Err(
                                crate::github::Problem::SignedOut | crate::github::Problem::NoGh,
                            ) => PrRead::SignedOut,
                            Err(e) => PrRead::Failed(e.text()),
                        }
                    },
                    |p| PrRead::Failed(p.to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pr_reads.reading.remove(&key);
                if settles_marking && this.pr_reads.marking.as_ref() == Some(&key) {
                    this.pr_reads.marking = None;
                }
                let stale = this.pr_reads.marked.contains(&key);
                this.pr_reads
                    .reads
                    .insert(key.clone(), (Instant::now(), read));
                if stale {
                    this.ensure_pr_read(&key.0, key.1, true, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends a prompt to the session on screen, which has the pull request's
    /// branch checked out.
    fn ask_session(&mut self, prompt: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_session_id() else {
            return;
        };
        let env_path = self.env().path.clone();
        self.send_to_session(&env_path, &id, prompt, window, cx);
    }

    pub(super) fn fix_checks_here(
        &mut self,
        facts: &PrFacts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let summary = pr::checks_summary(&facts.pull);
        let failed: Vec<_> = summary
            .checks
            .iter()
            .filter(|c| c.state == pr::CheckState::Failed)
            .map(|c| (c, None))
            .collect();
        let prompt = pr::fix_checks_prompt(&facts.item, &facts.pull.title, &facts.pull, &failed);
        self.ask_session(prompt, window, cx);
    }

    pub(super) fn fix_conflicts_here(
        &mut self,
        facts: &PrFacts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = pr::conflicts_prompt(&facts.item, &facts.pull.title, &facts.pull);
        self.ask_session(prompt, window, cx);
    }

    pub(super) fn address_comments_here(
        &mut self,
        facts: &PrFacts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = pr::open_threads(&facts.pull);
        let prompt = pr::comments_prompt(&facts.item, &facts.pull.title, &facts.pull, &open);
        self.ask_session(prompt, window, cx);
    }

    pub(super) fn review_here(
        &mut self,
        facts: &PrFacts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = pr::review_prompt(&facts.item, &facts.pull.title);
        self.ask_session(prompt, window, cx);
    }

    pub(super) fn rerun_failed_here(&mut self, facts: &PrFacts, cx: &mut Context<Self>) {
        let (item, runs) = (facts.item.clone(), facts.failed_runs.clone());
        let key = (item.repo.clone(), item.number);
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(crate::guard::task(
                    async move { pr::rerun_failed(&item, &runs) },
                ))
                .await;
            let _ = this.update(cx, |this, cx| match done {
                Ok(()) => this.ensure_pr_read(&key.0, key.1, true, cx),
                Err(e) => this.notify(
                    crate::island::AlertKind::Failure,
                    &t!("session-pr-rerun-failed"),
                    &e.text(),
                    None,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Marks the draft ready. The section shows it pending until the next
    /// read lands, so it is never offered twice.
    pub(super) fn mark_ready_here(&mut self, facts: &PrFacts, cx: &mut Context<Self>) {
        let item = facts.item.clone();
        let key = (item.repo.clone(), item.number);
        if self.pr_reads.marking.as_ref() == Some(&key) {
            return;
        }
        self.pr_reads.marking = Some(key.clone());
        self.pr_reads.mark_failed = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(crate::guard::task(async move { pr::mark_ready(&item) }))
                .await;
            let _ = this.update(cx, |this, cx| match done {
                Ok(()) => {
                    this.pr_reads.marked.insert(key.clone());
                    this.ensure_pr_read(&key.0, key.1, true, cx);
                }
                Err(e) => {
                    this.pr_reads.marking = None;
                    this.pr_reads.mark_failed = Some((key, e.text()));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Whether the person signed in to `gh` opened the pull request; true
    /// while the login is not known yet.
    pub(super) fn authored(&self, facts: &PrFacts, cx: &App) -> bool {
        self.github
            .read(cx)
            .me()
            .is_none_or(|me| me.eq_ignore_ascii_case(&facts.pull.author.login))
    }

    /// The pull request card's actions and what they need to say: a fix for
    /// each thing that wants one, Mark ready for a clean draft, or a way to
    /// sign in or read again.
    pub(super) fn pr_actions(
        &self,
        repo: &str,
        number: u64,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = (repo.to_string(), number);
        if self.pr_reads.wants(&key) {
            let shell = cx.entity().downgrade();
            let (repo, n) = key.clone();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |this, cx| this.ensure_pr_read(&repo, n, false, cx));
            });
        }
        let button = |id: &'static str, label: SharedString| {
            ui::button(id, label, ui::ButtonKind::Outline, true).h(px(24.))
        };
        let row = || {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(crate::ui::sp(4.))
        };
        match self.pr_reads.get(repo, number)?.clone() {
            PrRead::SignedOut => Some(
                row()
                    .child(
                        button("session-pr-connect", t!("session-pr-connect-github")).on_click(
                            cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.sign_in_to_github(window, cx);
                            }),
                        ),
                    )
                    .into_any_element(),
            ),
            PrRead::Failed(why) => {
                let (r, n) = key.clone();
                Some(
                    row()
                        .child(ui::text(
                            crate::ui::Type::Caption,
                            theme::text_subtle(),
                            t!("session-pr-read-failed", error = why),
                        ))
                        .child(
                            button("session-pr-retry", t!("session-issue-retry")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.ensure_pr_read(&r, n, true, cx);
                                }),
                            ),
                        )
                        .into_any_element(),
                )
            }
            PrRead::Ready(facts) => {
                let mine = self.authored(&facts, cx);
                let open = facts.pull.open();
                let marking = self.pr_reads.marking.as_ref() == Some(&key);
                let mark_failed = self
                    .pr_reads
                    .mark_failed
                    .as_ref()
                    .filter(|(k, _)| *k == key)
                    .map(|(_, e)| e.clone());
                let clean = facts.failed == 0 && facts.running == 0 && facts.threads == 0;
                let mut d = row();
                if open && !facts.failed_runs.is_empty() {
                    let f = facts.clone();
                    d = d.child(button("session-pr-rerun", t!("session-pr-rerun")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.rerun_failed_here(&f, cx);
                        }),
                    ));
                }
                if open && mine && facts.failed > 0 {
                    let f = facts.clone();
                    d = d.child(
                        button("session-pr-fix-checks", t!("session-pr-fix-checks")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.fix_checks_here(&f, window, cx);
                            }),
                        ),
                    );
                }
                if open && mine && facts.conflicts {
                    let f = facts.clone();
                    d = d.child(
                        button("session-pr-fix-conflicts", t!("session-pr-fix-conflicts"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.fix_conflicts_here(&f, window, cx);
                            })),
                    );
                }
                if open && mine && facts.threads > 0 {
                    let f = facts.clone();
                    d = d.child(
                        button(
                            "session-pr-address",
                            t!("session-pr-address", count = facts.threads),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.address_comments_here(&f, window, cx);
                            },
                        )),
                    );
                }
                if open && mine && facts.pull.is_draft && clean {
                    let f = facts.clone();
                    d = d.child(
                        ui::button(
                            "session-pr-mark-ready",
                            if marking {
                                t!("session-pr-marking-ready")
                            } else {
                                t!("session-pr-mark-ready")
                            },
                            ui::ButtonKind::Primary,
                            !marking,
                        )
                        .h(px(24.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.mark_ready_here(&f, cx);
                        })),
                    );
                }
                if open && !mine {
                    let f = facts.clone();
                    d = d.child(
                        button("session-pr-review", t!("session-pr-review")).on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.review_here(&f, window, cx);
                            },
                        )),
                    );
                }
                let d = d.when_some(mark_failed, |d, e| {
                    d.child(ui::text(
                        crate::ui::Type::Caption,
                        theme::error().into(),
                        t!("session-pr-mark-ready-failed", error = e),
                    ))
                });
                Some(d.into_any_element())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, conclusion: &str, url: &str) -> pr::Check {
        pr::Check {
            name: name.into(),
            status: "COMPLETED".into(),
            conclusion: conclusion.into(),
            details_url: url.into(),
            ..Default::default()
        }
    }

    #[test]
    fn facts_count_failed_checks_and_name_their_runs_once() {
        let item = ItemRef {
            repo: "o/r".into(),
            number: 7,
            kind: ItemKind::Pull,
        };
        let pull = Pull {
            mergeable: "CONFLICTING".into(),
            status_check_rollup: vec![
                check(
                    "clippy",
                    "FAILURE",
                    "https://github.com/o/r/actions/runs/11/job/1",
                ),
                check(
                    "test",
                    "FAILURE",
                    "https://github.com/o/r/actions/runs/11/job/2",
                ),
                check(
                    "fmt",
                    "SUCCESS",
                    "https://github.com/o/r/actions/runs/12/job/3",
                ),
                check(
                    "other",
                    "FAILURE",
                    "https://github.com/x/y/actions/runs/99/job/4",
                ),
            ],
            ..Default::default()
        };
        let f = PrFacts::from_pull(item, pull, "github.com");
        assert_eq!((f.failed, f.running), (3, 0));
        assert_eq!(
            f.failed_runs,
            [11],
            "only this repository's runs, once each"
        );
        assert!(f.conflicts);
        assert_eq!(f.threads, 0);
    }

    #[test]
    fn a_run_with_a_check_still_going_is_not_run_again() {
        let item = ItemRef {
            repo: "o/r".into(),
            number: 7,
            kind: ItemKind::Pull,
        };
        let running = pr::Check {
            name: "slow".into(),
            status: "IN_PROGRESS".into(),
            details_url: "https://github.com/o/r/actions/runs/13/job/6".into(),
            ..Default::default()
        };
        let pull = Pull {
            status_check_rollup: vec![
                check(
                    "lint",
                    "FAILURE",
                    "https://github.com/o/r/actions/runs/13/job/5",
                ),
                running,
                check(
                    "test",
                    "FAILURE",
                    "https://github.com/o/r/actions/runs/14/job/7",
                ),
            ],
            ..Default::default()
        };
        let f = PrFacts::from_pull(item, pull, "github.com");
        assert_eq!(f.failed_runs, [14]);
    }
}
