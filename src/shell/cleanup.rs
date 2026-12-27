//! Removes old environments by themselves (`crate::cleanup`): a pull request
//! merged or closed, nothing to lose, and unused for the days picked in
//! Settings > Branches. A merged one's branch goes with it when that is on. Before the user picked, it suggests the setting once,
//! the first time an environment would have gone.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Context, Window};

use super::Shell;
use super::island::Open;
use crate::cleanup::{self, Choice, Seen};
use crate::island::AlertKind;
use crate::model::{Status, unix_now};
use crate::t;

/// Asks git and GitHub about the old environments at most this often.
const EVERY: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub(super) struct Watch {
    last: Option<Instant>,
    /// A check or a removal is running.
    busy: bool,
    /// The worktree git is removing right now. Until it is gone, or git
    /// refused, it can't be opened and no session starts in it.
    removing: Option<PathBuf>,
}

impl Shell {
    /// The environment on screen counts as used now.
    pub(super) fn mark_visible_used(&mut self) {
        if let Some(p) = self.projects.get_mut(self.active_project)
            && let Some(e) = p.environments.get_mut(p.active_env)
        {
            e.used = unix_now();
        }
    }

    /// Called on the scheduler's tick; asks git and GitHub at most every
    /// [`EVERY`].
    pub(super) fn clean_up_envs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mark_visible_used();
        let choice = cleanup::choice();
        let days = match (choice, choice.days()) {
            (_, Some(d)) => d,
            (Choice::Unset, None) => cleanup::SUGGEST_DAYS,
            _ => return,
        };
        if self.cleanup.busy || self.cleanup.last.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.cleanup.last = Some(Instant::now());
        let found = self.old_envs(days);
        if found.is_empty() {
            return;
        }
        self.cleanup.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let removable: Vec<(PathBuf, PathBuf)> = cx
                .background_spawn(async move {
                    found
                        .into_iter()
                        .filter(|(_, path)| cleanup::removable(path).is_some())
                        .collect()
                })
                .await;
            let Ok(go) = this.update(cx, |this, cx| this.cleanup_found(removable, cx)) else {
                return;
            };
            // One at a time, so each is asked about right before it goes.
            let mut removed: Vec<PathBuf> = Vec::new();
            let mut branches_deleted = 0;
            for (repo, path) in go {
                // A commit or an edit may have come since the first check.
                let dir = path.clone();
                let Some(pr) = cx
                    .background_spawn(async move { cleanup::removable(&dir) })
                    .await
                else {
                    continue;
                };
                // That took a while too: it may be on screen by now, have an
                // agent at work or an automation set to it, or the setting
                // was turned off. Git itself refuses when a file changed, and
                // the removal looks for new ignored files again.
                let found = (repo.clone(), path.clone());
                if !this
                    .update(cx, |this, _| {
                        let goes = this.still_old(&found);
                        if goes {
                            this.cleanup.removing = Some(found.1.clone());
                        }
                        goes
                    })
                    .unwrap_or(false)
                {
                    continue;
                }
                let dir = path.clone();
                let branch_in = (pr.merged() && cleanup::delete_branches()).then_some(pr.head);
                let gone = cx
                    .background_spawn(async move {
                        cleanup::remove_clean_worktree(&repo, &dir, branch_in.as_deref())
                    })
                    .await;
                if let Err(e) = &gone {
                    eprintln!(
                        "arakun: could not remove the old environment {}: {e}",
                        path.display()
                    );
                }
                // Out of the lists at once, not after the others were
                // checked: it must not be picked while its folder is gone.
                let _ = this.update_in(cx, |this, window, cx| {
                    this.cleanup.removing = None;
                    if gone.is_ok() {
                        this.forget_envs(std::slice::from_ref(&path), window, cx);
                    }
                });
                if let Ok(deleted) = gone {
                    removed.push(path);
                    branches_deleted += usize::from(deleted);
                }
            }
            let _ = this.update_in(cx, |this, _, cx| {
                this.cleanup.busy = false;
                if removed.is_empty() {
                    return;
                }
                let names: Vec<String> =
                    removed.iter().map(|p| crate::model::dir_name(p)).collect();
                let title = t!("cleanup-removed-environments", count = removed.len());
                let body = t!(
                    "cleanup-removed-environments-body",
                    names = names.join(", "),
                    branches = branches_note(removed.len(), branches_deleted)
                );
                this.notify(
                    AlertKind::Info,
                    &title,
                    &body,
                    Some(Open::BranchSettings),
                    cx,
                );
            });
        })
        .detach();
    }

    /// Part of the daily cleanup (`housekeep`): removes the archived sessions
    /// that sat for the days picked in Settings > Branches, and deletes their
    /// transcripts, linked notes and pasted images. A server's sessions are
    /// left to the server.
    pub(super) fn clean_up_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(days) = cleanup::session_days() else {
            return;
        };
        let old = self.old_sessions(days, cx);
        if old.is_empty() {
            return;
        }
        let n = self.remove_sessions_at(&old, window, cx);
        if n == 0 {
            return;
        }
        let title = t!("cleanup-removed-sessions", count = n);
        let body = t!(
            "cleanup-removed-sessions-body",
            time = cleanup::session_label(days).to_lowercase()
        );
        self.notify(
            AlertKind::Info,
            &title,
            &body,
            Some(Open::BranchSettings),
            cx,
        );
        cx.notify();
    }

    /// Takes these sessions (environment, id) off their lists, closing their
    /// tabs, and deletes their files. Returns how many went.
    pub(super) fn remove_sessions_at(
        &mut self,
        sessions: &[(PathBuf, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut removed = Vec::new();
        let mut pids = Vec::new();
        for (path, id) in sessions {
            while let Some(i) = self.strip.session_tab(id) {
                self.discard_tab(i, window, cx);
            }
            pids.push(self.phone_id(path, id).to_string());
            if let Some(env) = self.find_env_mut(path)
                && let Some(i) = env.session_index(id)
            {
                removed.push(env.sessions.remove(i));
            }
        }
        if removed.is_empty() {
            return 0;
        }
        self.forget_phone_sessions(&pids);
        // A session still listed may continue one that goes: its files stay.
        let kept: std::collections::HashSet<String> = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .flat_map(super::sessions::session_file_ids)
            .collect();
        let n = removed.len();
        self.forget_sessions_keeping(removed, &kept, window, cx);
        self.save(cx);
        n
    }

    /// (environment, session) of each archived session of this computer past
    /// `days`: none working, waiting for an answer, or with a tab.
    fn old_sessions(&self, days: u16, cx: &gpui::App) -> Vec<(PathBuf, String)> {
        let now = unix_now();
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| e.remote.is_none())
            .flat_map(|e| e.sessions.iter().map(move |s| (e, s)))
            .filter(|(_, s)| {
                let seen = cleanup::SeenSession {
                    settled: s.settled,
                    settled_at: s.settled_at,
                    updated: s.updated,
                    busy: matches!(s.status, Status::Working | Status::NeedsInput)
                        || s.live.as_ref().is_some_and(|l| l.thread.read(cx).is_busy()),
                    open: self.strip.session_tab(&s.id).is_some(),
                };
                cleanup::session_expired(seen, days, now)
            })
            .map(|(e, s)| (e.path.clone(), s.id.to_string()))
            .collect()
    }

    /// (repository, worktree) of each environment unused for `days`, before
    /// git and GitHub are asked.
    fn old_envs(&self, days: u8) -> Vec<(PathBuf, PathBuf)> {
        let now = unix_now();
        self.projects
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                p.environments
                    .iter()
                    .enumerate()
                    .filter(move |(ei, e)| {
                        let seen =
                            self.seen(p, e, pi == self.active_project && *ei == p.active_env);
                        cleanup::candidate(seen, days, now)
                    })
                    .map(|(_, e)| (p.path.clone(), e.path.clone()))
            })
            .collect()
    }

    fn seen(
        &self,
        p: &crate::model::Project,
        e: &crate::model::Environment,
        visible: bool,
    ) -> Seen {
        Seen {
            scheduled: p
                .automations
                .iter()
                .any(|a| a.enabled && a.env.as_deref() == Some(e.path.as_path())),
            is_checkout: e.is_checkout,
            visible,
            busy: e.git_busy.is_some()
                || e.sessions
                    .iter()
                    .any(|s| matches!(s.status, Status::Working | Status::NeedsInput)),
            used: e.last_used(),
        }
    }

    /// Whether the cleanup is removing the environment at `path` right now.
    pub(super) fn being_cleaned_up(&self, path: &std::path::Path) -> bool {
        self.cleanup.removing.as_deref() == Some(path)
    }

    /// Whether the app itself still lets `found` (repository, worktree) go.
    fn still_old(&self, found: &(PathBuf, PathBuf)) -> bool {
        cleanup::choice()
            .days()
            .is_some_and(|days| self.old_envs(days).contains(found))
    }

    /// What git and GitHub found removable: suggests the setting when it is
    /// still unpicked, or returns the environments that may go now. Anything
    /// that changed while they were asked (an agent started, the environment
    /// was opened, the setting turned off) keeps an environment.
    fn cleanup_found(
        &mut self,
        found: Vec<(PathBuf, PathBuf)>,
        cx: &mut Context<Self>,
    ) -> Vec<(PathBuf, PathBuf)> {
        let choice = cleanup::choice();
        let Some(days) = choice.days() else {
            if choice == Choice::Unset && !found.is_empty() {
                cleanup::set_suggested();
                let n = found.len();
                let title = t!("cleanup-suggest");
                let body = t!(
                    "cleanup-suggest-body",
                    count = n,
                    days = cleanup::SUGGEST_DAYS
                );
                self.notify(
                    AlertKind::Info,
                    &title,
                    &body,
                    Some(Open::BranchSettings),
                    cx,
                );
            }
            return Vec::new();
        };
        let still = self.old_envs(days);
        found.into_iter().filter(|f| still.contains(f)).collect()
    }
}

/// What happened to the branches of `removed` environments, `deleted` of
/// them deleted.
fn branches_note(removed: usize, deleted: usize) -> String {
    match (removed, deleted) {
        (1, 0) => t!("cleanup-branch-kept"),
        (1, _) => t!("cleanup-branch-deleted"),
        (_, 0) => t!("cleanup-branches-kept"),
        (n, d) if d >= n => t!("cleanup-branches-deleted"),
        (_, d) => t!("cleanup-branches-some-deleted", count = d),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::branches_note;

    #[test]
    fn the_notice_says_which_branches_went() {
        assert!(branches_note(1, 0).ends_with("its branch is kept."));
        assert!(branches_note(1, 1).ends_with("its branch is deleted."));
        assert!(branches_note(3, 0).ends_with("their branches are kept."));
        assert!(branches_note(2, 2).ends_with("their branches are deleted."));
        assert!(branches_note(3, 2).contains("2 merged branches are deleted"));
    }
}
