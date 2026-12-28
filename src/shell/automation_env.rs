//! Where a run of an automation works: the main checkout, an environment it
//! names, a new one, or the one of the pull request that started it. A new
//! one is made in the background, and the run starts once it is there.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Window};

use super::automations::{CommandEnd, ExitFrom, main_env, needs_folder};
use super::{PendingEnv, Shell};
use crate::automation::worktree::{Made, Source, branch_name, new_env, pull_env};
use crate::automation::{
    Automation, ByRun, Cause, Event, ExitFile, Folder, NoFolder, Run, RunsIn, Skip,
};
use crate::github::pr::{ItemKind, ItemRef};
use crate::github::watched::{unattended, vet};
use crate::model;
use crate::t;

impl Shell {
    /// The folder the steps of `run`, one of `a`, work in. An environment that
    /// is gone is an error: its work must not land in the main checkout
    /// instead. With `show`, the run was started by hand and comes on screen.
    pub(super) fn run_folder(
        &mut self,
        run: &Run,
        a: &Automation,
        event: Option<&Event>,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Folder, NoFolder> {
        if !needs_folder(a) {
            return Ok(Folder::None);
        }
        let Some(root) = &a.project else {
            return Err(t!("palette-rule-no-folder").to_string().into());
        };
        let vet = Source::to_vet(a, &run.cause, event).map(|source| Vet {
            source,
            cause: run.cause.clone(),
        });
        let place = match &a.runs_in {
            RunsIn::Main | RunsIn::Environment(_) => {
                let folder = self.old_folder(a)?;
                let Some(vet) = vet else {
                    return Ok(Folder::At(folder));
                };
                self.vet_run(run.id, a.clone(), vet, show, window, cx);
                return Ok(Folder::Making);
            }
            RunsIn::NewEachTime => Place::New {
                branch: branch_name(&a.name),
                vet,
            },
            RunsIn::PullRequest => {
                let event = event.filter(|e| e.number.is_some());
                let event = event.ok_or_else(|| t!("automations-no-pull-request").to_string())?;
                Place::Pull {
                    item: ItemRef {
                        repo: event.repo.clone(),
                        number: event.number.unwrap_or_default(),
                        kind: ItemKind::Pull,
                    },
                    cause: run.cause.clone(),
                }
            }
        };
        let Some(project) = self.projects.iter().find(|p| &p.path == root) else {
            let folder = root.display().to_string();
            return Err(t!("palette-rule-folder-gone", folder = folder)
                .to_string()
                .into());
        };
        if project.is_remote() {
            return Err(t!("automations-server-environment").to_string().into());
        }
        let (repo, name, base) = (
            project.path.clone(),
            project.name.to_string(),
            project.base.clone(),
        );
        // A row shows in the sidebar while git works.
        let row = place.row();
        self.pending_envs.push(PendingEnv {
            repo: repo.clone(),
            name: row.clone(),
        });
        let run = run.id;
        cx.spawn_in(window, async move |this, cx| {
            let at = repo.clone();
            let made = cx
                .background_spawn(crate::guard::task_or(
                    async move { place.make(&at, &name, base.as_deref()) },
                    |panicked| Err(panicked.to_string().into()),
                ))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let shown = this
                    .pending_envs
                    .iter()
                    .position(|p| p.repo == repo && p.name == row);
                if let Some(at) = shown {
                    this.pending_envs.remove(at);
                }
                cx.notify();
                match made {
                    Ok(made) => this.run_env_made(run, &repo, made, show, window, cx),
                    Err(why) => this.run_folder_made(run, Err(why), show, window, cx),
                }
            });
        })
        .detach();
        cx.notify();
        Ok(Folder::Making)
    }

    /// Starts run `run` of `a` in the folder that is there already, once
    /// GitHub said whose work it is about.
    fn vet_run(
        &mut self,
        run: u64,
        a: Automation,
        vet: Vet,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let vetted = cx
                .background_spawn(crate::guard::task_or(
                    async move { vet.passes() },
                    |panicked| Err(panicked.to_string().into()),
                ))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Looked up again: it can be gone by now.
                let folder = vetted.and_then(|()| Ok(this.old_folder(&a)?));
                this.run_folder_made(run, folder, show, window, cx);
            });
        })
        .detach();
    }

    /// The main checkout, or the environment `a` names.
    fn old_folder(&self, a: &Automation) -> Result<PathBuf, String> {
        if let RunsIn::Environment(path) = &a.runs_in {
            let here = model::Remote::is_path(path) || path.is_dir();
            return if here && self.find_env(path).is_some() && !self.being_cleaned_up(path) {
                Ok(path.clone())
            } else {
                Err(Skip::EnvironmentGone.describe())
            };
        }
        let root = a.project.clone().unwrap_or_default();
        let project = self.projects.iter().find(|p| p.path == root);
        project.and_then(main_env).ok_or_else(|| {
            let folder = root.display().to_string();
            t!("palette-rule-folder-gone", folder = folder).to_string()
        })
    }

    /// The folder `a` works in, when that is known before it runs.
    pub(super) fn known_folder(&self, a: &Automation) -> Option<PathBuf> {
        let old = matches!(a.runs_in, RunsIn::Main | RunsIn::Environment(_));
        (old && needs_folder(a))
            .then(|| self.old_folder(a).ok())
            .flatten()
    }

    /// Lists the environment and runs the project's setup in a new one. The
    /// steps start after it: a command would miss what it installs.
    fn run_env_made(
        &mut self,
        run: u64,
        repo: &Path,
        made: Made,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Made {
            path,
            branch,
            created,
            fresh,
        } = made;
        if self.being_cleaned_up(&path) {
            let gone = Err(Skip::EnvironmentGone.describe().into());
            return self.run_folder_made(run, gone, show, window, cx);
        }
        let setup = match self.list_env(repo, &branch, &path, created, cx) {
            Ok(setup) => setup,
            // Its text is for Linear.
            Err(_) => {
                let folder = repo.display().to_string();
                let gone = t!("palette-rule-folder-gone", folder = folder);
                return self.run_folder_made(run, Err(gone.to_string().into()), show, window, cx);
            }
        };
        // Only one made for this run alone goes by itself later on.
        let made_for = self.automation_run(run).filter(|_| fresh).map(|r| ByRun {
            run,
            automation: r.automation,
        });
        if made_for.is_some()
            && let Some(env) = self.find_env_mut(&path)
        {
            env.made_for = made_for;
        }
        // The sandbox learns of the folder before an agent starts there.
        self.save(cx);
        // Stopped while git worked: nothing starts in it any more.
        let setup = setup.filter(|_| self.automation_goes(run));
        let Some(script) = setup else {
            return self.run_folder_made(run, Ok(path), show, window, cx);
        };
        let exit = match ExitFile::new() {
            Ok(exit) => exit,
            Err(e) => {
                return self.run_folder_made(run, Err(e.to_string().into()), show, window, cx);
            }
        };
        let terminal = self
            .run_and_tell(&path, &script, Vec::new(), &exit.path(), false, window, cx)
            .and_then(|at| self.find_env(&path)?.terminals.get(at))
            .map(|tab| tab.terminal.entity_id());
        let Some(terminal) = terminal else {
            let failed = t!("palette-cmd-rule-no-terminal", command = script);
            return self.run_folder_made(run, Err(failed.to_string().into()), show, window, cx);
        };
        let env = path.clone();
        // Stopping the run ends its setup too.
        let at = (env.clone(), terminal);
        self.automations.terminals.insert(run, at);
        self.when_command_ends(
            env,
            terminal,
            ExitFrom::File(exit),
            window,
            cx,
            move |this, end, window, cx| {
                this.automations.terminals.remove(&run);
                let made = match end {
                    CommandEnd::Exited(0) => Ok(path),
                    CommandEnd::Exited(code) => Err(t!("automations-setup-failed", code = code)
                        .to_string()
                        .into()),
                    CommandEnd::Closed | CommandEnd::Unknown => {
                        Err(t!("automations-setup-stopped").to_string().into())
                    }
                };
                this.run_folder_made(run, made, show, window, cx);
            },
        );
    }

    fn run_folder_made(
        &mut self,
        run: u64,
        made: Result<PathBuf, NoFolder>,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_engine(show, window, cx, |engine, facts, desk| {
            engine.folder_made(run, made, facts, desk)
        });
    }
}

/// An environment to make or find.
enum Place {
    /// On a new branch with this name, or the next free one.
    New {
        branch: String,
        /// Looked into before anything is made.
        vet: Option<Vet>,
    },
    /// On the branch of a pull request, for a run with this cause.
    Pull { item: ItemRef, cause: Cause },
}

/// What an unattended run is about, to be looked into before it starts.
struct Vet {
    source: Source,
    cause: Cause,
}

impl Vet {
    /// Runs `gh`: not for the UI thread.
    fn passes(&self) -> Result<(), NoFolder> {
        vet(&self.source, &self.cause)
    }
}

impl Place {
    /// What the sidebar calls it while it is made.
    fn row(&self) -> String {
        match self {
            Self::New { branch, .. } => branch.clone(),
            Self::Pull { item, .. } => format!("#{}", item.number),
        }
    }

    /// Runs git and `gh`: not for the UI thread.
    fn make(&self, repo: &Path, project: &str, base: Option<&str>) -> Result<Made, NoFolder> {
        match self {
            Self::New { branch, vet } => {
                vet.as_ref().map_or(Ok(()), Vet::passes)?;
                Ok(new_env(repo, project, branch, base)?)
            }
            Self::Pull { item, cause } => {
                let read = unattended(item, cause)?;
                pull_env(repo, project, &read, cause)
            }
        }
    }
}
