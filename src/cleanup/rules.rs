//! What may go: one verdict for every surface that removes environments, with
//! its reason. When git, GitHub or the file system can't say, the environment
//! stays.

use std::path::Path;
use std::time::Duration;

use gpui::SharedString;
use serde::Deserialize;

use super::{build_output, size};
use crate::github::pr::PrState;
use crate::t;

/// Whether an environment may go, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Goes(Goes),
    Kept(Kept),
}

/// Why nothing is lost when the environment goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goes {
    /// Its pull request was merged; `head` is that pull request's last commit.
    Merged { head: String },
    /// Its pull request was closed without a merge.
    Closed,
    /// No pull request: every commit is in this default branch of origin.
    InDefault { branch: String },
    /// No pull request: every commit is in this branch, which another
    /// environment has checked out.
    InBranch { branch: String },
}

/// Why the environment stays: the first rule that fails, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    Checkout,
    OnScreen,
    AgentWorking,
    Automation,
    ProcessRunning,
    /// `git worktree lock`.
    Locked,
    /// Git can't read the folder, or doesn't have a commit it was asked about.
    GitUnknown,
    Uncommitted(usize),
    /// The first file git ignores that no build makes again.
    IgnoredFile(String),
    PullRequestOpen,
    CommitsOutsideMerged(usize),
    CommitsOutsideClosed(usize),
    /// No pull request, and this many commits in neither origin's default
    /// branch nor a branch another environment has checked out.
    CommitsNowhereElse(usize),
    GithubUnknown,
}

/// What a cleanup knows about one environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Survey {
    pub verdict: Verdict,
    /// Bytes the folder takes on disk.
    pub size: u64,
    /// The part of `size` a build makes again, and `build_output::free` frees.
    pub build_output: u64,
}

/// What the shell knows about an environment without asking git or GitHub.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub is_checkout: bool,
    /// On screen right now.
    pub visible: bool,
    /// An agent is working or waiting for an answer.
    pub busy: bool,
    /// An automation that is on names it, or a run in line will work here.
    /// Without the environment its runs would fail.
    pub scheduled: bool,
    /// A process started from it still runs, such as a dev server.
    pub running: bool,
    /// Unix seconds it was last opened or one of its sessions last moved.
    pub used: u64,
}

impl Seen {
    /// Why the environment stays without asking git or GitHub.
    pub fn in_use(&self) -> Option<Kept> {
        [
            (self.is_checkout, Kept::Checkout),
            (self.visible, Kept::OnScreen),
            (self.busy, Kept::AgentWorking),
            (self.scheduled, Kept::Automation),
            (self.running, Kept::ProcessRunning),
        ]
        .into_iter()
        .find_map(|(holds, why)| holds.then_some(why))
    }
}

/// Whether the environment is worth asking git and GitHub about.
pub fn candidate(s: Seen, days: u8, now: u64) -> bool {
    s.in_use().is_none() && days > 0 && now.saturating_sub(s.used) >= u64::from(days) * 86_400
}

/// An environment's pull request, as `gh pr view` tells it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Pr {
    state: PrState,
    #[serde(rename = "headRefOid", default)]
    head: String,
}

/// What GitHub says about the pull request of a branch.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
    Found(Pr),
    NoPr,
    /// Offline, not signed in, no `gh`, or an answer Arakun can't read.
    Unknown,
}

/// A `gh` that hangs must not hold up the next check.
const GH_TIMEOUT: Duration = Duration::from_secs(30);

/// Asks for the pull request of the branch checked out in `dir`.
fn ask_github(dir: &Path) -> Asked {
    let mut cmd = crate::git::gh(dir);
    cmd.args(["pr", "view", "--json", "state,headRefOid"]);
    match crate::headless::sandbox::run_with_timeout(cmd, None, GH_TIMEOUT) {
        Ok(out) => answer(out.status.success(), &out.stdout, &out.stderr),
        Err(_) => Asked::Unknown,
    }
}

/// Reads what `gh pr view` printed. It fails the same way without a pull
/// request as without a network; only the message tells them apart.
fn answer(ok: bool, stdout: &[u8], stderr: &[u8]) -> Asked {
    if ok {
        return serde_json::from_slice(stdout).map_or(Asked::Unknown, Asked::Found);
    }
    if String::from_utf8_lossy(stderr).contains("no pull requests found") {
        Asked::NoPr
    } else {
        Asked::Unknown
    }
}

/// Every commit checked out in `dir` is in the pull request's last commit.
fn head_in(dir: &Path, pr_head: &str) -> bool {
    let Ok(head) = crate::git::read(dir, &["rev-parse", "HEAD"]) else {
        return false;
    };
    contains(dir, head.trim(), pr_head)
}

/// `commit` is `tip` or one of its ancestors.
fn contains(dir: &Path, commit: &str, tip: &str) -> bool {
    if commit.is_empty() || tip.is_empty() {
        return false;
    }
    commit == tip
        // Someone pushed more to the pull request after the last pull. A
        // commit this clone doesn't have fails the check, which is safe.
        || crate::git::read(dir, &["merge-base", "--is-ancestor", commit, tip]).is_ok()
}

/// Ignored folders a build or package manager makes again, so losing them is
/// fine. Anything else ignored, like a `.env`, keeps the environment.
pub(crate) const REBUILDABLE: &[&str] = &[
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".gradle",
];

/// Files the system leaves behind that nobody misses.
const JUNK: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

/// Whether one line of `git ls-files --others --ignored --directory` is safe
/// to lose: a whole rebuildable folder, or system junk.
pub(crate) fn expendable(entry: &str) -> bool {
    let (path, is_dir) = match entry.strip_suffix('/') {
        Some(dir) => (dir, true),
        None => (entry, false),
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    if is_dir {
        REBUILDABLE.contains(&name)
    } else {
        JUNK.contains(&name) || name.ends_with(".pyc")
    }
}

/// The ignored files and folders in `dir`; None when git can't say.
/// `git worktree remove` deletes them without a word, and `git status` never
/// lists them, so ask for them on their own. `--directory` lists an ignored
/// folder once instead of every file in it.
fn ignored(dir: &Path) -> Option<Vec<String>> {
    let args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ];
    let out = crate::git::read(dir, &args).ok()?;
    Some(
        out.split('\0')
            .filter(|e| !e.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The first ignored file or folder in `dir` that would be lost with it;
/// None when git can't say or another worktree can't be looked up. Git does
/// not say that one is in an ignored folder, and removes it with the folder.
fn ignored_lost(dir: &Path) -> Option<Option<String>> {
    let worktrees = build_output::real_worktrees(dir)?;
    // An entry that can't be looked up may hold one.
    let holds_one = |entry: &str| {
        dir.join(entry.trim_end_matches('/'))
            .canonicalize()
            .map_or(true, |real| worktrees.iter().any(|w| w.starts_with(&real)))
    };
    let lost = |e: &String| !expendable(e) || holds_one(e);
    Some(ignored(dir)?.into_iter().find(lost))
}

/// Whether removing `dir` would lose an ignored file, or git can't say.
fn ignored_files_kept(dir: &Path) -> bool {
    ignored_lost(dir).is_none_or(|lost| lost.is_some())
}

/// The branches the environments of `repo` have checked out; none when git
/// can't say, which keeps what is only in them.
pub fn checked_out_branches(repo: &Path) -> Vec<String> {
    crate::git::worktrees(repo)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|w| w.branch)
        .collect()
}

/// Everything a cleanup shows about the environment at `dir` of `repo`.
/// `branches` are the [`checked_out_branches`] of `repo`; the environment's own
/// may be among them. Slow: runs git and gh and walks the whole folder.
pub fn survey(repo: &Path, dir: &Path, seen: &Seen, branches: &[String]) -> Survey {
    Survey {
        verdict: verdict(repo, dir, seen, branches, ask_github),
        size: size::on_disk(dir),
        build_output: build_output::found(dir).iter().map(|(_, size)| size).sum(),
    }
}

/// Why the environment at `dir` may go, or None. Slow: runs git and gh.
pub fn removable(repo: &Path, dir: &Path, seen: &Seen) -> Option<Goes> {
    match verdict(repo, dir, seen, &checked_out_branches(repo), ask_github) {
        Verdict::Goes(why) => Some(why),
        Verdict::Kept(_) => None,
    }
}

/// The rules in their order, with GitHub asked by `ask` and only when nothing
/// before it keeps the environment.
fn verdict(
    repo: &Path,
    dir: &Path,
    seen: &Seen,
    branches: &[String],
    ask: impl FnOnce(&Path) -> Asked,
) -> Verdict {
    seen.in_use()
        .map(Verdict::Kept)
        .or_else(|| by_its_work(repo, dir, branches, ask))
        .unwrap_or(Verdict::Kept(Kept::GitUnknown))
}

/// The rules about what the environment holds; None when git can't say.
fn by_its_work(
    repo: &Path,
    dir: &Path,
    branches: &[String],
    ask: impl FnOnce(&Path) -> Asked,
) -> Option<Verdict> {
    let git_dir = crate::git::read(dir, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let lock = Path::new(git_dir.trim_end()).join("locked");
    if lock.try_exists().unwrap_or(true) {
        return Some(Verdict::Kept(Kept::Locked));
    }
    let changes = crate::git::status(dir).ok()?;
    if !changes.is_empty() {
        return Some(Verdict::Kept(Kept::Uncommitted(changes.len())));
    }
    if let Some(lost) = ignored_lost(dir)? {
        return Some(Verdict::Kept(Kept::IgnoredFile(lost)));
    }
    match ask(dir) {
        Asked::Found(pr) => by_pull_request(dir, pr),
        Asked::NoPr => by_other_branches(repo, dir, branches),
        Asked::Unknown if never_pushed(dir) => by_other_branches(repo, dir, branches),
        Asked::Unknown => Some(Verdict::Kept(Kept::GithubUnknown)),
    }
}

fn by_pull_request(dir: &Path, pr: Pr) -> Option<Verdict> {
    let merged = match pr.state {
        PrState::Merged => true,
        PrState::Closed => false,
        PrState::Open => return Some(Verdict::Kept(Kept::PullRequestOpen)),
        PrState::Unknown => return Some(Verdict::Kept(Kept::GithubUnknown)),
    };
    if head_in(dir, &pr.head) {
        return Some(Verdict::Goes(if merged {
            Goes::Merged { head: pr.head }
        } else {
            Goes::Closed
        }));
    }
    let outside = commits_outside(dir, &[pr.head])?;
    Some(Verdict::Kept(if merged {
        Kept::CommitsOutsideMerged(outside)
    } else {
        Kept::CommitsOutsideClosed(outside)
    }))
}

/// The rules for an environment without a pull request.
fn by_other_branches(repo: &Path, dir: &Path, branches: &[String]) -> Option<Verdict> {
    let head = crate::git::read(dir, &["rev-parse", "HEAD"]).ok()?;
    let holding = crate::git::read(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "--contains",
            head.trim(),
            "refs/heads/",
            "refs/remotes/origin/",
        ],
    )
    .ok()?;
    let holds = |name: &String| holding.lines().any(|l| l == name);
    let default = origin_default(repo);
    if let Some(branch) = default.clone().filter(|b| holds(&on_origin(b))) {
        return Some(Verdict::Goes(Goes::InDefault { branch }));
    }
    let own = crate::git::current_branch(dir);
    let others = || branches.iter().filter(|b| Some(*b) != own.as_ref());
    if let Some(branch) = others().find(|b| holds(&local(b))).cloned() {
        return Some(Verdict::Goes(Goes::InBranch { branch }));
    }
    let elsewhere: Vec<String> = others()
        .map(|b| local(b))
        .chain(default.map(|b| on_origin(&b)))
        .collect();
    commits_outside(dir, &elsewhere).map(|n| Verdict::Kept(Kept::CommitsNowhereElse(n)))
}

fn local(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn on_origin(branch: &str) -> String {
    format!("refs/remotes/origin/{branch}")
}

/// Origin's default branch as this clone knows it, without asking origin. A
/// clone that never learned it goes by the usual names.
fn origin_default(repo: &Path) -> Option<String> {
    let known = crate::git::read(repo, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])
        .ok()
        .and_then(|name| {
            name.trim()
                .strip_prefix("refs/remotes/origin/")
                .map(String::from)
        });
    known.or_else(|| {
        ["main", "master"].map(String::from).into_iter().find(|b| {
            crate::git::read(repo, &["show-ref", "--verify", "--quiet", &on_origin(b)]).is_ok()
        })
    })
}

/// How many commits of `dir` are in none of `tips`; None when git can't say,
/// such as for a commit this clone doesn't have.
fn commits_outside(dir: &Path, tips: &[String]) -> Option<usize> {
    let mut args = vec!["rev-list", "--count", "HEAD", "--not"];
    args.extend(tips.iter().map(String::as_str));
    let count = crate::git::read(dir, &args).ok()?;
    count.trim().parse().ok().filter(|n| *n > 0)
}

/// The branch checked out in `dir` was never on a remote, so it has no pull
/// request, whether or not GitHub can be asked. A detached HEAD has no branch
/// a pull request could be of.
fn never_pushed(dir: &Path) -> bool {
    let Some(branch) = crate::git::current_branch(dir) else {
        return true;
    };
    // The upstream outlives the remote's branch, which goes after a merge.
    let upstream = format!("branch.{branch}.merge");
    let copies = format!("refs/remotes/*/{branch}");
    crate::git::read(dir, &["config", "--get", &upstream]).is_err()
        && crate::git::read(dir, &["for-each-ref", "--format=%(refname)", &copies])
            .is_ok_and(|found| found.trim().is_empty())
}

impl Goes {
    /// The commit or branch that must hold the environment's branch for that
    /// branch to go too; None keeps it. `delete_merged` is the setting
    /// ([`super::delete_branches`]), which is about merged pull requests only.
    /// A pull request closed without a merge may be worked on again.
    pub fn branch_in(&self, delete_merged: bool) -> Option<String> {
        match self {
            Goes::Merged { head } => delete_merged.then(|| head.clone()),
            Goes::InDefault { branch } => Some(on_origin(branch)),
            Goes::Closed | Goes::InBranch { .. } => None,
        }
    }
}

impl Verdict {
    /// The reason as interface text. `branch_goes`: the environment's branch
    /// is deleted with it.
    pub fn text(&self, branch_goes: bool) -> SharedString {
        match self {
            Verdict::Goes(why) => match why {
                Goes::Merged { .. } if branch_goes => t!("cleanup-goes-merged-branch-too"),
                Goes::Merged { .. } => t!("cleanup-goes-merged"),
                Goes::Closed => t!("cleanup-goes-closed"),
                Goes::InDefault { branch } => {
                    t!("cleanup-goes-in-default", branch = branch.as_str())
                }
                Goes::InBranch { branch } => t!("cleanup-goes-in-branch", branch = branch.as_str()),
            },
            Verdict::Kept(why) => match why {
                Kept::Checkout => t!("cleanup-kept-checkout"),
                Kept::OnScreen => t!("cleanup-kept-on-screen"),
                Kept::AgentWorking => t!("cleanup-kept-agent"),
                Kept::Automation => t!("cleanup-kept-automation"),
                Kept::ProcessRunning => t!("cleanup-kept-process"),
                Kept::Locked => t!("cleanup-kept-locked"),
                Kept::GitUnknown => t!("cleanup-kept-git"),
                Kept::Uncommitted(n) => t!("cleanup-kept-uncommitted", count = *n),
                Kept::IgnoredFile(file) => t!("cleanup-kept-ignored", file = file.as_str()),
                Kept::PullRequestOpen => t!("cleanup-kept-open"),
                Kept::CommitsOutsideMerged(n) => t!("cleanup-kept-outside-merged", count = *n),
                Kept::CommitsOutsideClosed(n) => t!("cleanup-kept-outside-closed", count = *n),
                Kept::CommitsNowhereElse(n) => t!("cleanup-kept-nowhere-else", count = *n),
                Kept::GithubUnknown => t!("cleanup-kept-github"),
            },
        }
    }
}

/// Removes the environment at `dir` once `removable` said it can go. The pull
/// request lookup can be slow, and `git worktree remove` deletes an ignored
/// file created since without a word, so look for one again first.
///
/// With `branch_in`, a commit or branch that holds its work
/// ([`Goes::branch_in`]), the branch that was checked out goes too, when it
/// may (`delete_merged_branch`).
/// Returns whether it went.
pub fn remove_clean_worktree(
    repo: &Path,
    dir: &Path,
    branch_in: Option<&str>,
) -> anyhow::Result<bool> {
    anyhow::ensure!(!ignored_files_kept(dir), "the environment has local files");
    // Read before the folder goes. The tip is the commit `removable` checked
    // against `branch_in`, unless git refuses the removal below.
    let branch = crate::git::current_branch(dir);
    let tip = crate::git::read(dir, &["rev-parse", "HEAD"])
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    crate::git::remove_clean_worktree(repo, dir)?;
    Ok(match (branch_in, branch) {
        (Some(pr_head), Some(branch)) => delete_merged_branch(repo, &branch, &tip, pr_head),
        _ => false,
    })
}

/// Deletes the local `branch` of a removed environment when nothing on it
/// can be lost: its tip is still `tip` and in `held_by`, it isn't the default
/// branch, and no other worktree has it.
/// Squash merges make `git branch -d` refuse, so this checks by itself.
fn delete_merged_branch(repo: &Path, branch: &str, tip: &str, held_by: &str) -> bool {
    if is_default_branch(repo, branch) || checked_out(repo, branch) {
        return false;
    }
    if crate::git::branch_tip(repo, branch).as_deref() != Some(tip) || !contains(repo, tip, held_by)
    {
        return false;
    }
    // Deletes only while the tip is still `tip`.
    match crate::git::delete_branch_at(repo, branch, tip) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("arakun: kept the branch {branch}: {e}");
            false
        }
    }
}

/// The branch origin calls its default, or main or master.
fn is_default_branch(repo: &Path, branch: &str) -> bool {
    if matches!(branch, "main" | "master") {
        return true;
    }
    crate::git::read(
        repo,
        &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"],
    )
    .is_ok_and(|head| head.trim().strip_prefix("origin/") == Some(branch))
}

/// A worktree has `branch` checked out; true when git can't say.
fn checked_out(repo: &Path, branch: &str) -> bool {
    crate::git::worktrees(repo).map_or(true, |w| {
        w.iter().any(|w| w.branch.as_deref() == Some(branch))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    fn seen(used: u64) -> Seen {
        Seen {
            is_checkout: false,
            visible: false,
            busy: false,
            scheduled: false,
            running: false,
            used,
        }
    }

    #[test]
    fn an_environment_must_sit_unused_for_the_days() {
        let now = 100 * DAY;
        assert!(candidate(seen(now - 14 * DAY), 14, now));
        assert!(!candidate(seen(now - 14 * DAY + 1), 14, now));
        assert!(!candidate(seen(now - 40 * DAY), 0, now));
        // A time in the future (a clock moved back) is not old.
        assert!(!candidate(seen(now + DAY), 7, now));
    }

    #[test]
    fn the_checkout_and_what_is_in_use_stay() {
        let now = 100 * DAY;
        let old = seen(0);
        assert!(candidate(old, 7, now));
        for s in [
            Seen {
                is_checkout: true,
                ..old
            },
            Seen {
                visible: true,
                ..old
            },
            Seen { busy: true, ..old },
            Seen {
                scheduled: true,
                ..old
            },
            Seen {
                running: true,
                ..old
            },
        ] {
            assert!(!candidate(s, 7, now));
        }
    }

    #[test]
    fn head_in_wants_every_commit_in_the_pull_request() {
        let dir = std::env::temp_dir().join(format!("arakun-cleanup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = crate::git::git(&dir).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let first = git(&["rev-parse", "HEAD"]);
        assert!(head_in(&dir, &first));
        git(&["commit", "-q", "--allow-empty", "-m", "two"]);
        let second = git(&["rev-parse", "HEAD"]);
        // A commit the pull request doesn't have.
        assert!(!head_in(&dir, &first));
        git(&["reset", "-q", "--hard", &first]);
        // The pull request got more after this clone pulled.
        assert!(head_in(&dir, &second));
        assert!(!head_in(&dir, "0123456789012345678901234567890123456789"));
        assert!(!head_in(&dir, ""));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_build_output_and_junk_may_be_lost() {
        for e in [
            "target/",
            "web/node_modules/",
            "a/b/__pycache__/",
            ".DS_Store",
            "src/.DS_Store",
            "x/y.pyc",
        ] {
            assert!(expendable(e), "{e}");
        }
        // A file named like a build folder is not one.
        for e in [
            ".env",
            "notes.md",
            "config/local.toml",
            "target",
            "secrets/",
        ] {
            assert!(!expendable(e), "{e}");
        }
    }

    #[test]
    fn an_ignored_file_keeps_the_environment() {
        let dir = std::env::temp_dir().join(format!("arakun-cleanup-ign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = crate::git::git(&dir)
            .args(["init", "-q", "-b", "main"])
            .output()
            .unwrap();
        assert!(out.status.success());
        std::fs::write(dir.join(".gitignore"), "target/\n.env\n").unwrap();
        assert!(!ignored_files_kept(&dir));
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::write(dir.join("target/debug/app"), "bin").unwrap();
        std::fs::write(dir.join(".DS_Store"), "").unwrap();
        assert!(!ignored_files_kept(&dir));
        std::fs::write(dir.join(".env"), "TOKEN=1").unwrap();
        assert!(ignored_files_kept(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_ignored_file_made_late_keeps_the_worktree() {
        let root = std::env::temp_dir().join(format!("arakun-cleanup-late-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (repo, env) = (root.join("repo"), root.join("env"));
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let out = crate::git::git(&repo).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        std::fs::write(repo.join(".gitignore"), ".env\n").unwrap();
        git(&["add", ".gitignore"]);
        git(&["commit", "-q", "-m", "one"]);
        git(&["worktree", "add", "-q", "-b", "env", env.to_str().unwrap()]);
        // Written after the environment was found removable.
        std::fs::write(env.join(".env"), "TOKEN=1").unwrap();
        assert!(remove_clean_worktree(&repo, &env, None).is_err());
        assert!(env.join(".env").exists());
        std::fs::remove_file(env.join(".env")).unwrap();
        assert!(!remove_clean_worktree(&repo, &env, None).unwrap());
        assert!(!env.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_merged_branch_goes_only_when_nothing_on_it_is_lost() {
        let root = std::env::temp_dir().join(format!("arakun-cleanup-br-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let out = crate::git::git(dir).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let exists = |branch: &str| crate::git::branch_tip(&repo, branch).is_some();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "t@example.com"]);
        git(&repo, &["config", "user.name", "t"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let env = |name: &str| {
            let dir = root.join(name);
            git(
                &repo,
                &["worktree", "add", "-q", "-b", name, dir.to_str().unwrap()],
            );
            git(&dir, &["commit", "-q", "--allow-empty", "-m", name]);
            let tip = git(&dir, &["rev-parse", "HEAD"]);
            (dir, tip)
        };

        // Merged, and every commit is in the pull request.
        let (dir, tip) = env("merged");
        git(&repo, &["config", "branch.merged.remote", "origin"]);
        assert!(remove_clean_worktree(&repo, &dir, Some(&tip)).unwrap());
        assert!(!dir.exists());
        assert!(!exists("merged"));
        assert!(crate::git::read(&repo, &["config", "branch.merged.remote"]).is_err());

        // Without the switch, or for a closed pull request, it stays.
        let (dir, _) = env("closed");
        assert!(!remove_clean_worktree(&repo, &dir, None).unwrap());
        assert!(!dir.exists());
        assert!(exists("closed"));

        // A commit the pull request doesn't have keeps the branch.
        let (dir, pr_head) = env("ahead");
        git(&dir, &["commit", "-q", "--allow-empty", "-m", "more"]);
        assert!(!remove_clean_worktree(&repo, &dir, Some(&pr_head)).unwrap());
        assert!(exists("ahead"));

        // So does a commit made after the worktree went.
        let (dir, tip) = env("later");
        git(&repo, &["worktree", "remove", dir.to_str().unwrap()]);
        git(&repo, &["branch", "-f", "later", "main"]);
        assert!(!delete_merged_branch(&repo, "later", &tip, &tip));
        assert!(exists("later"));

        // Checked out elsewhere, or the default branch: kept.
        let main = git(&repo, &["rev-parse", "main"]);
        assert!(!delete_merged_branch(&repo, "main", &main, &main));
        let (dir, tip) = env("elsewhere");
        assert!(!delete_merged_branch(&repo, "elsewhere", &tip, &tip));
        assert!(dir.exists() && exists("elsewhere"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A repository with a main checkout and an `origin` that has `main`.
    struct Repo {
        root: std::path::PathBuf,
        repo: std::path::PathBuf,
    }

    impl Repo {
        fn new(name: &str) -> Repo {
            let root =
                std::env::temp_dir().join(format!("arakun-cleanup-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let repo = root.join("repo");
            std::fs::create_dir_all(&repo).unwrap();
            let r = Repo { root, repo };
            git(&r.repo, &["init", "-q", "-b", "main"]);
            git(&r.repo, &["config", "user.email", "t@example.com"]);
            git(&r.repo, &["config", "user.name", "t"]);
            std::fs::write(r.repo.join(".gitignore"), "target/\n.env\n").unwrap();
            git(&r.repo, &["add", "."]);
            git(&r.repo, &["commit", "-q", "-m", "one"]);
            let origin = r.root.join("origin.git");
            let (from, to) = (r.repo.to_str().unwrap(), origin.to_str().unwrap());
            git(&r.root, &["clone", "-q", "--bare", from, to]);
            git(&r.repo, &["remote", "add", "origin", to]);
            git(&r.repo, &["fetch", "-q", "origin"]);
            git(&r.repo, &["remote", "set-head", "origin", "main"]);
            r
        }

        /// An environment on a new branch from `main`, with `commits` of its own.
        fn env(&self, name: &str, commits: usize) -> std::path::PathBuf {
            let dir = self.root.join(name);
            let path = dir.to_str().unwrap();
            git(
                &self.repo,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "--no-track",
                    "-b",
                    name,
                    path,
                    "main",
                ],
            );
            for n in 0..commits {
                let message = format!("{name} {n}");
                git(&dir, &["commit", "-q", "--allow-empty", "-m", &message]);
            }
            dir
        }

        /// The verdict when nobody uses the environment and GitHub says `asked`.
        fn verdict(&self, dir: &Path, asked: Asked) -> Verdict {
            let branches = checked_out_branches(&self.repo);
            verdict(&self.repo, dir, &seen(0), &branches, |_| asked)
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = crate::git::git(dir).args(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn head(dir: &Path) -> String {
        git(dir, &["rev-parse", "HEAD"])
    }

    fn found(state: PrState, head: &str) -> Asked {
        Asked::Found(Pr {
            state,
            head: head.into(),
        })
    }

    #[test]
    fn what_the_window_knows_keeps_it_in_the_order_of_the_rules() {
        let r = Repo::new("order");
        let dir = r.env("env", 0);
        let mut s = Seen {
            is_checkout: true,
            visible: true,
            busy: true,
            scheduled: true,
            running: true,
            used: 0,
        };
        let why = |s: &Seen| verdict(&r.repo, &dir, s, &[], |_| panic!("asked GitHub"));
        assert_eq!(why(&s), Verdict::Kept(Kept::Checkout));
        s.is_checkout = false;
        assert_eq!(why(&s), Verdict::Kept(Kept::OnScreen));
        s.visible = false;
        assert_eq!(why(&s), Verdict::Kept(Kept::AgentWorking));
        s.busy = false;
        assert_eq!(why(&s), Verdict::Kept(Kept::Automation));
        s.scheduled = false;
        assert_eq!(why(&s), Verdict::Kept(Kept::ProcessRunning));
    }

    #[test]
    fn files_that_would_be_lost_keep_it_before_github_is_asked() {
        let r = Repo::new("files");
        let dir = r.env("env", 0);
        let why = || {
            verdict(&r.repo, &dir, &seen(0), &[], |_| {
                panic!("asked GitHub about files that would be lost")
            })
        };
        std::fs::write(dir.join(".env"), "TOKEN=1").unwrap();
        assert_eq!(why(), Verdict::Kept(Kept::IgnoredFile(".env".into())));
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        assert_eq!(why(), Verdict::Kept(Kept::Uncommitted(2)));
        let path = dir.to_str().unwrap();
        git(&r.repo, &["worktree", "lock", path]);
        assert_eq!(why(), Verdict::Kept(Kept::Locked));
    }

    #[test]
    fn a_folder_git_cannot_read_stays() {
        let r = Repo::new("unreadable");
        let gone = r.root.join("gone");
        assert_eq!(
            r.verdict(&gone, Asked::NoPr),
            Verdict::Kept(Kept::GitUnknown)
        );
    }

    #[test]
    fn a_done_pull_request_lets_it_go_with_every_commit_in_it() {
        let r = Repo::new("pr");
        let dir = r.env("env", 1);
        let first = head(&dir);
        assert_eq!(
            r.verdict(&dir, found(PrState::Merged, &first)),
            Verdict::Goes(Goes::Merged {
                head: first.clone()
            })
        );
        assert_eq!(
            r.verdict(&dir, found(PrState::Closed, &first)),
            Verdict::Goes(Goes::Closed)
        );
        assert_eq!(
            r.verdict(&dir, found(PrState::Open, &first)),
            Verdict::Kept(Kept::PullRequestOpen)
        );
        assert_eq!(
            r.verdict(&dir, found(PrState::Unknown, &first)),
            Verdict::Kept(Kept::GithubUnknown)
        );
        for n in ["two", "three"] {
            git(&dir, &["commit", "-q", "--allow-empty", "-m", n]);
        }
        assert_eq!(
            r.verdict(&dir, found(PrState::Merged, &first)),
            Verdict::Kept(Kept::CommitsOutsideMerged(2))
        );
        assert_eq!(
            r.verdict(&dir, found(PrState::Closed, &first)),
            Verdict::Kept(Kept::CommitsOutsideClosed(2))
        );
        // A last commit this clone never fetched can't be compared.
        let elsewhere = "0123456789012345678901234567890123456789";
        assert_eq!(
            r.verdict(&dir, found(PrState::Merged, elsewhere)),
            Verdict::Kept(Kept::GitUnknown)
        );
    }

    #[test]
    fn an_open_pull_request_stays_though_main_has_every_commit() {
        let r = Repo::new("open");
        let dir = r.env("env", 0);
        assert_eq!(
            r.verdict(&dir, found(PrState::Open, &head(&dir))),
            Verdict::Kept(Kept::PullRequestOpen)
        );
    }

    #[test]
    fn without_a_pull_request_it_goes_when_origins_default_branch_has_it_all() {
        let r = Repo::new("default");
        let dir = r.env("env", 0);
        let goes = Verdict::Goes(Goes::InDefault {
            branch: "main".into(),
        });
        assert_eq!(r.verdict(&dir, Asked::NoPr), goes);
        // Origin's branch counts, not the local one of that name.
        let ahead = r.env("ahead", 2);
        git(&r.repo, &["merge", "-q", "--ff-only", "ahead"]);
        let others = ["env".to_string()];
        assert_eq!(
            verdict(&r.repo, &ahead, &seen(0), &others, |_| Asked::NoPr),
            Verdict::Kept(Kept::CommitsNowhereElse(2))
        );
        git(&r.repo, &["push", "-q", "origin", "main"]);
        assert_eq!(r.verdict(&ahead, Asked::NoPr), goes);
        // A clone that never learned what origin's default is.
        git(&r.repo, &["remote", "set-head", "origin", "-d"]);
        assert_eq!(r.verdict(&ahead, Asked::NoPr), goes);
    }

    #[test]
    fn without_a_pull_request_it_goes_when_another_environment_has_it_all() {
        let r = Repo::new("other");
        let worker = r.env("worker", 2);
        assert_eq!(
            r.verdict(&worker, Asked::NoPr),
            Verdict::Kept(Kept::CommitsNowhereElse(2)),
            "its own branch does not count"
        );
        let captain = r.env("captain", 1);
        git(&captain, &["merge", "-q", "--no-edit", "worker"]);
        assert_eq!(
            r.verdict(&worker, Asked::NoPr),
            Verdict::Goes(Goes::InBranch {
                branch: "captain".into()
            })
        );
        // The branch alone, with no environment on it, is not enough.
        git(&captain, &["checkout", "-q", "--detach"]);
        assert_eq!(
            r.verdict(&worker, Asked::NoPr),
            Verdict::Kept(Kept::CommitsNowhereElse(2))
        );
    }

    #[test]
    fn of_two_environments_with_the_same_commits_one_stays() {
        let r = Repo::new("twins");
        let one = r.env("one", 1);
        let two = r.root.join("two");
        let path = two.to_str().unwrap();
        git(
            &r.repo,
            &["worktree", "add", "-q", "-b", "two", path, "one"],
        );
        assert!(matches!(r.verdict(&one, Asked::NoPr), Verdict::Goes(_)));
        assert!(matches!(r.verdict(&two, Asked::NoPr), Verdict::Goes(_)));
        assert!(!remove_clean_worktree(&r.repo, &one, None).unwrap());
        assert_eq!(
            r.verdict(&two, Asked::NoPr),
            Verdict::Kept(Kept::CommitsNowhereElse(1))
        );
    }

    #[test]
    fn a_branch_never_pushed_needs_no_answer_from_github() {
        let r = Repo::new("offline");
        let dir = r.env("env", 0);
        assert!(matches!(
            r.verdict(&dir, Asked::Unknown),
            Verdict::Goes(Goes::InDefault { .. })
        ));
        // Pushed, so it may have a pull request.
        git(&dir, &["push", "-q", "origin", "env"]);
        assert_eq!(
            r.verdict(&dir, Asked::Unknown),
            Verdict::Kept(Kept::GithubUnknown)
        );
        // Also once its branch on origin was deleted after a merge.
        git(&dir, &["push", "-q", "-u", "origin", "env"]);
        git(&r.repo, &["update-ref", "-d", "refs/remotes/origin/env"]);
        assert_eq!(
            r.verdict(&dir, Asked::Unknown),
            Verdict::Kept(Kept::GithubUnknown)
        );
    }

    #[test]
    fn gh_without_a_pull_request_is_not_gh_without_an_answer() {
        assert_eq!(
            answer(true, br#"{"headRefOid":"abc","state":"MERGED"}"#, b""),
            found(PrState::Merged, "abc")
        );
        assert_eq!(
            answer(false, b"", b"no pull requests found for branch \"env/x\"\n"),
            Asked::NoPr
        );
        assert_eq!(
            answer(false, b"", b"error connecting to api.github.com"),
            Asked::Unknown
        );
        assert_eq!(answer(true, b"not json", b""), Asked::Unknown);
    }

    #[test]
    fn a_branch_without_a_pull_request_goes_only_when_origin_has_it() {
        let merged = Goes::Merged { head: "abc".into() };
        assert_eq!(merged.branch_in(true).as_deref(), Some("abc"));
        assert_eq!(merged.branch_in(false), None);
        assert_eq!(Goes::Closed.branch_in(true), None);
        let in_branch = Goes::InBranch {
            branch: "captain".into(),
        };
        assert_eq!(in_branch.branch_in(true), None);

        let r = Repo::new("branch-in");
        let dir = r.env("env", 0);
        let Verdict::Goes(why) = r.verdict(&dir, Asked::NoPr) else {
            panic!("it goes");
        };
        let held_by = why.branch_in(false);
        assert!(remove_clean_worktree(&r.repo, &dir, held_by.as_deref()).unwrap());
        assert!(crate::git::branch_tip(&r.repo, "env").is_none());
    }

    #[test]
    fn build_output_is_the_part_a_build_makes_again() {
        let r = Repo::new("output");
        let dir = r.env("env", 0);
        std::fs::create_dir_all(dir.join("web/target/debug")).unwrap();
        std::fs::write(dir.join("web/target/debug/app"), vec![1u8; 300_000]).unwrap();
        std::fs::write(dir.join(".env"), vec![1u8; 200_000]).unwrap();
        let s = Seen {
            visible: true,
            ..seen(0)
        };
        let found = survey(&r.repo, &dir, &s, &[]);
        assert_eq!(found.verdict, Verdict::Kept(Kept::OnScreen));
        assert!(
            (300_000..500_000).contains(&found.build_output),
            "{found:?}"
        );
        assert!(found.size >= 500_000, "{found:?}");
    }

    #[test]
    fn an_environment_inside_its_build_output_keeps_it() {
        let r = Repo::new("inside");
        let dir = r.env("env", 0);
        std::fs::create_dir_all(dir.join("target")).unwrap();
        let nested = dir.join("target/nested");
        let path = nested.to_str().unwrap();
        git(&r.repo, &["worktree", "add", "-q", "-b", "nested", path]);
        std::fs::write(nested.join("new.rs"), "not committed").unwrap();
        assert_eq!(
            r.verdict(&dir, Asked::NoPr),
            Verdict::Kept(Kept::IgnoredFile("target/".into()))
        );
        assert!(remove_clean_worktree(&r.repo, &dir, None).is_err());
        assert!(nested.join("new.rs").exists());
    }

    /// It may be in a build folder that would go with the environment.
    #[cfg(unix)]
    #[test]
    fn an_environment_that_can_not_be_looked_up_keeps_the_others() {
        use std::os::unix::fs::PermissionsExt as _;
        let r = Repo::new("closed");
        let dir = r.env("env", 0);
        let closed = r.root.join("closed");
        std::fs::create_dir(&closed).unwrap();
        r.env("closed/other", 0);
        let mode = |mode| {
            std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);
        // Root reads it anyway.
        let looked_up = closed.join("other").canonicalize().is_ok();
        let verdict = r.verdict(&dir, Asked::NoPr);
        let removed = looked_up || remove_clean_worktree(&r.repo, &dir, None).is_ok();
        mode(0o755);
        assert_eq!(verdict == Verdict::Kept(Kept::GitUnknown), !looked_up);
        assert_eq!(removed, looked_up);
    }

    #[test]
    fn a_record_of_an_environment_that_is_gone_keeps_nothing() {
        let r = Repo::new("record");
        let dir = r.env("env", 0);
        std::fs::create_dir_all(dir.join("target")).unwrap();
        let nested = dir.join("target/nested");
        let path = nested.to_str().unwrap();
        git(&r.repo, &["worktree", "add", "-q", "-b", "nested", path]);
        std::fs::remove_dir_all(&nested).unwrap();
        assert!(matches!(r.verdict(&dir, Asked::NoPr), Verdict::Goes(_)));
    }

    #[test]
    fn build_output_that_can_not_be_freed_is_not_counted() {
        let r = Repo::new("held");
        let dir = r.env("env", 0);
        std::fs::create_dir_all(dir.join("target")).unwrap();
        let nested = dir.join("target/nested");
        let nested = nested.to_str().unwrap();
        git(&r.repo, &["worktree", "add", "-q", "-b", "nested", nested]);
        assert_eq!(survey(&r.repo, &dir, &seen(0), &[]).build_output, 0);
    }

    #[test]
    fn each_reason_reads_as_a_sentence() {
        let goes = |why: Goes, branch_goes| Verdict::Goes(why).text(branch_goes);
        let kept = |why: Kept| Verdict::Kept(why).text(false);
        let merged = Goes::Merged { head: "abc".into() };
        assert_eq!(
            goes(merged.clone(), true),
            "Pull request merged. Its branch is deleted too."
        );
        assert_eq!(
            goes(merged, false),
            "Pull request merged. Its branch is kept."
        );
        assert_eq!(
            goes(Goes::Closed, false),
            "Pull request closed. Its branch is kept."
        );
        let branch = "main".to_string();
        assert_eq!(
            goes(Goes::InDefault { branch }, true),
            "No commits of its own: everything is in main."
        );
        let branch = "feat/captain".to_string();
        assert_eq!(
            goes(Goes::InBranch { branch }, false),
            "Every commit is in feat/captain."
        );
        assert_eq!(kept(Kept::Uncommitted(1)), "1 uncommitted file.");
        assert_eq!(kept(Kept::Uncommitted(3)), "3 uncommitted files.");
        assert_eq!(
            kept(Kept::IgnoredFile(".env.local".into())),
            "A file git ignores would be lost: .env.local"
        );
        assert_eq!(
            kept(Kept::CommitsOutsideMerged(2)),
            "2 commits are not in its merged pull request."
        );
        assert_eq!(
            kept(Kept::CommitsOutsideClosed(1)),
            "1 commit is not in its closed pull request."
        );
        assert_eq!(
            kept(Kept::CommitsNowhereElse(4)),
            "No pull request, and 4 commits are in no other branch."
        );
    }
}
