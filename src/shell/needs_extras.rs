//! Needs you rows that are no session's: a pull request whose review is
//! asked of the person, a project whose default branch's checks failed, and a
//! program in a dock terminal that waits on the person.
//! Both kinds show in the tree and in the classic Active list. Here too:
//! what the user dismissed from Needs you, and when it comes back.

use super::session_tree::RowState;
use super::*;
use crate::github::pr::{self, ItemKind, ItemRef};
use crate::t;
use crate::ui::Type;
use std::collections::HashSet;

/// A Needs you row with no session of its own.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Extra {
    /// A pull request whose review is asked of the person.
    Review { item: ItemRef, title: String },
    /// More review requests than Needs you lists one by one: the rest.
    MoreReviews(Vec<ItemRef>),
    /// The default branch of project `project` failed its checks.
    RedBranch {
        project: usize,
        name: SharedString,
        branch: String,
        run: u64,
    },
    /// A program in dock terminal `number` of the environment at `env` waits
    /// on the person since `since` (OSC 7501).
    Terminal {
        env: std::path::PathBuf,
        number: usize,
        /// What it asks, else the terminal's title.
        title: String,
        place: SharedString,
        since: u64,
    },
}

/// `extras` as rows of the rail, each by its own key.
pub(super) fn rail_rows(extras: Vec<Extra>) -> impl Iterator<Item = (SharedString, RailRow)> {
    extras.into_iter().enumerate().map(|(i, extra)| {
        let key = match &extra {
            Extra::Review { item, .. } => format!("review-{}-{}", item.repo, item.number),
            Extra::MoreReviews(_) => "more-reviews".into(),
            Extra::RedBranch { name, .. } => format!("red-branch-{name}"),
            Extra::Terminal { env, number, .. } => {
                format!("terminal-{}-{number}", env.display())
            }
        };
        (key.into(), RailRow::Extra(i, extra))
    })
}

/// A Needs you row the user dismissed, as it was then. The same row in
/// another state is a new one and shows again.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Dismissal {
    /// Comes back when the session's state or last activity changes.
    Session {
        id: SharedString,
        state: RowState,
        updated: u64,
    },
    /// Stays away while the review is still asked.
    Review(ItemRef),
    /// Comes back when a newer run fails.
    RedBranch {
        path: std::path::PathBuf,
        branch: String,
        run: u64,
    },
    /// Comes back when the program's state changes.
    Terminal {
        env: std::path::PathBuf,
        number: usize,
        since: u64,
    },
}

impl Dismissal {
    pub(super) fn session(id: &SharedString, state: RowState, updated: u64) -> Self {
        Self::Session {
            id: id.clone(),
            state,
            updated,
        }
    }
}

/// The branches a project's default may be: the one it starts environments
/// from when set, else the usual names of origin's default.
fn default_branches(base: Option<&str>) -> Vec<String> {
    match base {
        Some(b) => vec![crate::git::base_branch_name(b).to_string()],
        None => vec!["main".into(), "master".into()],
    }
}

/// Review requests one by one up to [`REVIEWS_SHOWN`], then one row that
/// counts the rest: a busy reviewer's queue would push the sessions that
/// wait out of sight.
fn fold_reviews(mut reviews: Vec<Extra>) -> Vec<Extra> {
    if reviews.len() > REVIEWS_SHOWN {
        let rest = reviews
            .split_off(REVIEWS_SHOWN)
            .into_iter()
            .filter_map(|e| match e {
                Extra::Review { item, .. } => Some(item),
                _ => None,
            })
            .collect();
        reviews.push(Extra::MoreReviews(rest));
    }
    reviews
}

/// Review requests Needs you lists one by one.
const REVIEWS_SHOWN: usize = 3;

/// Forgets the dismissals that match no row as it is now. A row that left
/// Needs you, or changed, and comes back is a new one, even in the state it
/// was dismissed in: checks that pass and fail again, a review asked again.
fn forget_changed(dismissed: &mut HashSet<Dismissal>, live: &HashSet<Dismissal>) {
    dismissed.retain(|d| live.contains(d));
}

/// The failed run that speaks for `repo`'s default branch, if any.
fn red_run(repo: &ci::Repo, base: Option<&str>) -> Option<(String, u64)> {
    default_branches(base).into_iter().find_map(|branch| {
        let (state, run) = repo.branch_state(&branch)?;
        (state == ci::State::Failed).then_some((branch, run.id))
    })
}

impl Shell {
    /// The dock terminals whose program waits on the person, with what it asks.
    fn waiting_programs(&self, cx: &App) -> Vec<Extra> {
        let mut out = Vec::new();
        for env in self.projects.iter().flat_map(|p| &p.environments) {
            for tab in &env.terminals {
                let Some((record, since)) = &tab.program else {
                    continue;
                };
                if tab.program_status() != Some(Status::NeedsInput) {
                    continue;
                }
                let title = record
                    .msg
                    .clone()
                    .unwrap_or_else(|| tab.terminal.read(cx).title().to_string());
                out.push(Extra::Terminal {
                    env: env.path.clone(),
                    number: tab.number,
                    title,
                    place: env.name.clone(),
                    since: *since,
                });
            }
        }
        out
    }

    /// The rows Needs you shows besides its sessions: review requests, then
    /// red default branches. None in the Chats tab: they are work.
    pub(super) fn needs_extras(&self, cx: &App) -> Vec<Extra> {
        if self.chats_tab_shown() {
            return Vec::new();
        }
        let dismissed = &self.rail.needs_dismissed;
        let mut out: Vec<Extra> = self
            .github
            .read(cx)
            .queue()
            .group(crate::github::queue::Group::NeedsReview)
            .filter_map(|(e, _)| {
                let item = e.item.clone()?;
                let shown = item.kind == ItemKind::Pull
                    && !dismissed.contains(&Dismissal::Review(item.clone()));
                shown.then(|| Extra::Review {
                    item,
                    title: e.title.clone(),
                })
            })
            .collect();
        out = fold_reviews(out);
        let ci = self.ci.read(cx);
        for (pi, p) in self.projects.iter().enumerate() {
            if p.is_remote() {
                continue;
            }
            let Some((branch, run)) = ci.repo(&p.path).and_then(|r| red_run(r, p.base.as_deref()))
            else {
                continue;
            };
            let gone = Dismissal::RedBranch {
                path: p.path.clone(),
                branch: branch.clone(),
                run,
            };
            if dismissed.contains(&gone) {
                continue;
            }
            out.push(Extra::RedBranch {
                project: pi,
                name: p.name.clone(),
                branch,
                run,
            });
        }
        let programs = self.waiting_programs(cx);
        out.extend(
            programs
                .into_iter()
                .filter(|e| !self.dismissals_of(e).iter().any(|d| dismissed.contains(d))),
        );
        out.retain(|e| self.extra_in_profile(e));
        out
    }

    /// Whether `extra` is of the profile the sidebar shows. A review request
    /// has no project here, so it waits in the Inbox while one shows.
    fn extra_in_profile(&self, extra: &Extra) -> bool {
        if !self.profiles_on() || self.profiles.active().is_none() {
            return true;
        }
        match extra {
            Extra::Review { .. } | Extra::MoreReviews(_) => false,
            Extra::RedBranch { project, .. } => self.in_shown_profile(*project),
            Extra::Terminal { env, .. } => self
                .projects
                .iter()
                .position(|p| p.environments.iter().any(|e| e.path == *env))
                .is_some_and(|pi| self.in_shown_profile(pi)),
        }
    }

    /// Forgets the dismissals whose row changed or went, so the row shows
    /// again when it comes back. Every project and tab counts: a row out of
    /// sight is still there.
    pub(super) fn prune_needs_dismissed(&mut self, cx: &App) {
        if self.rail.needs_dismissed.is_empty() {
            return;
        }
        let mut live: HashSet<Dismissal> = self.session_dismissals(cx).collect();
        live.extend(
            self.github
                .read(cx)
                .queue()
                .group(crate::github::queue::Group::NeedsReview)
                .filter_map(|(e, _)| e.item.clone().map(Dismissal::Review)),
        );
        let ci = self.ci.read(cx);
        live.extend(
            self.projects
                .iter()
                .filter(|p| !p.is_remote())
                .filter_map(|p| {
                    let (branch, run) = red_run(ci.repo(&p.path)?, p.base.as_deref())?;
                    Some(Dismissal::RedBranch {
                        path: p.path.clone(),
                        branch,
                        run,
                    })
                }),
        );
        let programs = self.waiting_programs(cx);
        live.extend(programs.iter().flat_map(|e| self.dismissals_of(e)));
        forget_changed(&mut self.rail.needs_dismissed, &live);
    }

    /// One Needs you row for `extra`, `i`th of its list.
    pub(super) fn render_needs_extra(
        &self,
        i: usize,
        extra: Extra,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (icon_name, title, place, tip) = match &extra {
            Extra::Review { item, title } => (
                "git-pull-request",
                title.clone(),
                format!("{}#{}", item.repo, item.number),
                t!("needs-you-review-tip"),
            ),
            Extra::MoreReviews(rest) => (
                "git-pull-request",
                t!("needs-you-more-reviews", count = rest.len()).to_string(),
                String::new(),
                t!("needs-you-more-reviews-tip"),
            ),
            Extra::RedBranch { name, branch, .. } => (
                "alert-circle",
                t!("needs-you-red-branch", branch = branch.clone()).to_string(),
                name.to_string(),
                t!("needs-you-red-branch-tip"),
            ),
            Extra::Terminal { title, place, .. } => (
                "computer-terminal01",
                title.clone(),
                place.to_string(),
                t!("needs-you-terminal-tip"),
            ),
        };
        let name = format!("{title}, {place}");
        let under_pointer = self.rail.extra_hover.as_ref() == Some(&extra);
        let dismiss_shown = under_pointer && !cx.has_active_drag();
        let (hovered, dismissed) = (extra.clone(), extra.clone());
        div()
            .id(("needs-extra", i))
            .map(|d| ui::labelled(d, gpui::Role::Button, name))
            .relative()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(28.))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS))
            .cursor_pointer()
            .hover(|d| d.bg(theme::fill_hover()))
            .tooltip(ui::tip_text(tip))
            .child(icon(icon_name, 13.).text_color(theme::needs_you()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Label)
                    .text_color(theme::text())
                    // Room for the dismiss button, so it never covers the title.
                    .when(dismiss_shown, |d| d.mr(px(ui::ICON_BUTTON)))
                    .child(title),
            )
            // On hover, the place gives way to a dismiss button.
            .when(!dismiss_shown, |d| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(96.))
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(place),
                )
            })
            .when(dismiss_shown, |d| {
                d.child(
                    div().absolute().right(crate::ui::sp(4.)).child(
                        icon_button(
                            ("needs-extra-dismiss", i),
                            "cancel01",
                            14.,
                            t!("needs-you-dismiss"),
                        )
                        // action: none, hides this one row from the sidebar's Needs you.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let gone = this.dismissals_of(&dismissed);
                            this.dismiss_needs(gone, cx);
                        })),
                    ),
                )
            })
            .child(super::hover::probe(
                under_pointer,
                cx.listener(move |this, over: &bool, _, cx| {
                    let row = hovered.clone();
                    if super::hover::track(&mut this.rail.extra_hover, row, *over, |a, b| a == b) {
                        cx.notify();
                    }
                }),
            ))
            // action: none, opens this row's own review request or run.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_needs_extra(extra.clone(), window, cx)
            }))
            .into_any_element()
    }

    /// What dismissing `extra` puts away: the folded row, every review it
    /// counts.
    fn dismissals_of(&self, extra: &Extra) -> Vec<Dismissal> {
        match extra {
            Extra::Review { item, .. } => vec![Dismissal::Review(item.clone())],
            Extra::MoreReviews(rest) => rest.iter().cloned().map(Dismissal::Review).collect(),
            Extra::RedBranch {
                project,
                branch,
                run,
                ..
            } => self
                .projects
                .get(*project)
                .map(|p| Dismissal::RedBranch {
                    path: p.path.clone(),
                    branch: branch.clone(),
                    run: *run,
                })
                .into_iter()
                .collect(),
            Extra::Terminal {
                env, number, since, ..
            } => vec![Dismissal::Terminal {
                env: env.clone(),
                number: *number,
                since: *since,
            }],
        }
    }

    /// Takes rows out of Needs you until they change. A dismissed session
    /// goes back to its place in the tree.
    pub(super) fn dismiss_needs(
        &mut self,
        gone: impl IntoIterator<Item = Dismissal>,
        cx: &mut Context<Self>,
    ) {
        self.rail.needs_dismissed.extend(gone);
        self.rail.extra_hover = None;
        self.rail.tree_hover = None;
        cx.notify();
    }

    fn open_needs_extra(&mut self, extra: Extra, window: &mut Window, cx: &mut Context<Self>) {
        match extra {
            Extra::Review { item, title } => self.open_review(item, title, window, cx),
            Extra::MoreReviews(_) => self.open_github_tab(window, cx),
            Extra::RedBranch { project, run, .. } => {
                if project != self.active_project {
                    self.select_project(project, window, cx);
                }
                self.open_runs_tab(Some(run), window, cx);
            }
            Extra::Terminal { env, number, .. } => self.show_terminal(&env, number, window, cx),
        }
    }

    /// Opens the session that reviews `item`: the one already on its branch,
    /// else a new one asked to review it.
    fn open_review(
        &mut self,
        item: ItemRef,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = item.clone();
        cx.spawn_in(window, async move |this, cx| {
            let pull = cx
                .background_spawn(crate::guard::task(async move { pr::fetch_pull(&read) }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let pull = match pull {
                    Ok(p) => p,
                    Err(e) => {
                        this.notify(
                            crate::island::AlertKind::Failure,
                            &t!("needs-you-review-failed"),
                            &e.text(),
                            None,
                            cx,
                        );
                        return;
                    }
                };
                let target = pr::PullTarget::of(&item, &pull);
                if !this.open_session_on_branch(&target.branch, window, cx) {
                    let prompt = pr::review_prompt(&item, &title);
                    this.ask_on_pull(target, title, prompt, window, cx);
                }
            });
        })
        .detach();
    }

    /// Opens the newest session of an environment on `branch`, in any local
    /// project. False when none is.
    fn open_session_on_branch(
        &mut self,
        branch: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let found = self.projects.iter().enumerate().find_map(|(pi, p)| {
            p.environments.iter().enumerate().find_map(|(ei, e)| {
                let s = e
                    .sessions
                    .iter()
                    .filter(|s| !s.settled)
                    .max_by_key(|s| s.updated)?;
                (e.branch.as_ref() == branch).then(|| (pi, ei, s.id.clone()))
            })
        });
        let Some((pi, ei, id)) = found else {
            return false;
        };
        self.select_env(pi, ei, window, cx);
        self.open_session(id, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review(n: u64) -> Extra {
        Extra::Review {
            item: ItemRef {
                repo: "o/r".into(),
                number: n,
                kind: ItemKind::Pull,
            },
            title: String::new(),
        }
    }

    #[test]
    fn a_long_review_queue_folds_into_one_row() {
        let few: Vec<Extra> = (1..=3).map(review).collect();
        assert_eq!(fold_reviews(few.clone()), few);
        let many = fold_reviews((1..=16).map(review).collect());
        assert_eq!(many.len(), 4);
        let rest: Vec<ItemRef> = (4..=16)
            .map(|n| match review(n) {
                Extra::Review { item, .. } => item,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(many[3], Extra::MoreReviews(rest));
    }

    #[test]
    fn a_dismissed_row_comes_back_when_it_changes() {
        let id: SharedString = "s".into();
        let gone: std::collections::HashSet<_> =
            [Dismissal::session(&id, RowState::NeedsYou, 10)].into();
        assert!(gone.contains(&Dismissal::session(&id, RowState::NeedsYou, 10)));
        // New activity, or another state.
        assert!(!gone.contains(&Dismissal::session(&id, RowState::NeedsYou, 11)));
        assert!(!gone.contains(&Dismissal::session(&id, RowState::Failed, 10)));
        let red = |run| Dismissal::RedBranch {
            path: "/p".into(),
            branch: "main".into(),
            run,
        };
        let gone: std::collections::HashSet<_> = [red(5)].into();
        assert!(gone.contains(&red(5)));
        assert!(!gone.contains(&red(6)), "a newer failed run shows again");
    }

    #[test]
    fn a_row_that_changes_and_changes_back_shows_again() {
        let id: SharedString = "s".into();
        let failed = Dismissal::session(&id, RowState::CiFailed, 10);
        let pr = Dismissal::Review(ItemRef {
            repo: "o/r".into(),
            number: 1,
            kind: ItemKind::Pull,
        });
        let mut gone: HashSet<_> = [failed.clone(), pr.clone()].into();
        forget_changed(&mut gone, &[failed.clone(), pr.clone()].into());
        assert_eq!(gone.len(), 2, "unchanged rows stay dismissed");
        // The checks pass and the review is no longer asked.
        let passed = Dismissal::session(&id, RowState::Idle, 10);
        forget_changed(&mut gone, &[passed].into());
        assert!(!gone.contains(&failed), "checks that fail again show again");
        assert!(!gone.contains(&pr), "a review asked again shows again");
    }

    #[test]
    fn a_set_base_is_the_default_branch_else_main_or_master() {
        assert_eq!(default_branches(Some("origin/dev")), ["dev"]);
        assert_eq!(default_branches(None), ["main", "master"]);
    }
}
