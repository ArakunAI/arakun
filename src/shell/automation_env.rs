//! Where a run of an automation works: the main checkout, an environment it
//! names, a new one, or the one of the pull request that started it. A new
//! one is made in the background, and the run starts once it is there.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gpui::{AppContext as _, Context, Window};

use super::automations::{main_env, needs_folder};
use super::{PendingEnv, Shell};
use crate::automation::{Automation, ByRun, Cause, Event, ExitFile, Folder, Run, RunsIn, Skip};
use crate::git;
use crate::github::pr::{ItemKind, ItemRef};
use crate::github::watched::{Unattended, unattended};
use crate::linear::env::why;
use crate::model;
use crate::t;

/// The longest name a new environment's branch gets from its automation.
const NAME_MAX: usize = 40;

/// The worktree made or found for a run.
#[derive(Debug)]
struct Made {
    path: PathBuf,
    branch: String,
    /// False for one that was there already.
    created: bool,
    /// Made for this run alone: no other run and no person asked for it.
    fresh: bool,
}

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
    ) -> Result<Folder, String> {
        if !needs_folder(a) {
            return Ok(Folder::None);
        }
        let Some(root) = &a.project else {
            return Err(t!("palette-rule-no-folder").to_string());
        };
        let place = match &a.runs_in {
            RunsIn::Main | RunsIn::Environment(_) => return self.old_folder(a).map(Folder::At),
            RunsIn::NewEachTime => Place::New(branch_name(&a.name)),
            RunsIn::PullRequest => {
                let event = event.filter(|e| e.number.is_some());
                let event = event.ok_or_else(|| t!("automations-no-pull-request").to_string())?;
                Place::Pull {
                    item: ItemRef {
                        repo: event.repo.clone(),
                        number: event.number.unwrap_or_default(),
                        kind: ItemKind::Pull,
                    },
                    by_itself: matches!(run.cause, Cause::Event { .. } | Cause::Schedule),
                }
            }
        };
        let Some(project) = self.projects.iter().find(|p| &p.path == root) else {
            let folder = root.display().to_string();
            return Err(t!("palette-rule-folder-gone", folder = folder).to_string());
        };
        if project.is_remote() {
            return Err(t!("automations-server-environment").to_string());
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
                    |panicked| Err(panicked.to_string()),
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
            let gone = Err(Skip::EnvironmentGone.describe());
            return self.run_folder_made(run, gone, show, window, cx);
        }
        let setup = match self.list_env(repo, &branch, &path, created, cx) {
            Ok(setup) => setup,
            // Its text is for Linear.
            Err(_) => {
                let folder = repo.display().to_string();
                let gone = t!("palette-rule-folder-gone", folder = folder);
                return self.run_folder_made(run, Err(gone.to_string()), show, window, cx);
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
            Err(e) => return self.run_folder_made(run, Err(e.to_string()), show, window, cx),
        };
        let terminal = self
            .run_and_tell(&path, &script, Vec::new(), &exit.path(), false, window, cx)
            .and_then(|at| self.find_env(&path)?.terminals.get(at))
            .map(|tab| tab.terminal.entity_id());
        let Some(terminal) = terminal else {
            let failed = t!("palette-cmd-rule-no-terminal", command = script);
            return self.run_folder_made(run, Err(failed.to_string()), show, window, cx);
        };
        let env = path.clone();
        // Stopping the run ends its setup too.
        let at = (env.clone(), terminal);
        self.automations.terminals.insert(run, at);
        self.when_command_ends(
            env,
            terminal,
            exit,
            window,
            cx,
            move |this, code, window, cx| {
                this.automations.terminals.remove(&run);
                let made = match code {
                    Some(0) => Ok(path),
                    Some(code) => Err(t!("automations-setup-failed", code = code).to_string()),
                    None => Err(t!("automations-setup-stopped").to_string()),
                };
                this.run_folder_made(run, made, show, window, cx);
            },
        );
    }

    fn run_folder_made(
        &mut self,
        run: u64,
        made: Result<PathBuf, String>,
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
    New(String),
    /// On the branch of a pull request. `by_itself`: nobody asked for this run.
    Pull { item: ItemRef, by_itself: bool },
}

impl Place {
    /// What the sidebar calls it while it is made.
    fn row(&self) -> String {
        match self {
            Self::New(name) => name.clone(),
            Self::Pull { item, .. } => format!("#{}", item.number),
        }
    }

    /// Runs git and `gh`: not for the UI thread.
    fn make(&self, repo: &Path, project: &str, base: Option<&str>) -> Result<Made, String> {
        match self {
            Self::New(name) => new_env(repo, project, name, base),
            Self::Pull { item, by_itself } => {
                let read = unattended(item).map_err(|e| e.text())?;
                pull_env(repo, project, &read, *by_itself)
            }
        }
    }
}

/// Why git could not make it.
fn failed(e: anyhow::Error) -> String {
    let error = e.to_string();
    t!("automations-environment-failed", why = why(&error)).to_string()
}

/// The name of an automation as a branch: `Weekly changelog` is
/// `weekly-changelog`.
fn branch_name(automation: &str) -> String {
    let mut name = String::new();
    for c in automation.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
    }
    let short: String = name.chars().take(NAME_MAX).collect();
    match short.trim_matches('-') {
        "" => "automation".into(),
        short => short.into(),
    }
}

/// `name`, or with the first number from 2 that makes it free: `name-2`. One
/// that is the folder of a branch (`name/x`) is not free to git either.
fn free_name(name: &str, taken: &[String]) -> String {
    let is_free = |n: &str| {
        !taken.iter().any(|t| {
            let t = t.to_lowercase();
            t == n || t.strip_prefix(n).is_some_and(|rest| rest.starts_with('/'))
        })
    };
    std::iter::once(name.to_string())
        .chain((2..).map(|i| format!("{name}-{i}")))
        .find(|n| is_free(n))
        .unwrap_or_default()
}

/// A worktree on a new branch from the project's base, `name` or the next
/// free one.
fn new_env(repo: &Path, project: &str, name: &str, base: Option<&str>) -> Result<Made, String> {
    // One at a time, so two runs at once don't pick the same name.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if !git::has_commits(repo).map_err(failed)? {
        return Err(t!("automations-no-commits").to_string());
    }
    let base = git::new_env_base(repo, base);
    let branches = git::branches(repo).map_err(failed)?;
    let remote = branches.remote.iter().filter_map(|b| b.split_once('/'));
    let taken: Vec<String> = remote
        .map(|(_, branch)| branch.to_string())
        .chain(branches.local.iter().cloned())
        .collect();
    let branch = free_name(name, &taken);
    let path = model::worktree_path(project, &branch);
    git::add_worktree(repo, &path, &branch, base.as_deref(), true).map_err(|e| {
        // A checkout hook that fails leaves the worktree behind.
        if path.exists() {
            let _ = git::remove_worktree(repo, &path, Some(&branch));
        }
        failed(e)
    })?;
    Ok(Made {
        path,
        branch,
        created: true,
        fresh: true,
    })
}

/// The worktree on the pull request's branch, made when there is none.
fn pull_env(
    repo: &Path,
    project: &str,
    read: &Unattended,
    by_itself: bool,
) -> Result<Made, String> {
    let target = &read.target;
    // An agent and a command run what is in the folder: a hook, a test. Anyone
    // can open a pull request from a fork, so a person has to ask for that.
    if by_itself && !read.trusted {
        return Err(t!("automations-fork", number = target.number).to_string());
    }
    if !git::branch_arg_ok(repo, &target.branch) {
        return Err(t!("automations-bad-branch", number = target.number).to_string());
    }
    let roots = [(repo.to_path_buf(), project.to_string())];
    let Some((_, path, created)) = super::github::pull_env(&roots, target).map_err(failed)? else {
        let slug = target.repo.as_str();
        return Err(t!("automations-other-repository", repo = slug).to_string());
    };
    // Files don't change under work that is not committed yet. An untracked
    // file is often the setup's, and git never overwrites one.
    let is_work = |c: &git::Change| c.kind != git::ChangeKind::Untracked;
    if created || git::status(&path).is_ok_and(|changes| !changes.iter().any(is_work)) {
        catch_up(repo, &path, read);
    }
    Ok(Made {
        path,
        branch: target.branch.clone(),
        created,
        fresh: false,
    })
}

/// The branch can be behind the pull request, when someone pushed from
/// elsewhere: moves it forward to there, or the run would work on old code.
/// One with commits of its own stays as it is.
fn catch_up(repo: &Path, path: &Path, read: &Unattended) {
    let Some(remote) = git::remote_for(repo, &read.target.repo) else {
        return;
    };
    let head = format!("refs/pull/{}/head", read.target.number);
    let _ = git::fetch_ref(path, &remote, &head)
        .and_then(|()| git::read(path, &["merge", "--ff-only", "--quiet", "FETCH_HEAD"]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::pr::PullTarget;

    /// A repository with a commit, and a clone of it, gone at the end.
    struct Repos {
        root: PathBuf,
        origin: PathBuf,
        clone: PathBuf,
        /// Names the folder its worktrees go in.
        project: String,
    }

    impl Repos {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("arakun-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            // `remote_for` reads `owner/name` from the end of its address.
            let origin = root.join("o").join("r");
            std::fs::create_dir_all(&origin).unwrap();
            let clone = root.join("clone");
            run(&origin, &["init", "-qb", "main"]);
            commit(&origin, "Start");
            let folder = origin.display().to_string().replace('\\', "/");
            let url = format!("file:///{}", folder.trim_start_matches('/'));
            run(&origin, &["clone", "-q", &url, clone.to_str().unwrap()]);
            Self {
                project: format!("{name}-{}", std::process::id()),
                root,
                origin,
                clone,
            }
        }

        /// Pull request 64 is at the origin's newest commit.
        fn open_pull(&self) -> String {
            run(&self.origin, &["update-ref", "refs/pull/64/head", "HEAD"]);
            run(&self.origin, &["rev-parse", "HEAD"])
        }
    }

    impl Drop for Repos {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
            let _ = std::fs::remove_dir_all(model::workspaces_root().join(&self.project));
        }
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        let out = git::git(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn commit(dir: &Path, text: &str) {
        run(dir, &["commit", "--allow-empty", "-qm", text]);
    }

    fn pull(branch: &str, trusted: bool) -> Unattended {
        Unattended {
            target: PullTarget {
                repo: "o/r".into(),
                number: 64,
                branch: branch.into(),
                track: false,
            },
            trusted,
        }
    }

    #[test]
    fn an_automations_name_becomes_a_branch() {
        for (name, branch) in [
            ("Weekly changelog", "weekly-changelog"),
            ("  Fix: failing -- checks!  ", "fix-failing-checks"),
            ("Überblick", "überblick"),
            ("../../etc; rm -rf ~", "etc-rm-rf"),
            ("--force", "force"),
            ("🦝", "automation"),
            ("HEAD", "head"),
        ] {
            assert_eq!(branch_name(name), branch);
        }
        let long = branch_name(&"a long name ".repeat(10));
        assert!(long.len() <= NAME_MAX && !long.ends_with('-'));
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let taken = ["main", "brief", "Brief-2", "docs/api"].map(String::from);
        assert_eq!(free_name("tests", &taken), "tests");
        assert_eq!(free_name("brief", &taken), "brief-3");
        // Git keeps a branch as a file, and `docs` is a folder by now.
        assert_eq!(free_name("docs", &taken), "docs-2");
    }

    #[test]
    fn each_run_gets_a_fresh_environment_from_the_default_branch() {
        let repos = Repos::new("run-new");
        // Pushed after the clone was made, and not in it yet.
        commit(&repos.origin, "Newer");
        let newest = run(&repos.origin, &["rev-parse", "HEAD"]);
        let first = new_env(&repos.clone, &repos.project, "brief", None).unwrap();
        let second = new_env(&repos.clone, &repos.project, "brief", None).unwrap();
        assert_eq!((first.branch.as_str(), first.created), ("brief", true));
        assert_eq!(second.branch, "brief-2");
        assert_ne!(first.path, second.path);
        for made in [&first, &second] {
            assert!(made.fresh);
            assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), newest);
        }
    }

    #[test]
    fn a_pull_request_gets_the_environment_on_its_branch() {
        let repos = Repos::new("run-pull");
        run(&repos.origin, &["checkout", "-qb", "fix"]);
        commit(&repos.origin, "Fix");
        let head = repos.open_pull();
        let get =
            |pull: &Unattended, by_itself| pull_env(&repos.clone, &repos.project, pull, by_itself);
        let made = get(&pull("fix", true), true).unwrap();
        // The next run on it works there too: no run's own.
        assert!(made.created && !made.fresh);
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);
        let again = get(&pull("fix", true), true).unwrap();
        assert_eq!(
            (again.path.as_path(), again.created),
            (made.path.as_path(), false)
        );

        // Someone pushed to the pull request from elsewhere. What the setup
        // left behind is nobody's work.
        std::fs::write(made.path.join("built"), "").unwrap();
        commit(&repos.origin, "From elsewhere");
        let head = repos.open_pull();
        assert_eq!(get(&pull("fix", true), true).unwrap().path, made.path);
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);
        // Work that is not committed yet stays as it is.
        std::fs::write(made.path.join("draft"), "mine").unwrap();
        run(&made.path, &["add", "draft"]);
        commit(&repos.origin, "Again");
        repos.open_pull();
        get(&pull("fix", true), true).unwrap();
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);
        run(&made.path, &["rm", "-qf", "draft"]);
        std::fs::remove_file(made.path.join("built")).unwrap();

        // The environment went, its branch stayed, and the pull request moved.
        git::remove_worktree(&repos.clone, &made.path, None).unwrap();
        commit(&repos.origin, "More");
        let head = repos.open_pull();
        let made = get(&pull("fix", true), true).unwrap();
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);

        // Someone else's fork: only when a person asks.
        let refused = get(&pull("pr-64", false), true);
        assert!(refused.unwrap_err().contains("fork"));
        assert!(get(&pull("pr-64", false), false).is_ok());
        // Not a branch but an option.
        let bad = get(&pull("--force", true), true);
        assert!(bad.is_err());
        // Another repository than the project's.
        let mut other = pull("fix", true);
        other.target.repo = "o/other".into();
        let why = get(&other, true).unwrap_err();
        assert!(why.contains("o/other"), "{why}");
    }
}
