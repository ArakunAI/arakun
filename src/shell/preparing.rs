//! A first prompt opens its session at once. When it needs a worktree of its
//! own, the environment is listed and its session shown while git makes the
//! folder; the agent starts once it is there. Until the agent has the prompt,
//! Stop gives it back to the composer it was written in.

use std::path::{Path, PathBuf};

use super::sessions::{QueuedPrompt, queued_from, summary};
use super::*;
use crate::t;

/// A session whose first prompt has not reached its agent.
pub(super) struct Opening {
    pub(super) env: PathBuf,
    pub(super) id: SharedString,
    pub(super) prompt: QueuedPrompt,
}

/// Where a new environment starts from: its branch's name and commit.
pub(super) struct StartPoint {
    project: String,
    branch: String,
    base: Option<String>,
    used: crate::env_name::Used,
}

impl StartPoint {
    /// Asks the Git server for the newest base. None before the first commit:
    /// there is nothing to branch from, and the session starts in the main checkout.
    pub(super) fn find(
        repo: &Path,
        project: String,
        name: String,
        mut used: crate::env_name::Used,
        start: Option<&str>,
    ) -> anyhow::Result<Option<Self>> {
        let local = match git::branches(repo) {
            Ok(b) => {
                used.add_branches(&b.local);
                used.add_remote_branches(&b.remote);
                b.local
            }
            Err(_) => Vec::new(),
        };
        let clash = local.contains(&name) || used.is_taken(&name);
        if !git::has_commits(repo)? {
            return Ok(None);
        }
        let mut point = Self {
            project,
            branch: name,
            base: git::new_env_base(repo, start),
            used,
        };
        // A branch can already have the random name; git would check it out instead.
        if clash {
            point.rename();
        }
        Ok(Some(point))
    }

    fn rename(&mut self) {
        self.branch = crate::env_name::random(|n| {
            n == self.branch
                || self.used.is_taken(n)
                || crate::dialogs::folder_taken(&self.project, n)
        });
    }

    /// Makes the worktree, in `folder` or in one named after the branch, with
    /// another name when git refuses the first. Gives back its folder and branch.
    pub(super) fn add(
        mut self,
        repo: &Path,
        folder: Option<&Path>,
    ) -> anyhow::Result<(PathBuf, String)> {
        let mut result = Err(anyhow::anyhow!("not tried"));
        for _ in 0..2 {
            let path = folder.map_or_else(
                || crate::model::worktree_path(&self.project, &self.branch),
                Path::to_path_buf,
            );
            let ours = !path.exists();
            result = git::add_worktree(repo, &path, &self.branch, self.base.as_deref(), true)
                .map(|()| (path.clone(), self.branch.clone()));
            if result.is_ok() {
                break;
            }
            // A hook that failed leaves the worktree there: in the way of the
            // next try when the folder is always the same.
            if folder.is_some() && ours && path.exists() {
                let _ = git::remove_worktree(repo, &path, Some(&self.branch));
            }
            self.rename();
        }
        result
    }
}

/// The prompts one after another, as one text to edit.
fn joined(texts: impl IntoIterator<Item = String>) -> String {
    let kept: Vec<String> = texts
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    kept.join("\n\n")
}

impl Shell {
    /// Lists a new environment of project `pi` and opens `prompt`'s session in
    /// it, while its worktree is made in the background.
    pub(super) fn prepare_session(
        &mut self,
        pi: usize,
        prompt: QueuedPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.projects.get(pi) else {
            return;
        };
        let name = self.free_env_name(project);
        let path = crate::model::worktree_path(&project.name, &name);
        let mut env = Environment::new(path.clone(), Some(name.clone()), false);
        env.placeholder = Some(name);
        env.follow_branch();
        env.making = true;
        let (agent, tab) = (prompt.agent(), prompt.tab());
        let (text, from) = prompt.clone().settle_in(&mut env);
        self.projects[pi].environments.push(env);
        let ei = self.projects[pi].environments.len() - 1;
        self.select_env(pi, ei, window, cx);
        let title = summary(&text);
        let Some(id) = self.start_session_in(&path, agent, title, text, true, window, cx) else {
            return;
        };
        if let Some(opening) = self.openings.iter_mut().find(|o| o.id == id) {
            opening.prompt = prompt;
        }
        self.close_written_tab(tab, &from, window, cx);
        self.focus_composer(window, cx);
        self.make_folder(&path, window, cx);
    }

    /// A random name for a new environment that nothing uses yet.
    pub(super) fn free_env_name(&self, project: &Project) -> String {
        let used = crate::dialogs::used_by(project);
        crate::env_name::random(|n| {
            self.pending_envs
                .iter()
                .any(|p| p.repo == project.path && p.name == n)
                || used.is_taken(n)
                || crate::dialogs::folder_taken(&project.name, n)
        })
    }

    /// Makes the worktree of the listed environment at `path`, then starts the
    /// agents of the sessions that wait for it.
    pub(super) fn make_folder(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pi, ei)) = self.env_position(path) else {
            return;
        };
        let project = &self.projects[pi];
        let (repo, project_name) = (project.path.clone(), project.name.to_string());
        let start = project.base.clone();
        let name = project.environments[ei].branch.to_string();
        let used = crate::dialogs::used_by_others(project, path);
        let path = path.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let at = repo.clone();
            let point = cx
                .background_spawn(crate::guard::task(async move {
                    StartPoint::find(&at, project_name, name, used, start.as_deref())
                }))
                .await;
            let made = match point {
                Ok(Some(point)) => {
                    let wanted = this.update(cx, |this, cx| {
                        let wanted = this.env_position(&path).is_some();
                        for thread in this.threads_in(&path) {
                            thread.update(cx, |t, cx| t.folder_copying(cx));
                        }
                        if !wanted {
                            this.called_off.retain(|p| *p != path);
                        }
                        wanted
                    });
                    if !matches!(wanted, Ok(true)) {
                        return;
                    }
                    let (at, folder) = (repo.clone(), path.clone());
                    cx.background_spawn(crate::guard::task(async move {
                        point
                            .add(&at, Some(&folder))
                            .map(|(_, branch)| Some(branch))
                    }))
                    .await
                }
                Ok(None) => Ok(None),
                Err(e) => Err(e),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.folder_done(&repo, &path, made, window, cx)
            });
        })
        .detach();
    }

    fn folder_done(
        &mut self,
        repo: &Path,
        path: &Path,
        made: anyhow::Result<Option<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pi, ei)) = self.env_position(path) else {
            // Called off while git worked: nobody wants it any more.
            match made {
                Ok(Some(branch)) => self.discard_worktree(repo, path, branch, cx),
                _ => self.called_off.retain(|p| p != path),
            }
            return;
        };
        match made {
            Ok(Some(branch)) => {
                let env = &mut self.projects[pi].environments[ei];
                env.making = false;
                env.placeholder = Some(branch.clone());
                env.set_branch(Some(branch));
                crate::telemetry::capture(
                    crate::telemetry::events::ENVIRONMENT_CREATED,
                    &[("auto_name", "true")],
                );
                crate::telemetry::count(crate::telemetry::Counter::WorktreeCreated);
                // The sandbox learns of the folder before an agent starts there.
                self.save(cx);
                self.folder_ready(path, cx);
                self.refresh_project(pi, cx);
                if self.has_projects() && self.env().path == path {
                    self.refresh_visible(cx);
                    self.ensure_terminal(window, cx);
                    if self.panel.tab == PanelTab::Explorer {
                        self.ensure_explorer(cx);
                    }
                }
                // Without the focus: the user may be typing the next message.
                if let Some(script) = self.projects.get(pi).and_then(|p| p.setup.clone()) {
                    self.run_in_terminal(path, &script, false, window, cx);
                }
            }
            Ok(None) => {
                let ids: Vec<SharedString> = self.projects[pi].environments[ei]
                    .sessions
                    .iter()
                    .map(|s| s.id.clone())
                    .collect();
                let prompts: Vec<QueuedPrompt> =
                    ids.iter().map(|id| self.take_back(path, id, cx)).collect();
                self.forget_envs(&[path.to_path_buf()], window, cx);
                for prompt in prompts {
                    self.use_checkout(repo, Some(prompt), window, cx);
                }
            }
            Err(e) => {
                let why = format!("{}\n{e:#}", t!("opening-env-failed"));
                for thread in self.threads_in(path) {
                    thread.update(cx, |t, cx| t.folder_failed(why.clone(), cx));
                }
            }
        }
        cx.notify();
    }

    /// Starts the agents that waited for the folder at `path`, with the files
    /// their prompts mention as they are found from there.
    fn folder_ready(&mut self, path: &Path, cx: &mut Context<Self>) {
        let mut named = None;
        for thread in self.threads_in(path) {
            let Some(text) = thread.read(cx).opening_text() else {
                thread.update(cx, |t, cx| t.folder_made(None, cx));
                continue;
            };
            let from = self
                .openings
                .iter()
                .find(|o| o.env == path)
                .map(|o| o.prompt.from().to_path_buf());
            named.get_or_insert((text.clone(), thread.read(cx).kind()));
            let text = match from {
                Some(from) => crate::agent::attach::move_mentions(&text, &from, path),
                None => text,
            };
            thread.update(cx, |t, cx| t.folder_made(Some(text), cx));
        }
        if let Some((text, agent)) = named {
            self.name_after_first_prompt(path, &text, agent, cx);
        }
    }

    fn threads_in(&self, path: &Path) -> Vec<Entity<crate::agent::Thread>> {
        self.find_env(path)
            .into_iter()
            .flat_map(|e| &e.sessions)
            .filter_map(|s| s.live.as_ref().map(|l| l.thread.clone()))
            .collect()
    }

    /// Removes a worktree made for a session that was called off meanwhile.
    fn discard_worktree(
        &mut self,
        repo: &Path,
        path: &Path,
        branch: String,
        cx: &mut Context<Self>,
    ) {
        let (repo, path) = (repo.to_path_buf(), path.to_path_buf());
        cx.spawn(async move |this, cx| {
            let (r, p) = (repo.clone(), path.clone());
            let removed = cx
                .background_spawn(crate::guard::task(async move {
                    git::remove_worktree(&r, &p, Some(&branch))
                }))
                .await;
            if let Err(e) = removed {
                eprintln!("arakun: could not remove {}: {e:#}", path.display());
            }
            let _ = this.update(cx, |this, cx| {
                this.called_off.retain(|p| *p != path);
                if let Some(pi) = this.projects.iter().position(|p| p.path == repo) {
                    this.refresh_project(pi, cx);
                }
            });
        })
        .detach();
    }

    /// What session `id` was asked and its agent has not seen, as a prompt to
    /// put back or start elsewhere.
    fn take_back(&mut self, path: &Path, id: &str, cx: &mut Context<Self>) -> QueuedPrompt {
        let thread = self
            .session_mut(path, id)
            .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()));
        let unsent = thread.map_or_else(Vec::new, |t| t.update(cx, |t, _| t.take_unsent()));
        let known = self.openings.iter().position(|o| o.id.as_ref() == id);
        let mut prompt = match known {
            Some(i) => self.openings.swap_remove(i).prompt,
            None => match self.find_env(path) {
                Some(env) => queued_from(env, String::new()),
                None => queued_from(self.env(), String::new()),
            },
        };
        if !unsent.is_empty() {
            prompt.set_text(joined(unsent));
        }
        prompt
    }

    /// Stop before the agent has the first prompt of session `id`: the session
    /// goes, with its environment when that is still being made, and what the
    /// user wrote is back in the composer it was written in.
    pub(super) fn call_off(
        &mut self,
        path: &Path,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pi, ei)) = self.env_position(path) else {
            return;
        };
        let making = self.projects[pi].environments[ei].making;
        let working = self.threads_in(path).iter().any(|t| {
            matches!(
                t.read(cx).opening_folder(),
                Some(crate::agent::Folder::Making { .. })
            )
        });
        let mut prompt = self.take_back(path, id, cx);
        if making {
            let typed = self
                .composer
                .read(cx)
                .draft(path)
                .map(|d| d.text.to_string());
            prompt.set_text(joined(
                std::iter::once(prompt.text().to_string()).chain(typed),
            ));
            if working {
                self.called_off.push(path.to_path_buf());
            }
            self.forget_envs(&[path.to_path_buf()], window, cx);
            if self.find_env(prompt.from()).is_none()
                && let Some(checkout) = self
                    .projects
                    .get(pi)
                    .and_then(|p| p.environments.iter().find(|e| e.is_checkout))
            {
                prompt.set_from(checkout.path.clone());
            }
        } else {
            prompt.set_from(path.to_path_buf());
        }
        if let Some((pi, ei)) = self.env_position(prompt.from())
            && self.env().path != prompt.from()
        {
            self.select_env(pi, ei, window, cx);
        }
        if !making {
            self.remove_session(id, window, cx);
        }
        self.show_new_session_tab(window, cx);
        self.unqueue(prompt, cx);
        self.save(cx);
    }

    /// `draft` of the environment at `env` as the state saves it, with the
    /// prompts written there whose environment is still being made: that one is
    /// not saved, and closing Arakun meanwhile must not lose them.
    pub(super) fn draft_to_save(
        &self,
        env: &Path,
        draft: Option<state::SavedDraft>,
    ) -> Option<state::SavedDraft> {
        let unsent: Vec<String> = self
            .openings
            .iter()
            .filter(|o| o.prompt.from() == env && self.find_env(&o.env).is_some_and(|e| e.making))
            .map(|o| o.prompt.text().to_string())
            .collect();
        if unsent.is_empty() {
            return draft;
        }
        let (typed, _, files) = draft.unwrap_or_default();
        let text = joined(unsent.into_iter().chain([typed]));
        Some((text.clone(), text.len(), files))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder for one test, gone when dropped.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("arakun-preparing-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn repo(dir: &Path) {
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&["branch", "env-taken-name"]);
    }

    fn find(repo: &Path, name: &str) -> StartPoint {
        StartPoint::find(repo, "p".into(), name.into(), Default::default(), None)
            .unwrap()
            .expect("the repository has a commit")
    }

    #[test]
    fn a_taken_branch_gets_another_name_in_the_same_folder() {
        let dir = Temp::new("taken");
        let main = dir.0.join("main");
        std::fs::create_dir(&main).unwrap();
        repo(&main);
        let folder = dir.0.join("env-taken-name");
        let (path, branch) = find(&main, "env-taken-name")
            .add(&main, Some(&folder))
            .unwrap();
        assert_eq!(path, folder);
        assert_ne!(branch, "env-taken-name");
        assert!(folder.join(".git").exists());
    }

    #[test]
    fn nothing_to_branch_from_before_the_first_commit() {
        let dir = Temp::new("empty");
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(&dir.0)
                .args(["init", "-q"])
                .output()
                .unwrap()
                .status
                .success()
        );
        let point = StartPoint::find(
            &dir.0,
            "p".into(),
            "env-a-b".into(),
            Default::default(),
            None,
        );
        assert!(point.unwrap().is_none());
    }

    #[test]
    fn prompts_join_without_the_empty_ones() {
        let texts = ["first ", "", " second"].map(String::from);
        assert_eq!(joined(texts), "first\n\nsecond");
    }
}
