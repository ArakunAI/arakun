//! Sync and land. [`sync`] brings an environment's branch onto its base as
//! the base is now; [`land`] brings other environments' branches into this
//! one, each as a merge commit. Either is one history entry, so one undo
//! takes it back, also while a conflict it stopped on is still open.
//!
//! No other environment's branch moves: a rebase here never updates refs.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::checkpoint::{self, Kind as Cp};
use super::history::{self, Kind, New, State};
use super::restore::{Refused, meta, top_and_idle};
use super::{cli, forecast};

/// How a sync brings the base in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    #[default]
    Rebase,
    Merge,
}

/// What a sync or a landing did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    /// Sync: the base. Land: the environments landed, in the order they were.
    pub with: Vec<String>,
    /// The history entry; none when nothing changed, or inside an open turn.
    #[serde(default)]
    pub entry: Option<u64>,
    /// The branch had it all already.
    #[serde(default)]
    pub up_to_date: bool,
    /// The files that conflict: in the files now when `started`, and only
    /// foreseen when not.
    #[serde(default)]
    pub conflicts: Vec<String>,
    /// The conflict is in the files, for a session to resolve.
    #[serde(default)]
    pub started: bool,
    /// Land: the environment whose branch conflicted.
    #[serde(default)]
    pub stopped_at: Option<String>,
    /// Land: the environments after the one it stopped at.
    #[serde(default)]
    pub not_landed: Vec<String>,
    /// Land: environments with changes that are not committed, so not landed.
    #[serde(default)]
    pub uncommitted: Vec<String>,
    /// Sync: the checkpoint that has the uncommitted changes as they were,
    /// when putting them back on the synced branch conflicted.
    #[serde(default)]
    pub kept: Option<u64>,
    /// What to tell a session that resolves the conflict.
    #[serde(default)]
    pub prompt: Option<String>,
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    crate::platform::output_within(&mut cmd, None, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// A rebase or a merge: with the user's hooks, as in a terminal, and with no
/// editor to wait for. The error is git's last line.
fn hooked(dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut cmd = crate::git::git_hooked(dir);
    cmd.args(args)
        .env("GIT_EDITOR", "true")
        .env("GIT_SEQUENCE_EDITOR", "true");
    match crate::platform::output_within(&mut cmd, None, crate::platform::GIT_LONG) {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => {
            let said = String::from_utf8_lossy(&out.stderr);
            let last = said.lines().rev().find(|l| !l.trim().is_empty());
            // l10n: a reply of `arakun vcs`.
            let last = last.unwrap_or("git failed");
            Err(last.trim().to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn failed(why: impl Into<String>) -> Refused {
    Refused::Failed(why.into())
}

/// A path inside this checkout's git folder.
fn git_path(top: &Path, name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(git(top, &["rev-parse", "--git-path", name])?);
    Some(if path.is_absolute() {
        path
    } else {
        top.join(path)
    })
}

fn rebasing(top: &Path) -> bool {
    ["rebase-merge", "rebase-apply"]
        .iter()
        .any(|d| git_path(top, d).is_some_and(|p| p.exists()))
}

fn merging(top: &Path) -> bool {
    git_path(top, "MERGE_HEAD").is_some_and(|p| p.exists())
}

/// Stops a rebase or a merge that is waiting on a conflict: the branch and
/// the files are as they were before it began.
pub(super) fn abort_started(top: &Path) {
    if rebasing(top) {
        let _ = hooked(top, &["rebase", "--abort"]);
    }
    if merging(top) {
        let _ = hooked(top, &["merge", "--abort"]);
    }
}

/// The files with a conflict in them now.
fn unmerged(top: &Path) -> Vec<String> {
    git(top, &["diff", "--name-only", "--diff-filter=U"])
        .map(|out| out.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Whether files git follows have changes that are not committed.
fn dirty(dir: &Path) -> bool {
    git(dir, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty())
}

fn branch_of(dir: &Path) -> Option<String> {
    git(dir, &["symbolic-ref", "-q", "--short", "HEAD"])
}

fn has(top: &Path, commit: &str, of: &str) -> bool {
    git(top, &["merge-base", "--is-ancestor", commit, of]).is_some()
}

/// The checkout, with a branch checked out and nothing half done in it.
fn ready(dir: &Path, me: Option<&str>) -> Result<(PathBuf, String), Refused> {
    let top = top_and_idle(dir, me)?;
    if rebasing(&top) || merging(&top) {
        return Err(failed(
            // l10n: a reply of `arakun vcs`.
            "a rebase or a merge is going on here; finish it, or take it back with `arakun vcs undo`",
        ));
    }
    // l10n: a reply of `arakun vcs`.
    let branch = branch_of(&top).ok_or_else(|| failed("no branch is checked out here"))?;
    // What a person did since is an entry of its own.
    history::catch_up(&top);
    Ok((top, branch))
}

/// Writes the entry of what happened between two checkpoints, unless a turn
/// is open: then that turn's entry holds it.
fn record(top: &Path, kind: Kind, before: &checkpoint::Checkpoint) -> Result<Option<u64>, Refused> {
    let after = checkpoint::take(top, &meta(Cp::Seen)).ok_or(Refused::NoRepository)?;
    let (before, after) = (State::of(before), State::of(&after));
    if before == after || history::turns_open(top) > 0 {
        return Ok(None);
    }
    Ok(history::append(top, New::of(kind, before, after)).map(|e| e.n))
}

fn list(files: &[String]) -> String {
    files.join(", ")
}

/// Brings the branch of the environment at `dir` onto `onto` (its base
/// branch when none is given) as that is now, without fetching. A sync that
/// would conflict changes nothing and names the files, unless `start` is
/// set: then the conflict is left in the files with a prompt for a session.
pub fn sync(
    dir: &Path,
    onto: Option<&str>,
    how: How,
    start: bool,
    me: Option<&str>,
) -> Result<Outcome, Refused> {
    let (top, branch) = ready(dir, me)?;
    let base = match onto {
        Some(onto) => onto.to_string(),
        // l10n: a reply of `arakun vcs`.
        None => forecast::base(&top).ok_or_else(|| failed("this repository has no base branch"))?,
    };
    if git(
        &top,
        &["rev-parse", "--verify", "-q", &format!("{base}^{{commit}}")],
    )
    .is_none()
    {
        // l10n: a reply of `arakun vcs`.
        return Err(failed(format!("git knows no `{base}` here")));
    }
    let mut out = Outcome {
        with: vec![base.clone()],
        ..Outcome::default()
    };
    if has(&top, &base, "HEAD") {
        out.up_to_date = true;
        return Ok(out);
    }
    let foreseen = forecast::against(&top, "HEAD", &base).unwrap_or_default();
    if !foreseen.is_empty() && !start {
        out.conflicts = foreseen;
        return Ok(out);
    }
    let before = checkpoint::take(&top, &meta(Cp::BeforeRestore)).ok_or(Refused::NoRepository)?;
    // The changes that are not committed, as a commit no list holds: the
    // stash list is shared with every other environment.
    let aside = match dirty(&top) {
        true => git(&top, &["stash", "create"]).filter(|sha| !sha.is_empty()),
        false => None,
    };
    if aside.is_some() {
        // l10n: a reply of `arakun vcs`.
        let why = "git could not set the changes aside";
        git(&top, &["reset", "--hard", "-q"]).ok_or_else(|| failed(why))?;
    }
    let back = |top: &Path| {
        if let Some(sha) = &aside {
            let _ = git(top, &["stash", "apply", "-q", sha]);
        }
    };
    let ran = match how {
        How::Rebase => hooked(&top, &["rebase", "--no-update-refs", &base]),
        How::Merge => hooked(&top, &["merge", "--no-edit", &base]),
    };
    if let Err(why) = ran {
        let files = unmerged(&top);
        if files.is_empty() {
            abort_started(&top);
            back(&top);
            return Err(failed(why));
        }
        if !start || aside.is_some() {
            abort_started(&top);
            back(&top);
            if start {
                return Err(failed(format!(
                    // l10n: a reply of `arakun vcs`.
                    "the sync conflicts in {} and there are changes that are not committed; \
                     commit them first, then sync again",
                    list(&files)
                )));
            }
            out.conflicts = files;
            return Ok(out);
        }
        let go_on = match how {
            // l10n: part of a prompt for an agent.
            How::Rebase => "`git rebase --continue`, until the rebase is done",
            How::Merge => "`git commit --no-edit`",
        };
        out.prompt = Some(format!(
            // l10n: a prompt for an agent.
            "Bringing `{branch}` onto `{base}` stopped on conflicts in: {}. Resolve them in \
             those files, `git add` each, then run {go_on}. `arakun vcs undo` takes the whole \
             sync back.",
            list(&files)
        ));
        out.conflicts = files;
        out.started = true;
        out.entry = record(&top, Kind::Sync, &before)?;
        return Ok(out);
    }
    if let Some(sha) = &aside
        && git(&top, &["stash", "apply", "-q", sha]).is_none()
    {
        // Git merged what it could and left its marks in the rest.
        out.conflicts = unmerged(&top);
        out.kept = Some(before.n);
        let _ = git(&top, &["reset", "-q"]);
        out.prompt = Some(format!(
            // l10n: a prompt for an agent.
            "`{branch}` is on `{base}` now. The changes that were not committed conflict with \
             it in: {}. Resolve the marks in those files. The files as they were before the \
             sync are checkpoint {}.",
            list(&out.conflicts),
            before.n
        ));
    }
    out.entry = record(&top, Kind::Sync, &before)?;
    Ok(out)
}

/// An environment's name, or a branch's, as the branch to land.
fn worker(top: &Path, name: &str) -> Result<(String, Option<PathBuf>), Refused> {
    if let Ok(dir) = cli::environment(top, name) {
        return match branch_of(&dir) {
            Some(branch) => Ok((branch, Some(dir))),
            None => Err(failed(format!(
                // l10n: a reply of `arakun vcs`.
                "the environment `{name}` has no branch checked out"
            ))),
        };
    }
    if git(
        top,
        &["rev-parse", "--verify", "-q", &format!("refs/heads/{name}")],
    )
    .is_some()
    {
        return Ok((name.to_string(), None));
    }
    Err(failed(format!(
        // l10n: a reply of `arakun vcs`.
        "no environment and no branch `{name}` here"
    )))
}

/// Brings the branches of the environments `names` (or branches by name)
/// into the branch of the environment at `dir`, one merge commit each, those
/// that merge cleanly first. It stops at the first conflict and leaves that
/// merge in the files.
pub fn land(dir: &Path, names: &[String], me: Option<&str>) -> Result<Outcome, Refused> {
    let (top, branch) = ready(dir, me)?;
    if dirty(&top) {
        return Err(failed(
            // l10n: a reply of `arakun vcs`.
            "there are changes here that are not committed; commit them first, then land",
        ));
    }
    let mut out = Outcome::default();
    let mut workers = Vec::new();
    for name in names {
        let (theirs, folder) = worker(&top, name)?;
        if theirs == branch {
            // l10n: a reply of `arakun vcs`.
            return Err(failed(format!("`{name}` is this environment")));
        }
        if folder.as_deref().is_some_and(dirty) {
            out.uncommitted.push(name.clone());
        }
        let clean = forecast::against(&top, "HEAD", &theirs).is_none_or(|f| f.is_empty());
        workers.push((name.clone(), theirs, clean));
    }
    // A stable sort: among the clean ones the order asked for stays.
    workers.sort_by_key(|(_, _, clean)| !clean);
    let before = checkpoint::take(&top, &meta(Cp::BeforeRestore)).ok_or(Refused::NoRepository)?;
    let mut rest = workers.into_iter();
    for (name, theirs, _) in rest.by_ref() {
        if has(&top, &theirs, "HEAD") {
            continue;
        }
        let Err(why) = hooked(&top, &["merge", "--no-ff", "--no-edit", &theirs]) else {
            out.with.push(name);
            continue;
        };
        let files = unmerged(&top);
        if files.is_empty() {
            abort_started(&top);
            let _ = record(&top, Kind::Land, &before);
            return Err(failed(format!("{name}: {why}")));
        }
        out.prompt = Some(format!(
            // l10n: a prompt for an agent.
            "Landing `{theirs}` in `{branch}` stopped on conflicts in: {}. Resolve them in \
             those files, `git add` each, then run `git commit --no-edit`. `arakun vcs undo` \
             takes the whole landing back.",
            list(&files)
        ));
        out.conflicts = files;
        out.started = true;
        out.stopped_at = Some(name);
        break;
    }
    out.not_landed = rest.map(|(name, _, _)| name).collect();
    out.up_to_date = out.with.is_empty() && !out.started;
    out.entry = record(&top, Kind::Land, &before)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::tests::Repo;
    use crate::vcs::restore;

    fn read(dir: &Path, file: &str) -> String {
        std::fs::read_to_string(dir.join(file)).unwrap()
    }

    fn commit(dir: &Path, file: &str, text: &str, message: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        Repo::git_in(dir, &["add", "-A"]);
        Repo::git_in(dir, &["commit", "-qm", message]);
    }

    /// A repository whose `main` moved on after the environment `work` began.
    fn moved_base(name: &str, base_file: &str, base_text: &str) -> (Repo, PathBuf) {
        let repo = Repo::new(name);
        let work = repo.worktree("work");
        commit(&repo.0, base_file, base_text, "base moves");
        (repo, work)
    }

    #[test]
    fn a_clean_sync_is_one_entry_and_undo_takes_it_back() {
        let (repo, work) = moved_base("sync-clean", "new.txt", "from main\n");
        commit(&work, "mine.txt", "mine\n", "my work");
        let was = Repo::git_in(&work, &["rev-parse", "HEAD"]);
        let done = sync(&work, Some("main"), How::Rebase, false, None).unwrap();
        assert!(done.conflicts.is_empty() && !done.up_to_date);
        assert_eq!(read(&work, "new.txt"), "from main\n");
        assert_eq!(read(&work, "mine.txt"), "mine\n");
        assert_eq!(
            Repo::git_in(&work, &["rev-parse", "HEAD~1"]),
            repo.git(&["rev-parse", "main"])
        );
        let entry = history::entry(&work, done.entry.unwrap()).unwrap();
        assert_eq!(entry.kind, Kind::Sync);
        // A second sync has nothing to do.
        assert!(
            sync(&work, Some("main"), How::Rebase, false, None)
                .unwrap()
                .up_to_date
        );
        restore::undo(&work, entry.n, None).unwrap();
        assert_eq!(Repo::git_in(&work, &["rev-parse", "HEAD"]), was);
        assert!(!work.join("new.txt").exists());
        assert_eq!(read(&work, "mine.txt"), "mine\n");
    }

    #[test]
    fn a_sync_keeps_changes_that_are_not_committed() {
        let (_repo, work) = moved_base("sync-dirty", "new.txt", "from main\n");
        std::fs::write(work.join("kept.txt"), "a\nb\nmine\n").unwrap();
        std::fs::write(work.join("untracked.txt"), "new\n").unwrap();
        let stashes = Repo::git_in(&work, &["stash", "list"]);
        let done = sync(&work, Some("main"), How::Merge, false, None).unwrap();
        assert!(done.entry.is_some() && done.kept.is_none());
        assert_eq!(read(&work, "new.txt"), "from main\n");
        assert_eq!(read(&work, "kept.txt"), "a\nb\nmine\n");
        assert_eq!(read(&work, "untracked.txt"), "new\n");
        // The shared stash list was not touched.
        assert_eq!(Repo::git_in(&work, &["stash", "list"]), stashes);
    }

    #[test]
    fn a_sync_that_would_conflict_changes_nothing_until_asked_to_start() {
        let (_repo, work) = moved_base("sync-conflict", "kept.txt", "theirs\nb\n");
        commit(&work, "kept.txt", "mine\nb\n", "my work");
        let was = Repo::git_in(&work, &["rev-parse", "HEAD"]);
        let asked = sync(&work, Some("main"), How::Rebase, false, None).unwrap();
        assert_eq!(asked.conflicts, ["kept.txt"]);
        assert!(!asked.started && asked.entry.is_none());
        assert_eq!(Repo::git_in(&work, &["rev-parse", "HEAD"]), was);
        assert_eq!(read(&work, "kept.txt"), "mine\nb\n");

        let started = sync(&work, Some("main"), How::Rebase, true, None).unwrap();
        assert!(started.started);
        assert_eq!(started.conflicts, ["kept.txt"]);
        let prompt = started.prompt.unwrap();
        assert!(prompt.contains("kept.txt") && prompt.contains("git rebase --continue"));
        assert!(read(&work, "kept.txt").contains("<<<<<<<"));
        // Nothing else starts while it is open.
        assert!(sync(&work, Some("main"), How::Rebase, true, None).is_err());

        restore::undo(&work, started.entry.unwrap(), None).unwrap();
        assert_eq!(Repo::git_in(&work, &["rev-parse", "HEAD"]), was);
        assert_eq!(
            Repo::git_in(&work, &["symbolic-ref", "--short", "HEAD"]),
            "work"
        );
        assert_eq!(read(&work, "kept.txt"), "mine\nb\n");
        assert!(!rebasing(&work));
    }

    #[test]
    fn a_sync_moves_no_other_environments_branch() {
        let (repo, work) = moved_base("sync-alone", "new.txt", "from main\n");
        commit(&work, "mine.txt", "mine\n", "my work");
        // A branch stacked on this one, checked out in another environment.
        Repo::git_in(&work, &["config", "rebase.updateRefs", "true"]);
        Repo::git_in(&work, &["branch", "stacked"]);
        let other = Repo::git_in(&work, &["rev-parse", "stacked"]);
        sync(&work, Some("main"), How::Rebase, false, None).unwrap();
        assert_eq!(repo.git(&["rev-parse", "stacked"]), other);
    }

    #[test]
    fn landing_stops_at_the_worker_that_conflicts() {
        let repo = Repo::new("land");
        let (a, b, c) = (repo.worktree("a"), repo.worktree("b"), repo.worktree("c"));
        commit(&a, "a.txt", "a\n", "a's work");
        commit(&b, "kept.txt", "from b\nb\n", "b's work");
        commit(&c, "c.txt", "c\n", "c's work");
        commit(
            &repo.0,
            "kept.txt",
            "from the captain\nb\n",
            "the captain's work",
        );
        std::fs::write(c.join("c.txt"), "c, and more\n").unwrap();
        let was = repo.git(&["rev-parse", "HEAD"]);
        let names = ["a".to_string(), "b".to_string(), "c".to_string()];
        let done = land(&repo.0, &names, None).unwrap();
        // The clean ones went first, though `b` was asked for before `c`.
        assert_eq!(done.with, ["a", "c"]);
        assert_eq!(done.stopped_at.as_deref(), Some("b"));
        assert_eq!(done.conflicts, ["kept.txt"]);
        assert_eq!(done.uncommitted, ["c"]);
        assert!(done.started && done.not_landed.is_empty());
        assert!(done.prompt.unwrap().contains("git commit --no-edit"));
        assert_eq!(read(&repo.0, "a.txt"), "a\n");
        assert_eq!(read(&repo.0, "c.txt"), "c\n");
        assert!(read(&repo.0, "kept.txt").contains("<<<<<<<"));
        let entry = history::entry(&repo.0, done.entry.unwrap()).unwrap();
        assert_eq!(entry.kind, Kind::Land);

        restore::undo(&repo.0, entry.n, None).unwrap();
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), was);
        assert!(!repo.0.join("a.txt").exists());
        assert_eq!(read(&repo.0, "kept.txt"), "from the captain\nb\n");
        assert!(!merging(&repo.0));
    }

    #[test]
    fn landing_takes_a_branch_by_name_and_refuses_what_it_cannot_do() {
        let repo = Repo::new("land-names");
        let a = repo.worktree("a");
        commit(&a, "a.txt", "a\n", "a's work");
        repo.git(&["branch", "loose", "a"]);
        let done = land(&repo.0, &["loose".to_string()], None).unwrap();
        assert_eq!(done.with, ["loose"]);
        // The same commits again: nothing to land.
        assert!(land(&repo.0, &["a".to_string()], None).unwrap().up_to_date);
        assert!(land(&repo.0, &["nobody".to_string()], None).is_err());
        assert!(land(&repo.0, &["main".to_string()], None).is_err());
        repo.write("kept.txt", "not committed\n");
        assert!(land(&repo.0, &["a".to_string()], None).is_err());
    }
}
