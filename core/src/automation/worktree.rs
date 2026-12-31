//! The environments runs work in: a fresh worktree for each run, or the one
//! on the branch of a pull request. Everything here runs git: not for the UI
//! thread.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

use super::host::needs_folder;
use super::{Automation, Cause, Event, EventKind, NoFolder, Skip};
use crate::git;
use crate::linear::env::why;
use crate::model;
use crate::t;

/// The longest name a new environment's branch gets from its automation.
const NAME_MAX: usize = 40;

/// The worktree made or found for a run.
#[derive(Debug)]
pub struct Made {
    pub path: PathBuf,
    pub branch: String,
    /// False for one that was there already.
    pub created: bool,
    /// Made for this run alone: no other run and no person asked for it.
    pub fresh: bool,
}

/// Why git could not make it.
fn failed(e: anyhow::Error) -> String {
    let error = e.to_string();
    t!("automations-environment-failed", why = why(&error)).to_string()
}

/// The name of an automation as a branch: `Weekly changelog` is
/// `weekly-changelog`.
pub fn branch_name(automation: &str) -> String {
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
pub fn new_env(repo: &Path, project: &str, name: &str, base: Option<&str>) -> Result<Made, String> {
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

/// The branch of a pull request, for work without a person looking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullBranch {
    /// `owner/name`.
    pub repo: String,
    pub number: u64,
    /// The local branch it is checked out on.
    pub branch: String,
    /// It is in `repo` itself, so the local one can follow it.
    pub track: bool,
    /// Its code comes from someone who can push to the repository anyway, or
    /// from the reader.
    pub trusted: bool,
}

impl PullBranch {
    /// Reads it with `api`, which asks GitHub's API for a path. For a fork's
    /// pull request that would start a run with `cause` nobody asked for,
    /// `is_me` tells whether a login is the reader's, and when it is not,
    /// GitHub is asked once whether that login can push.
    pub fn read(
        repo: &str,
        number: u64,
        cause: &Cause,
        is_me: impl FnOnce(&str) -> bool,
        api: impl Fn(&str) -> Result<Value, String>,
    ) -> Result<Self, String> {
        let pull = api(&format!("repos/{repo}/pulls/{number}"))?;
        let named = |side: &str| pull[side]["repo"]["full_name"].as_str();
        // A deleted fork has no repository any more.
        let fork = named("head").is_none() || named("head") != named("base");
        let author = pull["user"]["login"].as_str().unwrap_or_default();
        let trusted =
            !fork || !cause.by_a_person() && (is_me(author) || can_push(repo, author, &api));
        Ok(Self {
            repo: repo.into(),
            number,
            branch: if fork {
                // As the app's GitHub tab names it.
                format!("pr-{number}")
            } else {
                pull["head"]["ref"].as_str().unwrap_or_default().to_string()
            },
            track: !fork,
            trusted,
        })
    }

    /// Whether a run with this cause may work for the pull request, or why
    /// not. An agent and a command run what is in the folder, a hook or a
    /// test, and an agent does what it reads. Anyone can open a pull request
    /// from a fork, so a person has to ask for that.
    pub fn lets_work(&self, cause: &Cause) -> Result<(), NoFolder> {
        if cause.by_a_person() || self.trusted {
            return Ok(());
        }
        Err(NoFolder::Skipped(Skip::StrangersFork(Some(self.number))))
    }
}

/// Whether `login` can push to `repo`. The `author_association` of a pull
/// request does not tell: every member of an organization is a MEMBER, also
/// one who can only read this repository. No when GitHub doesn't say, as when
/// the reader can't push there either.
pub fn can_push(repo: &str, login: &str, api: impl Fn(&str) -> Result<Value, String>) -> bool {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    if login.is_empty() || !login.chars().all(is_name) {
        return false;
    }
    // Maintain reads as write here, and triage as read.
    let path = format!("repos/{repo}/collaborators/{login}/permission");
    api(&path).is_ok_and(|p| matches!(p["permission"].as_str(), Some("admin" | "write")))
}

/// What a stranger can have written of the event a run is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Pull {
        repo: String,
        number: u64,
    },
    /// A CI run. One of a pull request goes by the name of its branch, and
    /// the branch of a fork can be called `main` too.
    CiRun {
        repo: String,
        id: u64,
    },
    /// An event that is not known any more, so nobody can be asked about it.
    Unknown,
}

impl Source {
    /// Whose work decides whether a run of `a` may start. None when a person
    /// asked for the run, when its event is about neither, and when nothing in
    /// it works in a folder: a notice may tell of anyone's.
    ///
    /// It holds wherever the run works. In a folder of the project's own code,
    /// an agent still reads what a stranger wrote, with the person's keys
    /// around it.
    pub fn to_vet(a: &Automation, cause: &Cause, event: Option<&Event>) -> Option<Self> {
        if cause.by_a_person() || !needs_folder(a) {
            return None;
        }
        let Some(event) = event else {
            return matches!(cause, Cause::Event { .. }).then_some(Self::Unknown);
        };
        if let Some(number) = event.number {
            let repo = event.repo.clone();
            return Some(Self::Pull { repo, number });
        }
        (event.kind == EventKind::CiFails)
            .then(|| Self::ci_run(&event.run_url).unwrap_or(Self::Unknown))
    }

    /// From its web address, `https://github.com/owner/name/actions/runs/7`.
    fn ci_run(url: &str) -> Option<Self> {
        let (repo, id) = url.split_once("/actions/runs/")?;
        let mut names = repo.rsplit('/');
        let (name, owner) = (names.next()?, names.next()?);
        let id: String = id.chars().take_while(char::is_ascii_digit).collect();
        Some(Self::CiRun {
            repo: format!("{owner}/{name}"),
            id: id.parse().ok()?,
        })
    }

    /// Whether a run with `cause` may start for it, or why not. `is_me` and
    /// `api` as for [`PullBranch::read`].
    pub fn vet(
        &self,
        cause: &Cause,
        is_me: impl FnOnce(&str) -> bool,
        api: impl Fn(&str) -> Result<Value, String>,
    ) -> Result<(), NoFolder> {
        match self {
            Self::Pull { repo, number } => {
                PullBranch::read(repo, *number, cause, is_me, api)?.lets_work(cause)
            }
            Self::CiRun { repo, id } => {
                let run = api(&format!("repos/{repo}/actions/runs/{id}"))
                    .map_err(|why| NoFolder::Skipped(Skip::Unchecked(Some(why))))?;
                let named = |side: &str| run[side]["full_name"].as_str();
                let from = named("head_repository");
                if from.is_some() && from == named("repository") {
                    return Ok(());
                }
                // Whoever started it can be another person than who wrote it.
                let owner = &run["head_repository"]["owner"]["login"];
                let owner = owner.as_str().unwrap_or_default();
                if is_me(owner) || can_push(repo, owner, &api) {
                    return Ok(());
                }
                Err(NoFolder::Skipped(Skip::StrangersFork(None)))
            }
            Self::Unknown => Err(NoFolder::Skipped(Skip::Unchecked(None))),
        }
    }
}

/// The worktree of the repository at `root` on `branch`, the local branch of
/// pull request `number` of `repo`, and whether it was made now. None when no
/// remote of the repository is `repo`.
pub fn on_pull(
    root: &Path,
    project: &str,
    repo: &str,
    number: u64,
    branch: &str,
    track: bool,
) -> anyhow::Result<Option<(PathBuf, bool)>> {
    let Some(remote) = git::remote_for(root, repo) else {
        return Ok(None);
    };
    let trees = git::worktrees(root)?;
    if let Some(tree) = trees
        .into_iter()
        .find(|t| t.branch.as_deref() == Some(branch))
    {
        return Ok(Some((tree.path, false)));
    }
    let path = model::worktree_path(project, branch);
    git::add_pull_worktree(root, &path, &remote, number, branch, track)?;
    Ok(Some((path, true)))
}

/// The worktree on the pull request's branch, made when there is none.
/// `cause` is the run's: a fork's needs a person who asked for it.
pub fn pull_env(
    repo: &Path,
    project: &str,
    pull: &PullBranch,
    cause: &Cause,
) -> Result<Made, NoFolder> {
    pull.lets_work(cause)?;
    if !git::branch_arg_ok(repo, &pull.branch) {
        return Err(t!("automations-bad-branch", number = pull.number)
            .to_string()
            .into());
    }
    let there = on_pull(
        repo,
        project,
        &pull.repo,
        pull.number,
        &pull.branch,
        pull.track,
    );
    let Some((path, created)) = there.map_err(failed)? else {
        let slug = pull.repo.as_str();
        return Err(t!("automations-other-repository", repo = slug)
            .to_string()
            .into());
    };
    // Files don't change under work that is not committed yet. An untracked
    // file is often the setup's, and git never overwrites one.
    let is_work = |c: &git::Change| c.kind != git::ChangeKind::Untracked;
    if created || git::status(&path).is_ok_and(|changes| !changes.iter().any(is_work)) {
        catch_up(repo, &path, pull);
    }
    Ok(Made {
        path,
        branch: pull.branch.clone(),
        created,
        fresh: false,
    })
}

/// The branch can be behind the pull request, when someone pushed from
/// elsewhere: moves it forward to there, or the run would work on old code.
/// One with commits of its own stays as it is.
fn catch_up(repo: &Path, path: &Path, pull: &PullBranch) {
    let Some(remote) = git::remote_for(repo, &pull.repo) else {
        return;
    };
    let head = format!("refs/pull/{}/head", pull.number);
    let _ = git::fetch_ref(path, &remote, &head)
        .and_then(|()| git::read(path, &["merge", "--ff-only", "--quiet", "FETCH_HEAD"]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    fn pull(branch: &str, trusted: bool) -> PullBranch {
        PullBranch {
            repo: "o/r".into(),
            number: 64,
            branch: branch.into(),
            track: false,
            trusted,
        }
    }

    /// GitHub's answers about pull request 64 of `o/r` by `eve`, a member of
    /// the organization, and the paths it was asked.
    fn read(
        head: Value,
        permission: Result<Value, String>,
        cause: &Cause,
        me: &str,
    ) -> (PullBranch, Vec<String>) {
        let asked = std::cell::RefCell::new(Vec::new());
        let api = |path: &str| {
            asked.borrow_mut().push(path.to_string());
            match path {
                "repos/o/r/pulls/64" => Ok(json!({
                    "head": {"ref": "main", "repo": head},
                    "base": {"ref": "main", "repo": {"full_name": "o/r"}},
                    "user": {"login": "eve"},
                    "author_association": "MEMBER",
                })),
                "repos/o/r/collaborators/eve/permission" => permission.clone(),
                _ => Err(String::new()),
            }
        };
        let pull = PullBranch::read("o/r", 64, cause, |login| login == me, api).unwrap();
        (pull, asked.into_inner())
    }

    #[test]
    fn a_forks_code_is_trusted_when_its_author_can_push() {
        let fork = || json!({"full_name": "eve/r"});
        let may = |permission: &str| Ok(json!({"permission": permission, "user": {}}));
        let by_itself = Cause::Schedule;
        for (answer, trusted) in [
            (may("admin"), true),
            (may("write"), true),
            // A member of the organization who can only read this repository.
            (may("read"), false),
            (may("none"), false),
            (Ok(json!({})), false),
            // GitHub does not say.
            (Err(String::new()), false),
        ] {
            let (pull, asked) = read(fork(), answer.clone(), &by_itself, "bob");
            assert_eq!(pull.trusted, trusted, "{answer:?}");
            assert_eq!(asked.len(), 2);
            assert_eq!(pull.lets_work(&by_itself).is_ok(), trusted);
            // A fork's `main` is not this clone's `main`.
            assert_eq!((pull.branch.as_str(), pull.track), ("pr-64", false));
        }
        assert!(!read(Value::Null, may("none"), &by_itself, "bob").0.trusted);
    }

    #[test]
    fn github_is_asked_about_an_author_only_when_that_decides() {
        let fork = || json!({"full_name": "eve/r"});
        let asked = |head, cause: &Cause, me| {
            let (pull, asked) = read(head, Err(String::new()), cause, me);
            assert!(pull.lets_work(cause).is_ok());
            asked.len()
        };
        // In the repository itself: only someone who can push has a branch.
        let own = json!({"full_name": "o/r"});
        assert_eq!(asked(own.clone(), &Cause::Schedule, "bob"), 1);
        let (pull, _) = read(own, Err(String::new()), &Cause::Schedule, "bob");
        assert_eq!((pull.branch.as_str(), pull.track), ("main", true));
        // The reader's own fork, and a person who asked for the run.
        assert_eq!(asked(fork(), &Cause::Schedule, "eve"), 1);
        assert_eq!(asked(fork(), &Cause::ByHand, "bob"), 1);
        // A login goes into a path.
        let never = |_: &str| -> Result<Value, String> { panic!("asked") };
        assert!(!can_push("o/r", "../../x", never));
        assert!(!can_push("o/r", "", never));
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
            |pull: &PullBranch, cause: Cause| pull_env(&repos.clone, &repos.project, pull, &cause);
        let by_itself = || Cause::Event {
            key: "pull:o/r#64:opened".into(),
            line: String::new(),
        };
        let made = get(&pull("fix", true), by_itself()).unwrap();
        // The next run on it works there too: no run's own.
        assert!(made.created && !made.fresh);
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);
        let again = get(&pull("fix", true), by_itself()).unwrap();
        assert_eq!(
            (again.path.as_path(), again.created),
            (made.path.as_path(), false)
        );

        // Someone pushed to the pull request from elsewhere. What the setup
        // left behind is nobody's work.
        std::fs::write(made.path.join("built"), "").unwrap();
        commit(&repos.origin, "From elsewhere");
        let head = repos.open_pull();
        assert_eq!(
            get(&pull("fix", true), by_itself()).unwrap().path,
            made.path
        );
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);
        // Work that is not committed yet stays as it is.
        std::fs::write(made.path.join("draft"), "mine").unwrap();
        run(&made.path, &["add", "draft"]);
        commit(&repos.origin, "Again");
        repos.open_pull();
        get(&pull("fix", true), by_itself()).unwrap();
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);
        run(&made.path, &["rm", "-qf", "draft"]);
        std::fs::remove_file(made.path.join("built")).unwrap();

        // The environment went, its branch stayed, and the pull request moved.
        git::remove_worktree(&repos.clone, &made.path, None).unwrap();
        commit(&repos.origin, "More");
        let head = repos.open_pull();
        let made = get(&pull("fix", true), by_itself()).unwrap();
        assert_eq!(run(&made.path, &["rev-parse", "HEAD"]), head);

        // Someone else's fork: only when a person asks, not their agent.
        let agent = Cause::Command {
            session: Some("1a2b".into()),
        };
        for cause in [by_itself(), Cause::Schedule, agent] {
            let refused = get(&pull("pr-64", false), cause).unwrap_err();
            let fork = Skip::StrangersFork(Some(64));
            assert_eq!(refused, NoFolder::Skipped(fork));
        }
        for cause in [Cause::ByHand, Cause::Command { session: None }] {
            assert!(get(&pull("pr-64", false), cause).is_ok());
        }
        // Not a branch but an option.
        let bad = get(&pull("--force", true), by_itself());
        assert!(bad.is_err());
        // Another repository than the project's.
        let mut other = pull("fix", true);
        other.repo = "o/other".into();
        let NoFolder::Failed(why) = get(&other, by_itself()).unwrap_err() else {
            panic!("that is a mistake to hear of");
        };
        assert!(why.contains("o/other"), "{why}");
    }

    #[test]
    fn a_strangers_pull_request_is_looked_into_wherever_the_run_works() {
        use crate::automation::facts::PullFacts;
        use crate::automation::{EventKind, Repeat, RunsIn, Step, Trigger};
        let command = || Step::Run {
            command: "make".into(),
        };
        let agent = || Step::Agent {
            prompt: "Review it".into(),
            agent: None,
            model: None,
        };
        let notice = || Step::Notify {
            text: "A new one".into(),
        };
        let automation = |runs_in: RunsIn, steps: Vec<Step>| Automation {
            runs_in,
            steps,
            repeat: Repeat::EveryTime,
            trigger: Trigger::PrOpened {
                repo: "o/r".into(),
                by_others: false,
            },
            ..Default::default()
        };
        let opened = Event::pull(
            EventKind::Opened,
            &PullFacts {
                repo: "o/r".into(),
                number: 64,
                ..Default::default()
            },
        );
        let vets = |a: &Automation, cause: &Cause| Source::to_vet(a, cause, Some(&opened));
        let by_event = opened.cause();
        let by_agent = Cause::Command {
            session: Some("1a2b".into()),
        };
        for place in [
            RunsIn::Main,
            RunsIn::Environment("/w/a".into()),
            RunsIn::NewEachTime,
            RunsIn::PullRequest,
        ] {
            for steps in [vec![agent()], vec![notice(), command()]] {
                let a = automation(place.clone(), steps);
                for cause in [&by_event, &by_agent] {
                    let asked = vets(&a, cause);
                    let pull = Source::Pull {
                        repo: "o/r".into(),
                        number: 64,
                    };
                    assert_eq!(asked, Some(pull), "{place:?}");
                }
                // The person who asks has seen whose it is.
                assert_eq!(vets(&a, &Cause::ByHand), None);
                assert_eq!(vets(&a, &Cause::Command { session: None }), None);
                assert_eq!(Source::to_vet(&a, &Cause::Schedule, None), None);
            }
            // It may still tell of it.
            assert_eq!(vets(&automation(place, vec![notice()]), &by_event), None);
        }
    }

    #[test]
    fn a_forks_failed_ci_run_is_not_the_branchs_own() {
        use crate::automation::facts::FailedRun;
        use crate::automation::{Step, Trigger};
        let a = Automation {
            trigger: Trigger::CiFailed {
                branch: "main".into(),
                project: None,
            },
            steps: vec![Step::Run {
                command: "make".into(),
            }],
            ..Default::default()
        };
        let event = |url: &str| {
            Event::failed_run(&FailedRun {
                branch: "main".into(),
                id: 7,
                url: url.into(),
                ..Default::default()
            })
        };
        let failed = event("https://github.com/o/r/actions/runs/7");
        let source = Source::to_vet(&a, &failed.cause(), Some(&failed)).unwrap();
        let repo = "o/r".to_string();
        assert_eq!(source, Source::CiRun { repo, id: 7 });
        assert_eq!(Source::to_vet(&a, &Cause::ByHand, Some(&failed)), None);
        // Nothing to ask about is no reason to start.
        let forgotten = event("");
        for event in [Some(&forgotten), None] {
            let source = Source::to_vet(&a, &failed.cause(), event);
            let source = source.expect("it started unchecked");
            let never = |_: &str| -> Result<Value, String> { panic!("asked") };
            let refused = source.vet(&failed.cause(), |_| true, never).unwrap_err();
            assert_eq!(refused, NoFolder::Skipped(Skip::Unchecked(None)));
        }
        let offline = |_: &str| Err("no network".to_string());
        let refused = source.vet(&failed.cause(), |_| true, offline).unwrap_err();
        let why = Skip::Unchecked(Some("no network".into()));
        assert_eq!(refused, NoFolder::Skipped(why));

        let vet = |head: Value, permission: &str, me: &str| {
            let api = |path: &str| match path {
                "repos/o/r/actions/runs/7" => Ok(json!({
                    "head_branch": "main",
                    "head_repository": head,
                    "repository": {"full_name": "o/r"},
                })),
                "repos/o/r/collaborators/eve/permission" => Ok(json!({"permission": permission})),
                _ => Err(String::new()),
            };
            source
                .vet(&failed.cause(), |login| login == me, api)
                .is_ok()
        };
        let fork = || json!({"full_name": "eve/r", "owner": {"login": "eve"}});
        assert!(vet(json!({"full_name": "o/r"}), "none", "bob"));
        assert!(!vet(fork(), "read", "bob"));
        assert!(vet(fork(), "write", "bob"));
        assert!(vet(fork(), "none", "eve"));
        // The fork was deleted.
        assert!(!vet(Value::Null, "none", "bob"));
    }
}
