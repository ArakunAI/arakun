//! Removes old environments by themselves (`crate::cleanup`): their work is in
//! a finished pull request or in another branch, nothing to lose, and unused
//! for the days picked in Settings > Branches. Before the user picked, it
//! suggests the setting once, the first time an environment would have gone.

mod asked;
mod dialog;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gpui::{AppContext as _, AsyncApp, AsyncWindowContext, Context, WeakEntity, Window};

use super::Shell;
use super::island::Open;
use crate::cleanup::{self, Choice, Goes, Seen, Verdict, build_output, size, strays};
use crate::island::AlertKind;
use crate::model::{Status, unix_now};
use crate::t;

/// Asks git and GitHub about the old environments at most this often.
const EVERY: Duration = Duration::from_secs(3600);

/// An environment unused for long enough, before git and GitHub are asked.
struct Old {
    repo: PathBuf,
    path: PathBuf,
    seen: Seen,
}

#[derive(Default)]
pub(super) struct Watch {
    last: Option<Instant>,
    /// A check or a removal is running.
    pub(super) busy: bool,
    /// Automations with a run that ended: the environments made for their
    /// older runs are looked at next (`automation_tidy`).
    pub(super) tidy: Vec<u64>,
    /// The worktrees git is removing right now, for the automatic cleanup or
    /// one a person asked for. Until it is gone, or git refused, it can't be
    /// opened and no session starts in it.
    removing: Vec<PathBuf>,
    /// The environments whose build output is being deleted right now. They
    /// are not removed meanwhile.
    freeing: Vec<PathBuf>,
}

impl Watch {
    /// A cleanup is removing the environment at `path` or freeing its build
    /// output right now, so another one leaves it alone.
    fn has(&self, path: &Path) -> bool {
        self.removing.iter().chain(&self.freeing).any(|p| p == path)
    }
}

/// Finds what runs in the environments right now. The list is only as new as
/// the last look, and there was none yet when the window has just opened.
async fn look_at_running(this: &WeakEntity<Shell>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let scope = this.update(cx, |this, cx| this.running_scope(cx))?;
    let running = cx
        .background_spawn(async move { crate::running::scan(&scope) })
        .await;
    this.update(cx, |this, _| this.running = running)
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
        // Finds what runs in them now, for the check right before one goes.
        self.refresh_running(true, cx);
        let found = self.old_envs(days, cx);
        if found.is_empty() {
            return;
        }
        self.cleanup.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let removable: Vec<Old> = cx
                .background_spawn(async move {
                    found
                        .into_iter()
                        .filter(|o| cleanup::removable(&o.repo, &o.path, &o.seen).is_some())
                        .collect()
                })
                .await;
            let Ok(go) = this.update(cx, |this, cx| this.cleanup_found(removable, cx)) else {
                return;
            };
            // One at a time, so each is asked about right before it goes.
            let mut removed: Vec<Removed> = Vec::new();
            for Old { repo, path, seen } in go {
                // A commit or an edit may have come since the first check, and
                // an environment removed since may have held this one's work.
                let (from, dir) = (repo.clone(), path.clone());
                let found = cx
                    .background_spawn(async move {
                        let branches = cleanup::checked_out_branches(&from);
                        cleanup::survey(&from, &dir, &seen, &branches)
                    })
                    .await;
                let why = match &found.verdict {
                    Verdict::Goes(why) => why.clone(),
                    kept => {
                        let why = kept.text(false);
                        eprintln!("arakun: kept the environment {}: {why}", path.display());
                        continue;
                    }
                };
                // The setting may have been turned off, too.
                let still = |this: &Self, cx: &gpui::App| this.still_old(&path, cx);
                let branch_in = why.branch_in(cleanup::delete_branches());
                let gone = remove_env(&this, &repo, &path, branch_in, still, cx).await;
                if let Some(branch_deleted) = gone {
                    eprintln!(
                        "arakun: removed the environment {} ({}, build output {}): {}",
                        path.display(),
                        size::label(found.size),
                        size::label(found.build_output),
                        found.verdict.text(branch_deleted)
                    );
                    removed.push(Removed {
                        name: crate::model::dir_name(&path),
                        why,
                        branch_deleted,
                        size: found.size,
                    });
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.cleanup.busy = false;
                this.tidy_made_envs(window, cx);
                if removed.is_empty() {
                    return;
                }
                let names: Vec<&str> = removed.iter().map(|r| r.name.as_str()).collect();
                let title = t!("cleanup-removed-environments", count = removed.len());
                let body = t!(
                    "cleanup-removed-environments-freed",
                    names = names.join(", "),
                    why = why_note(&removed),
                    size = size::label(removed.iter().map(|r| r.size).sum())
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

    /// Part of the daily cleanup (`housekeep`): clears what removed
    /// environments left behind in each project on this computer
    /// (`cleanup::strays`), and says how much space that freed.
    pub(super) fn clean_up_strays(&mut self, cx: &mut Context<Self>) {
        let projects: Vec<(PathBuf, Option<PathBuf>)> = self
            .projects
            .iter()
            .filter(|p| !p.is_remote() && !p.is_space())
            .map(|p| (p.path.clone(), strays::folder_of(&p.name)))
            .collect();
        cx.spawn(async move |this, cx| {
            let removed = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    let now = SystemTime::now();
                    projects
                        .iter()
                        .flat_map(|(repo, folder)| strays::sweep(repo, folder.as_deref(), now))
                        .collect::<Vec<_>>()
                }))
                .await;
            let freed: u64 = removed.iter().map(|l| l.size).sum();
            // Empty folders went: nothing a person would miss or gain.
            if freed == 0 {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let names: Vec<String> = removed
                    .iter()
                    .map(|l| crate::model::dir_name(&l.path))
                    .collect();
                let title = t!("cleanup-removed-leftovers", count = removed.len());
                let body = t!(
                    "cleanup-removed-leftovers-body",
                    names = names.join(", "),
                    count = removed.len(),
                    size = size::label(freed)
                );
                this.notify(AlertKind::Info, &title, &body, None, cx);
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

    /// Part of the daily cleanup (`housekeep`): deletes the build output of
    /// the environments unused for the days picked in Settings > Branches.
    pub(super) fn free_build_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(days) = build_output::days() else {
            return;
        };
        self.mark_visible_used();
        let envs = self.unused_envs(days, cx);
        if envs.is_empty() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let (mut freed, mut count) = (0u64, 0usize);
            for path in envs {
                if look_at_running(&this, cx).await.is_err() {
                    return;
                }
                // The ones before it took a while: it may be in use by now,
                // on its way out, or the setting turned off.
                let goes = this.update(cx, |this, cx| {
                    let goes = !this.cleanup.has(&path)
                        && build_output::days()
                            .is_some_and(|days| this.unused_envs(days, cx).contains(&path));
                    if goes {
                        this.cleanup.freeing.push(path.clone());
                    }
                    goes
                });
                match goes {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => return,
                }
                let dir = path.clone();
                let bytes = cx
                    .background_spawn(async move { build_output::free(&dir) })
                    .await;
                let _ = this.update(cx, |this, _| {
                    this.cleanup.freeing.retain(|p| *p != path);
                });
                freed = freed.saturating_add(bytes);
                count += usize::from(bytes > 0);
            }
            let _ = this.update(cx, |this, cx| {
                if count == 0 {
                    return;
                }
                let title = t!("cleanup-freed-build-output", size = size::label(freed));
                let body = t!(
                    "cleanup-freed-build-output-body",
                    count = count,
                    days = days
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

    /// The environments of this computer unused for `days`.
    fn unused_envs(&self, days: u8, cx: &gpui::App) -> Vec<PathBuf> {
        let now = unix_now();
        let listed = self.projects.iter().enumerate().flat_map(|(pi, p)| {
            p.environments.iter().enumerate().map(move |(ei, e)| {
                let visible = pi == self.active_project && ei == p.active_env;
                let unused = e.remote.is_none()
                    && !e.making
                    && cleanup::candidate(self.seen(e, visible, cx), days, now);
                (e.path.clone(), unused)
            })
        });
        unused_everywhere(listed.collect())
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

    /// Each environment nobody uses, unused for `days`.
    fn old_envs(&self, days: u8, cx: &gpui::App) -> Vec<Old> {
        let now = unix_now();
        self.projects
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                p.environments
                    .iter()
                    .enumerate()
                    .filter_map(move |(ei, e)| {
                        let visible = pi == self.active_project && ei == p.active_env;
                        let seen = self.seen(e, visible, cx);
                        cleanup::candidate(seen, days, now).then(|| Old {
                            repo: p.path.clone(),
                            path: e.path.clone(),
                            seen,
                        })
                    })
            })
            .collect()
    }

    pub(super) fn seen(&self, e: &crate::model::Environment, active: bool, cx: &gpui::App) -> Seen {
        // A split can show the tabs of several environments.
        let beside = || {
            let tabs = self.visible_tabs().into_iter();
            tabs.filter_map(|i| self.strip.tabs.get(i))
                .any(|t| t.env.as_ref() == Some(&e.path))
        };
        Seen {
            scheduled: self.automation_needs(&e.path),
            is_checkout: e.is_checkout,
            visible: active || beside(),
            busy: e.git_busy.is_some()
                || e.sessions
                    .iter()
                    .any(|s| matches!(s.status, Status::Working | Status::NeedsInput)),
            running: self.process_runs(e, cx),
            used: e.last_used(),
        }
    }

    /// A process started from `e` still runs: a server the last look found, or
    /// a command in one of its terminals. An idle shell does not count.
    fn process_runs(&self, e: &crate::model::Environment, cx: &gpui::App) -> bool {
        self.running.iter().any(|s| s.env == e.path)
            || e.terminals.iter().any(|tab| {
                let terminal = tab.terminal.read(cx);
                let started_with = tab.command.is_some()
                    && terminal.has_exited().is_none()
                    && !super::commands::run_waiting(&terminal.recent_text(4));
                started_with || terminal.runs_a_program()
            })
    }

    /// Whether the cleanup is removing the environment at `path` right now.
    pub(super) fn being_cleaned_up(&self, path: &Path) -> bool {
        self.cleanup.removing.iter().any(|p| p == path)
    }

    /// Whether the app itself still lets the environment at `path` go.
    fn still_old(&self, path: &Path, cx: &gpui::App) -> bool {
        cleanup::choice()
            .days()
            .is_some_and(|days| self.old_envs(days, cx).iter().any(|o| o.path == path))
            && !self.cleanup.has(path)
    }

    /// What git and GitHub found removable: suggests the setting when it is
    /// still unpicked, or returns the environments that may go now. Anything
    /// that changed while they were asked (an agent started, the environment
    /// was opened, the setting turned off) keeps an environment.
    fn cleanup_found(&mut self, found: Vec<Old>, cx: &mut Context<Self>) -> Vec<Old> {
        let choice = cleanup::choice();
        let Some(days) = choice.days() else {
            if choice == Choice::Unset && !found.is_empty() {
                cleanup::set_suggested();
                let n = found.len();
                let title = t!("cleanup-suggest");
                let body = t!(
                    "cleanup-suggest-unused",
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
        let mut still = self.old_envs(days, cx);
        still.retain(|o| found.iter().any(|f| f.path == o.path));
        still
    }
}

/// An environment the cleanup removed.
struct Removed {
    name: String,
    why: Goes,
    branch_deleted: bool,
    /// Bytes it took on disk.
    size: u64,
}

/// Why `removed` went and what happened to their branches.
fn why_note(removed: &[Removed]) -> String {
    let deleted = removed.iter().filter(|r| r.branch_deleted).count();
    let had_pull_request = |r: &Removed| matches!(r.why, Goes::Merged { .. } | Goes::Closed);
    match removed {
        all if all.iter().all(had_pull_request) => branches_note(all.len(), deleted),
        [one] => Verdict::Goes(one.why.clone())
            .text(one.branch_deleted)
            .into(),
        _ => t!("cleanup-work-elsewhere", count = deleted).into(),
    }
}

/// Removes the environment at `path` of the repository `repo` and takes it off
/// the lists, when `goes` still says so: asking git and GitHub took a while,
/// and by now it may be on screen, have an agent at work or an automation set
/// to it. Git itself refuses when a file changed, and the removal looks for
/// new ignored files again. Gives whether its branch went too; None when the
/// environment stays.
pub(super) async fn remove_env(
    this: &WeakEntity<Shell>,
    repo: &Path,
    path: &Path,
    branch_in: Option<String>,
    goes: impl FnOnce(&Shell, &gpui::App) -> bool,
    cx: &mut AsyncWindowContext,
) -> Option<bool> {
    let goes = this.update(cx, |this, cx| {
        let goes = goes(this, cx) && !this.cleanup.has(path);
        if goes {
            this.cleanup.removing.push(path.to_path_buf());
        }
        goes
    });
    if !goes.unwrap_or(false) {
        return None;
    }
    let (from, dir) = (repo.to_path_buf(), path.to_path_buf());
    let gone = cx
        .background_spawn(async move {
            cleanup::remove_clean_worktree(&from, &dir, branch_in.as_deref())
        })
        .await;
    if let Err(e) = &gone {
        eprintln!(
            "arakun: could not remove the old environment {}: {e}",
            path.display()
        );
    }
    // Out of the lists at once, not after the others were checked: it must
    // not be picked while its folder is gone.
    let _ = this.update_in(cx, |this, window, cx| {
        this.cleanup.removing.retain(|p| p != path);
        if gone.is_ok() {
            this.forget_envs(&[path.to_path_buf()], window, cx);
        }
    });
    gone.ok()
}

/// The folders that are unused wherever they are listed. A folder can be an
/// environment of one project and the main checkout of another.
fn unused_everywhere(listed: Vec<(PathBuf, bool)>) -> Vec<PathBuf> {
    let (unused, used): (Vec<_>, Vec<_>) = listed.into_iter().partition(|(_, unused)| *unused);
    let mut paths: Vec<PathBuf> = unused.into_iter().map(|(path, _)| path).collect();
    paths.retain(|path| !used.iter().any(|(u, _)| u == path));
    paths.sort();
    paths.dedup();
    paths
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
    use super::*;

    #[test]
    fn the_notice_does_not_name_a_pull_request_nobody_opened() {
        let removed = |why, branch_deleted| Removed {
            name: "env".into(),
            why,
            branch_deleted,
            size: 0,
        };
        let merged = || removed(Goes::Merged { head: "abc".into() }, true);
        let in_main = || {
            let branch = "main".into();
            removed(Goes::InDefault { branch }, true)
        };
        assert_eq!(why_note(&[merged()]), branches_note(1, 1));
        assert_eq!(
            why_note(&[in_main()]),
            "No commits of its own: everything is in main."
        );
        let both = why_note(&[merged(), in_main(), removed(Goes::Closed, false)]);
        assert_eq!(
            both,
            "Their work is in a finished pull request or in another branch. \
             2 branches are deleted."
        );
    }

    #[test]
    fn a_folder_in_use_in_one_project_is_not_unused_in_another() {
        let listed = vec![
            (PathBuf::from("/p/a"), true),
            (PathBuf::from("/p/b"), true),
            (PathBuf::from("/p/b"), false),
            (PathBuf::from("/p/c"), false),
            (PathBuf::from("/p/a"), true),
        ];
        assert_eq!(unused_everywhere(listed), [PathBuf::from("/p/a")]);
    }

    #[test]
    fn the_notice_says_which_branches_went() {
        assert!(branches_note(1, 0).ends_with("its branch is kept."));
        assert!(branches_note(1, 1).ends_with("its branch is deleted."));
        assert!(branches_note(3, 0).ends_with("their branches are kept."));
        assert!(branches_note(2, 2).ends_with("their branches are deleted."));
        assert!(branches_note(3, 2).contains("2 merged branches are deleted"));
    }
}
