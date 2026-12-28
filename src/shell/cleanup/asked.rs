//! A cleanup a person asked for, by the command or the dialog: looks at every
//! environment of this computer, and acts on the rows that were picked. The
//! days in Settings › Branches do not count here; the safety rules do.

use std::path::{Path, PathBuf};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{AppContext as _, AsyncWindowContext, Context, WeakEntity, Window};

use super::look_at_running;
use crate::cleanup::report::{Ended, Group, Kind, Listed, Only, Outcome, Row, one_per_folder};
use crate::cleanup::{self, Kept, Survey, Verdict, build_output, size, strays};
use crate::model::unix_now;
use crate::shell::Shell;
use crate::t;

/// Environments looked at together. Each look waits for GitHub, then reads
/// every file's size.
const AT_ONCE: usize = 4;

/// A project of this computer, and the folder its environments are made in.
struct Place {
    project: String,
    repo: PathBuf,
    folder: PathBuf,
}

impl Shell {
    /// A row for each environment and leftover folder `only` takes, sent as
    /// soon as git and GitHub answered for it. The channel closes after the
    /// last one; dropping the receiver ends the look.
    pub(in crate::shell) fn look_for_cleanup(
        &mut self,
        only: Only,
        cx: &mut Context<Self>,
    ) -> mpsc::UnboundedReceiver<Row> {
        let (tx, rx) = mpsc::unbounded();
        cx.spawn(async move |this, cx| {
            if look_at_running(&this, cx).await.is_err() {
                return;
            }
            let Ok((envs, places, known)) = this.update(cx, |this, cx| {
                this.mark_visible_used();
                (this.cleanup_envs(cx), this.places(), this.env_folders())
            }) else {
                return;
            };
            let delete_merged = cleanup::delete_branches();
            let taken = only.clone();
            let envs = cx
                .background_spawn(async move {
                    let mut envs = envs;
                    envs.retain(|e| taken.takes(&e.path, e.branch.as_deref()));
                    envs
                })
                .await;
            let executor = cx.background_executor().clone();
            let mut rows = futures::stream::iter(envs)
                .map(|env| {
                    let failed = env.clone();
                    executor.spawn(crate::guard::task_or(
                        async move {
                            let branches = cleanup::checked_out_branches(&env.repo);
                            let found = cleanup::survey(&env.repo, &env.path, &env.seen, &branches);
                            Row::environment(&env, &found, delete_merged, unix_now())
                        },
                        move |_| {
                            let unknown = Survey {
                                verdict: Verdict::Kept(Kept::GitUnknown),
                                size: 0,
                                build_output: 0,
                            };
                            Row::environment(&failed, &unknown, delete_merged, unix_now())
                        },
                    ))
                })
                .buffered(AT_ONCE);
            while let Some(row) = rows.next().await {
                if tx.unbounded_send(row).is_err() {
                    return;
                }
            }
            let leftovers = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    leftover_rows(&places, &known, &only)
                }))
                .await;
            for row in leftovers {
                let _ = tx.unbounded_send(row);
            }
        })
        .detach();
        rx
    }

    /// Acts on the `picked` rows of [`Self::look_for_cleanup`], one at a time,
    /// each checked again right before, and sends what happened to it. Goes on
    /// when the receiver is dropped.
    pub(in crate::shell) fn clean_up_picked(
        &mut self,
        picked: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> mpsc::UnboundedReceiver<Outcome> {
        let (tx, rx) = mpsc::unbounded();
        cx.spawn_in(window, async move |this, cx| {
            for mut row in picked {
                let ended = match (row.group, row.kind) {
                    (Group::Remove, Kind::Environment) => remove_env(&this, &mut row, cx).await,
                    (Group::Remove, Kind::LeftoverFolder) => remove_leftover(&this, &row, cx).await,
                    (Group::BuildOutput, Kind::Environment) => free(&this, &row, cx).await,
                    _ => Err(row.reason.clone()),
                };
                let ended = ended.unwrap_or_else(|why| Ended::NotDone { why });
                let _ = tx.unbounded_send(Outcome { row, ended });
            }
        })
        .detach();
        rx
    }

    /// The environments of this computer, each folder once. One whose folder
    /// git is still making is left out: nothing may run or read there.
    fn cleanup_envs(&self, cx: &gpui::App) -> Vec<Listed> {
        // A space is no project to clean up, but it can be opened on the
        // folder of an environment, and an agent can be at work there.
        let (spaces, projects): (Vec<_>, Vec<_>) = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.is_remote())
            .partition(|(_, p)| p.is_space());
        let list = |projects: Vec<(usize, &crate::model::Project)>| -> Vec<Listed> {
            projects
                .into_iter()
                .flat_map(|(pi, p)| p.environments.iter().enumerate().map(move |e| (pi, p, e)))
                .filter(|(_, _, (_, e))| e.remote.is_none() && !e.making)
                .map(|(pi, p, (ei, e))| Listed {
                    project: p.name.to_string(),
                    repo: p.path.clone(),
                    path: e.path.clone(),
                    branch: e.checked_out().map(str::to_string),
                    seen: self.seen(p, e, pi == self.active_project && ei == p.active_env, cx),
                })
                .collect()
        };
        let mut all = list(projects);
        let ours: Vec<PathBuf> = all.iter().map(|l| l.path.clone()).collect();
        all.extend(list(spaces).into_iter().filter(|s| ours.contains(&s.path)));
        one_per_folder(all)
    }

    fn places(&self) -> Vec<Place> {
        self.projects
            .iter()
            .filter(|p| !p.is_remote() && !p.is_space())
            .filter_map(|p| {
                Some(Place {
                    project: p.name.to_string(),
                    repo: p.path.clone(),
                    folder: strays::folder_of(&p.name)?,
                })
            })
            .collect()
    }

    /// The folder of every environment, also of one git is still making.
    fn env_folders(&self) -> Vec<PathBuf> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| e.remote.is_none())
            .map(|e| e.path.clone())
            .collect()
    }

    /// The environment at `path` when a cleanup may still act on it, else why
    /// not.
    fn still_idle(&self, path: &Path, cx: &gpui::App) -> Result<Listed, String> {
        let env = self
            .cleanup_envs(cx)
            .into_iter()
            .find(|l| l.path == path)
            .ok_or_else(|| t!("cleanup-failed-gone").to_string())?;
        if let Some(why) = env.seen.in_use() {
            return Err(Verdict::Kept(why).text(false).into());
        }
        if self.cleanup.has(path) {
            return Err(t!("cleanup-failed-busy").into());
        }
        Ok(env)
    }
}

/// The leftover folders `only` takes. A folder with an environment the window
/// knows in it is none, though git may not list it yet.
fn leftover_rows(places: &[Place], known: &[PathBuf], only: &Only) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for place in places {
        for found in strays::survey(&place.repo, &place.folder) {
            // Two projects of the same name share one folder.
            if only.takes(&found.path, None)
                && !holds_one(&found.path, known)
                && !rows.iter().any(|r| r.path == found.path)
            {
                rows.push(Row::leftover(&place.project, &place.repo, &found));
            }
        }
    }
    rows
}

fn holds_one(folder: &Path, envs: &[PathBuf]) -> bool {
    envs.iter().any(|e| e.starts_with(folder))
}

/// Removes the environment of `row`, or says why it stays. `row` gets what the
/// check found.
async fn remove_env(
    this: &WeakEntity<Shell>,
    row: &mut Row,
    cx: &mut AsyncWindowContext,
) -> Result<Ended, String> {
    let env = idle_now(this, &row.path, cx).await?;
    let found = cx
        .background_spawn(crate::guard::task_or(
            async move {
                let branches = cleanup::checked_out_branches(&env.repo);
                Ok(cleanup::survey(&env.repo, &env.path, &env.seen, &branches))
            },
            |panicked| Err(panicked.to_string()),
        ))
        .await?;
    let Verdict::Goes(why) = &found.verdict else {
        return Err(found.verdict.text(false).into());
    };
    // That took a while: it may be in use by now. Git itself refuses when a
    // file changed, and the removal looks for new ignored files again.
    look_at_running(this, cx).await.map_err(|e| e.to_string())?;
    this.update(cx, |this, cx| {
        this.still_idle(&row.path, cx)?;
        this.cleanup.removing.push(row.path.clone());
        Ok::<_, String>(())
    })
    .map_err(|e| e.to_string())??;
    let (repo, dir) = (row.repo.clone(), row.path.clone());
    let branch_in = why.branch_in(cleanup::delete_branches());
    let gone = cx
        .background_spawn(crate::guard::task_or(
            async move { cleanup::remove_clean_worktree(&repo, &dir, branch_in.as_deref()) },
            |panicked| Err(anyhow::anyhow!(panicked.to_string())),
        ))
        .await;
    let _ = this.update_in(cx, |this, window, cx| {
        this.cleanup.removing.retain(|p| *p != row.path);
        if gone.is_ok() {
            this.forget_envs(std::slice::from_ref(&row.path), window, cx);
        }
    });
    let branch_deleted = gone.map_err(|e| format!("{e:#}"))?;
    row.reason = found.verdict.text(branch_deleted).into();
    (row.size, row.build_output) = (found.size, found.build_output);
    eprintln!(
        "arakun: removed the environment {} ({}), as asked: {}",
        row.path.display(),
        size::label(found.size),
        row.reason
    );
    Ok(Ended::Done {
        freed: found.size,
        branch_deleted,
    })
}

async fn remove_leftover(
    this: &WeakEntity<Shell>,
    row: &Row,
    cx: &mut AsyncWindowContext,
) -> Result<Ended, String> {
    let folder = this
        .update(cx, |this, _| {
            // An environment may be on its way there.
            if holds_one(&row.path, &this.env_folders()) {
                return Err(t!("cleanup-failed-busy").to_string());
            }
            let mut places = this.places().into_iter();
            places
                .find(|p| p.repo == row.repo)
                .map(|p| p.folder)
                .ok_or_else(|| t!("cleanup-failed-gone").to_string())
        })
        .map_err(|e| e.to_string())??;
    let (repo, path) = (row.repo.clone(), row.path.clone());
    let freed = cx
        .background_spawn(crate::guard::task_or(
            async move { strays::remove_asked(&repo, &folder, &path) },
            |panicked| Err(anyhow::anyhow!(panicked.to_string())),
        ))
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(Ended::Done {
        freed,
        branch_deleted: false,
    })
}

/// Frees the build output of an environment that stays.
async fn free(
    this: &WeakEntity<Shell>,
    row: &Row,
    cx: &mut AsyncWindowContext,
) -> Result<Ended, String> {
    let env = idle_now(this, &row.path, cx).await?;
    this.update(cx, |this, _| this.cleanup.freeing.push(env.path.clone()))
        .map_err(|e| e.to_string())?;
    let freed = cx
        .background_spawn(crate::guard::task_or(
            async move { build_output::free(&env.path) },
            |_| 0,
        ))
        .await;
    let _ = this.update(cx, |this, _| {
        this.cleanup.freeing.retain(|p| *p != row.path);
    });
    if freed == 0 {
        return Err(t!("cleanup-failed-build-output").into());
    }
    Ok(Ended::Done {
        freed,
        branch_deleted: false,
    })
}

/// [`Shell::still_idle`], with a fresh look at what runs.
async fn idle_now(
    this: &WeakEntity<Shell>,
    path: &Path,
    cx: &mut AsyncWindowContext,
) -> Result<Listed, String> {
    look_at_running(this, cx).await.map_err(|e| e.to_string())?;
    this.update(cx, |this, cx| this.still_idle(path, cx))
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_an_environment_on_its_way_is_no_leftover() {
        let envs = [PathBuf::from("/w/arakun/env-new/deep")];
        assert!(holds_one(Path::new("/w/arakun/env-new"), &envs));
        assert!(holds_one(Path::new("/w/arakun/env-new/deep"), &envs));
        assert!(!holds_one(Path::new("/w/arakun/env"), &envs));
        assert!(!holds_one(Path::new("/w/arakun/env-new/deep/er"), &envs));
    }
}
