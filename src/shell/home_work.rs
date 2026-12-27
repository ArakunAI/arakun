//! The start screen's work lists: the issues assigned to the person (in
//! Linear, and in the project's GitHub repository), and their open pull
//! requests that no session works on. Picking an issue starts a session on
//! its own branch, linked to it.

use std::time::{Duration, Instant};

use super::*;
use crate::github::pr::{self, ItemKind, ItemRef};
use crate::issue_link::{IssueLink, IssueRef};
use crate::t;
use crate::ui::Type;

/// The assigned Linear issues are read again once this old...
const STALE: Duration = Duration::from_secs(5 * 60);
/// ...and never more often than this, as the Linear tab does.
const GAP: Duration = Duration::from_secs(30);
/// Rows each list shows before "Show all".
const ROWS: usize = 5;

/// A row of the issue list.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct HomeIssue {
    pub issue: IssueRef,
    pub title: String,
    pub state: String,
    /// Unix seconds of its last change, for the order.
    pub updated: u64,
}

#[derive(Default)]
pub(super) struct HomeWork {
    linear: Option<(Instant, Vec<crate::linear::issues::Issue>)>,
    read_at: Option<Instant>,
    reading: bool,
    pub all_issues: bool,
    pub all_pulls: bool,
}

impl HomeWork {
    fn wants_read(&self, now: Instant) -> bool {
        !self.reading
            && self.read_at.is_none_or(|at| now.duration_since(at) >= GAP)
            && self
                .linear
                .as_ref()
                .is_none_or(|(at, _)| now.duration_since(*at) >= STALE)
    }
}

/// Linear's and GitHub's rows as one list, the most recently changed first.
fn merged(mut rows: Vec<HomeIssue>) -> Vec<HomeIssue> {
    rows.sort_by_key(|r| std::cmp::Reverse(r.updated));
    rows
}

/// The branch a session on a GitHub issue works on.
fn github_branch(number: u64) -> String {
    format!("issue/{number}")
}

impl Shell {
    fn ensure_home_issues(&mut self, cx: &mut Context<Self>) {
        if !self.home_work.wants_read(Instant::now()) {
            return;
        }
        self.home_work.reading = true;
        self.home_work.read_at = Some(Instant::now());
        cx.spawn(async move |this, cx| {
            let issues = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    crate::linear::sessions()
                        .iter()
                        .filter_map(|s| crate::linear::issues::assigned(s).ok())
                        .flat_map(|a| a.issues)
                        .collect::<Vec<_>>()
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.home_work.reading = false;
                this.home_work.linear = Some((Instant::now(), issues));
                cx.notify();
            });
        })
        .detach();
    }

    /// The issues assigned to the person: every Linear one, and the GitHub
    /// ones of the project's repository.
    fn home_issues(&self, cx: &App) -> Vec<HomeIssue> {
        let mut rows: Vec<HomeIssue> = self
            .home_work
            .linear
            .iter()
            .flat_map(|(_, issues)| issues.iter())
            .map(|i| HomeIssue {
                issue: IssueRef::Linear {
                    id: i.identifier.clone(),
                },
                title: i.title.clone(),
                state: i.state.clone(),
                updated: i.updated_at,
            })
            .collect();
        if let Some(repo) = self.repo_slugs.get(&self.project().path).cloned().flatten() {
            let github = self.github.read(cx);
            rows.extend(
                github
                    .queue()
                    .group(crate::github::queue::Group::Issues)
                    .filter_map(|(e, _)| {
                        let item = e.item.as_ref()?;
                        (item.kind == ItemKind::Issue && item.repo.eq_ignore_ascii_case(&repo))
                            .then(|| HomeIssue {
                                issue: IssueRef::GitHub {
                                    repo: item.repo.clone(),
                                    number: item.number,
                                },
                                title: e.title.clone(),
                                state: t!("session-issue-open").to_string(),
                                updated: e.updated(),
                            })
                    }),
            );
        }
        merged(rows)
    }

    /// The person's open pull requests in the project's repository that no
    /// environment of the project is on.
    fn home_pulls(&self, cx: &App) -> Vec<(ItemRef, String)> {
        let Some(repo) = self.repo_slugs.get(&self.project().path).cloned().flatten() else {
            return Vec::new();
        };
        let taken: Vec<u64> = self
            .project()
            .environments
            .iter()
            .filter_map(|e| e.pr.as_ref().map(|p| p.number))
            .collect();
        self.github
            .read(cx)
            .queue()
            .group(crate::github::queue::Group::Yours)
            .filter_map(|(e, _)| {
                let item = e.item.clone()?;
                (item.kind == ItemKind::Pull
                    && item.repo.eq_ignore_ascii_case(&repo)
                    && !taken.contains(&item.number))
                .then(|| (item, e.title.clone()))
            })
            .collect()
    }

    /// Starts a session on `issue` in the project on screen, on the issue's
    /// own branch, linked to it.
    fn start_on_issue(
        &mut self,
        issue: IssueRef,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project().path.clone();
        match issue.clone() {
            IssueRef::GitHub { repo, number } => {
                let item = ItemRef {
                    repo,
                    number,
                    kind: ItemKind::Issue,
                };
                let prompt = pr::issue_prompt(&item, &title);
                self.start_linked(
                    project,
                    github_branch(number),
                    issue,
                    title,
                    prompt,
                    window,
                    cx,
                );
            }
            IssueRef::Linear { id } => {
                let sessions = crate::linear::sessions();
                cx.spawn_in(window, async move |this, cx| {
                    let read = cx
                        .background_spawn(crate::guard::task(async move {
                            let mut last = Err(crate::linear::ApiError::SignedOut);
                            for s in &sessions {
                                last = crate::linear::issues::detail(s, &id, None, None);
                                if last.is_ok() {
                                    break;
                                }
                            }
                            last
                        }))
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| match read {
                        Ok(d) => {
                            let branch = crate::linear::prompt::branch(&d);
                            let title = crate::linear::prompt::title(&d);
                            let prompt = crate::linear::prompt::work(&d);
                            this.start_linked(project, branch, issue, title, prompt, window, cx);
                            crate::telemetry::count(
                                crate::telemetry::Counter::LinearSessionStarted,
                            );
                            crate::telemetry::first_use(crate::telemetry::Feature::Linear);
                        }
                        Err(e) => this.notify(
                            crate::island::AlertKind::Failure,
                            &t!("home-issue-start-failed"),
                            &e.message(),
                            None,
                            cx,
                        ),
                    });
                })
                .detach();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_linked(
        &mut self,
        project: std::path::PathBuf,
        branch: String,
        issue: IssueRef,
        title: String,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.env_on_branch(
            &project,
            &branch,
            window,
            cx,
            move |this, made, window, cx| {
                let path = match made {
                    Ok(path) => path,
                    Err(e) => {
                        this.notify(
                            crate::island::AlertKind::Failure,
                            &t!("home-issue-start-failed"),
                            &e,
                            None,
                            cx,
                        );
                        return;
                    }
                };
                let agent = this.env().agent;
                if let Some(id) =
                    this.start_session_in(&path, agent, title.into(), prompt, true, window, cx)
                    && let Some(s) = this.session_mut(&path, &id)
                {
                    s.issue = Some(IssueLink::start(issue));
                    this.save(cx);
                }
            },
        );
    }

    /// Whether the repository of the project on screen still has to be read,
    /// and nothing reads it: this is asked on every frame.
    fn wants_repo_slug(&self) -> bool {
        !self.repo_slugs_read.running() && !self.repo_slugs.contains_key(&self.project().path)
    }

    /// The start screen's lists; None when there is nothing to list.
    pub(super) fn render_home_work(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.home_work.wants_read(Instant::now()) || self.wants_repo_slug() {
            let shell = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = shell.update(cx, |this, cx| {
                    this.ensure_home_issues(cx);
                    if this.wants_repo_slug() {
                        this.read_repo_slugs(cx);
                    }
                });
            });
        }
        let issues = self.home_issues(cx);
        let pulls = self.home_pulls(cx);
        if issues.is_empty() && pulls.is_empty() {
            return None;
        }
        let heading = |text: SharedString| {
            div()
                .px(crate::ui::sp(10.))
                .pt(crate::ui::sp(12.))
                .pb(crate::ui::sp(4.))
                .child(ui::text(
                    Type::Overline,
                    theme::text_muted(),
                    text.to_uppercase(),
                ))
        };
        let row = |id: (&'static str, usize), key: SharedString, title: String, note: String| {
            let name = format!("{key} {title}");
            div()
                .id(id)
                .map(|d| ui::labelled(d, gpui::Role::Button, name))
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(28.))
                .px(crate::ui::sp(10.))
                .rounded(crate::ui::rad(ui::RADIUS))
                .cursor_pointer()
                .hover(|d| d.bg(theme::fill_hover()))
                .child(ui::text(Type::Label, theme::text_subtle(), key))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(title),
                )
                .child(ui::text(Type::Caption, theme::text_faint(), note))
        };
        let more = |id: &'static str, all: bool, n: usize| {
            ui::button(
                id,
                if all {
                    t!("session-artifacts-fewer")
                } else {
                    t!("session-artifacts-show-all", count = n)
                },
                ui::ButtonKind::Ghost,
                true,
            )
            .h(px(24.))
        };
        let (all_i, all_p) = (self.home_work.all_issues, self.home_work.all_pulls);
        let (ni, np) = (issues.len(), pulls.len());
        let mut list = div().flex().flex_col().gap(crate::ui::sp(1.));
        if !issues.is_empty() {
            list = list.child(heading(t!("home-issues-title")));
            for (i, h) in issues
                .into_iter()
                .take(if all_i { ni } else { ROWS })
                .enumerate()
            {
                let (issue, title) = (h.issue.clone(), h.title.clone());
                list = list.child(
                    row(("home-issue", i), h.issue.key(), h.title, h.state)
                        .tooltip(ui::tip_text(t!("home-issue-start-tip")))
                        // action: none, starts work on this row's own issue.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_on_issue(issue.clone(), title.clone(), window, cx)
                        })),
                );
            }
            if ni > ROWS {
                list = list.child(div().px(crate::ui::sp(4.)).child(
                    // action: none, folds or unfolds this list.
                    more("home-issues-more", all_i, ni).on_click(cx.listener(|this, _, _, cx| {
                        this.home_work.all_issues = !this.home_work.all_issues;
                        cx.notify();
                    })),
                ));
            }
        }
        if !pulls.is_empty() {
            list = list.child(heading(t!("home-pulls-title")));
            for (i, (item, title)) in pulls
                .into_iter()
                .take(if all_p { np } else { ROWS })
                .enumerate()
            {
                let url = item.url();
                list = list.child(
                    row(
                        ("home-pull", i),
                        format!("#{}", item.number).into(),
                        title,
                        String::new(),
                    )
                    .tooltip(ui::tip_text(t!("subagents-open-pr")))
                    // action: none, opens this row's own pull request.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_url(url.clone(), window, cx)
                    })),
                );
            }
            if np > ROWS {
                list = list.child(div().px(crate::ui::sp(4.)).child(
                    // action: none, folds or unfolds this list.
                    more("home-pulls-more", all_p, np).on_click(cx.listener(|this, _, _, cx| {
                        this.home_work.all_pulls = !this.home_work.all_pulls;
                        cx.notify();
                    })),
                ));
            }
        }
        Some(list.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, updated: u64) -> HomeIssue {
        HomeIssue {
            issue: IssueRef::Linear { id: id.into() },
            title: String::new(),
            state: String::new(),
            updated,
        }
    }

    #[test]
    fn the_most_recently_changed_issue_comes_first() {
        let got = merged(vec![row("A-1", 10), row("A-2", 30), row("A-3", 20)]);
        let ids: Vec<String> = got.iter().map(|h| h.issue.key().to_string()).collect();
        assert_eq!(ids, ["A-2", "A-3", "A-1"]);
    }

    #[test]
    fn assigned_issues_are_read_at_most_every_half_minute_and_kept_five() {
        let now = Instant::now();
        let mut w = HomeWork::default();
        assert!(w.wants_read(now));
        w.read_at = Some(now);
        w.linear = Some((now, Vec::new()));
        assert!(!w.wants_read(now + GAP), "fresh");
        assert!(w.wants_read(now + STALE));
        w.reading = true;
        assert!(!w.wants_read(now + STALE), "one read at a time");
    }

    #[test]
    fn a_github_issue_gets_a_branch_of_its_own() {
        assert_eq!(github_branch(12), "issue/12");
    }
}
