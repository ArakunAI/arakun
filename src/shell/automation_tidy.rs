//! An automation that runs in a new environment each time would leave one
//! behind per run. When a run of it ends, the ones made for older runs go,
//! by the rules of every cleanup (`crate::cleanup`): one with something to lose
//! stays, for the cleanup settings to treat as any environment.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _, Context, Window};

use super::Shell;
use super::cleanup::remove_env;
use crate::automation::{Automation, RunsIn};
use crate::cleanup::{self, Seen};
use crate::model::Environment;

/// The environments of this many runs stay, to look at what they did.
const KEPT: usize = 5;

impl Shell {
    /// A run of `a` ended: older environments made for it may go now.
    pub(super) fn tidy_after_run(
        &mut self,
        a: &Automation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.cleanup.tidy.contains(&a.id) {
            self.cleanup.tidy.push(a.id);
        }
        self.tidy_made_envs(window, cx);
    }

    /// Looks at the environments of each automation in `cleanup.tidy`. While
    /// another cleanup is at work it does nothing: that one calls it again.
    pub(super) fn tidy_made_envs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cleanup.busy {
            return;
        }
        let found: Vec<Old> = std::mem::take(&mut self.cleanup.tidy)
            .into_iter()
            .flat_map(|automation| self.old_made(automation, cx))
            .collect();
        if found.is_empty() {
            return;
        }
        self.cleanup.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            for old in found {
                let asked = old.clone();
                let why = cx
                    .background_spawn(async move {
                        cleanup::removable(&asked.repo, &asked.path, &asked.seen)
                    })
                    .await;
                let Some(why) = why else {
                    continue;
                };
                let still = |this: &Self, cx: &App| {
                    let made = this.old_made(old.automation, cx);
                    made.iter().any(|o| o.path == old.path)
                };
                let branch_in = why.branch_in(cleanup::delete_branches());
                remove_env(&this, &old.repo, &old.path, branch_in, still, cx).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.cleanup.busy = false;
                // A run may have ended meanwhile.
                this.tidy_made_envs(window, cx);
            });
        })
        .detach();
    }

    /// The environments made for older runs of `automation` that nobody uses,
    /// before git and GitHub are asked. None when it is gone or runs somewhere
    /// else now.
    fn old_made(&self, automation: u64, cx: &App) -> Vec<Old> {
        let fresh = |e: &crate::automation::Entry| e.automation.runs_in == RunsIn::NewEachTime;
        if !self.automation(automation).is_some_and(fresh) {
            return Vec::new();
        }
        let on_screen = self.projects.get(self.active_project);
        let on_screen = on_screen.and_then(|p| p.environments.get(p.active_env));
        let on_screen = on_screen.map(|e| e.path.as_path());
        let mut found = Vec::new();
        for p in &self.projects {
            for path in past_kept(&p.environments, automation) {
                let Some(e) = p.environments.iter().find(|e| e.path == path) else {
                    continue;
                };
                // A command it left in the background may wake the agent.
                let works = e.sessions.iter().filter_map(|s| s.live.as_ref()).any(|l| {
                    let thread = l.thread.read(cx);
                    thread.is_busy() || thread.keeps_agent()
                });
                let seen = self.seen(e, on_screen == Some(&path), cx);
                if works || seen.in_use().is_some() {
                    continue;
                }
                found.push(Old {
                    automation,
                    repo: p.path.clone(),
                    path,
                    seen,
                });
            }
        }
        found
    }
}

/// An environment made for a run that is no longer among the last ones.
#[derive(Clone)]
struct Old {
    automation: u64,
    repo: PathBuf,
    path: PathBuf,
    seen: Seen,
}

/// The environments made for runs of `automation` before its newest
/// [`KEPT`], oldest first.
fn past_kept(environments: &[Environment], automation: u64) -> Vec<PathBuf> {
    let mut made: Vec<(u64, &Path)> = environments
        .iter()
        .filter_map(|e| Some((e.made_for?, e.path.as_path())))
        .filter(|(made, _)| made.automation == automation)
        .map(|(made, path)| (made.run, path))
        .collect();
    made.sort_by_key(|(run, _)| Reverse(*run));
    let past = made.into_iter().skip(KEPT).rev();
    past.map(|(_, path)| path.to_path_buf()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::ByRun;

    #[test]
    fn the_environments_of_the_last_five_runs_stay() {
        let env = |name: &str, made: Option<(u64, u64)>| {
            let mut e = Environment::new(PathBuf::from("/w").join(name), None, false);
            e.made_for = made.map(|(automation, run)| ByRun { run, automation });
            e
        };
        let mut all = vec![env("checkout", None), env("mine", None)];
        // Runs of two automations take turns, and the list is in any order.
        all.extend([9, 3, 7, 1, 5, 11, 13].map(|run| env(&format!("a{run}"), Some((1, run)))));
        all.extend([2, 4, 6].map(|run| env(&format!("b{run}"), Some((2, run)))));
        let names = |automation| -> Vec<String> {
            let gone = past_kept(&all, automation);
            gone.iter().map(|p| crate::model::dir_name(p)).collect()
        };
        assert_eq!(names(1), ["a1", "a3"]);
        assert!(names(2).is_empty());
        assert!(names(3).is_empty());
    }
}
