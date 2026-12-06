//! Needs you rows that are no session's: a pull request whose review is
//! asked of the person, and a project whose default branch's checks failed.
//! Both kinds show in the tree and in the classic Active list.

use super::*;
use crate::github::pr::{self, ItemKind, ItemRef};
use crate::t;
use crate::ui::Type;

/// A Needs you row with no session of its own.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Extra {
    /// A pull request whose review is asked of the person.
    Review { item: ItemRef, title: String },
    /// More review requests than Needs you lists one by one.
    MoreReviews(usize),
    /// The default branch of project `project` failed its checks.
    RedBranch {
        project: usize,
        name: SharedString,
        branch: String,
        run: u64,
    },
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
        let rest = reviews.len() - REVIEWS_SHOWN;
        reviews.truncate(REVIEWS_SHOWN);
        reviews.push(Extra::MoreReviews(rest));
    }
    reviews
}

/// Review requests Needs you lists one by one.
const REVIEWS_SHOWN: usize = 3;

/// The failed run that speaks for `repo`'s default branch, if any.
fn red_run(repo: &ci::Repo, base: Option<&str>) -> Option<(String, u64)> {
    default_branches(base).into_iter().find_map(|branch| {
        let (state, run) = repo.branch_state(&branch)?;
        (state == ci::State::Failed).then_some((branch, run.id))
    })
}

impl Shell {
    /// The rows Needs you shows besides its sessions: review requests, then
    /// red default branches. None in the Chats tab: they are work.
    pub(super) fn needs_extras(&self, cx: &App) -> Vec<Extra> {
        if self.chats_tab_shown() {
            return Vec::new();
        }
        let mut out: Vec<Extra> = self
            .github
            .read(cx)
            .queue()
            .group(crate::github::queue::Group::NeedsReview)
            .filter_map(|(e, _)| {
                let item = e.item.clone()?;
                (item.kind == ItemKind::Pull).then(|| Extra::Review {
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
            out.push(Extra::RedBranch {
                project: pi,
                name: p.name.clone(),
                branch,
                run,
            });
        }
        out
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
            Extra::MoreReviews(n) => (
                "git-pull-request",
                t!("needs-you-more-reviews", count = *n).to_string(),
                String::new(),
                t!("needs-you-more-reviews-tip"),
            ),
            Extra::RedBranch { name, branch, .. } => (
                "alert-circle",
                t!("needs-you-red-branch", branch = branch.clone()).to_string(),
                name.to_string(),
                t!("needs-you-red-branch-tip"),
            ),
        };
        let name = format!("{title}, {place}");
        div()
            .id(("needs-extra", i))
            .map(|d| ui::labelled(d, gpui::Role::Button, name))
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
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(96.))
                    .truncate()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(place),
            )
            // action: none, opens this row's own review request or run.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_needs_extra(extra.clone(), window, cx)
            }))
            .into_any_element()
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
        assert_eq!(many[3], Extra::MoreReviews(13));
    }

    #[test]
    fn a_set_base_is_the_default_branch_else_main_or_master() {
        assert_eq!(default_branches(Some("origin/dev")), ["dev"]);
        assert_eq!(default_branches(None), ["main", "master"]);
    }
}
