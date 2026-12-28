//! Which run made a commit, so an automation never starts on its own work.
//! Git's log of what was checked out in a folder (its reflog) names every
//! commit made there and when; a run is known by where and when it worked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{ByRun, Engine};

/// The newest entries read of one folder's log.
const ENTRIES: &str = "500";

/// A folder a run worked in, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worked {
    pub by: ByRun,
    pub folder: PathBuf,
    /// Unix seconds.
    pub from: u64,
    /// None while it still works there.
    pub until: Option<u64>,
}

impl Worked {
    /// Where the run `by` worked, when its automation waits on GitHub: only
    /// that one could start on its own commits. `works`: what it started still
    /// goes on in `folder`, or did so last at `last`.
    pub fn of(engine: &Engine, by: ByRun, folder: PathBuf, works: bool, last: u64) -> Option<Self> {
        let entry = engine.store().get(by.automation)?;
        if !entry.automation.trigger.needs_github() {
            return None;
        }
        let run = engine.runs().get(by.run)?;
        let works = works || engine.active().iter().any(|a| a.run().id == by.run);
        Some(Self {
            by,
            folder,
            from: run.started,
            until: (!works).then(|| run.ended.unwrap_or(run.started).max(last)),
        })
    }
}

/// The commits looked up so far. One that no run made is kept too.
#[derive(Clone, Debug, Default)]
pub struct Makers(HashMap<String, Option<ByRun>>);

impl Makers {
    /// Who made `sha`; None when it was not looked up yet.
    pub fn of(&self, sha: &str) -> Option<Option<ByRun>> {
        if sha.is_empty() {
            return Some(None);
        }
        self.0.get(sha).copied()
    }

    /// Those of `shas` still to look up. The others stay known, and what is
    /// not in `shas` is forgotten.
    pub fn unknown(&mut self, shas: &[String]) -> Vec<String> {
        self.0.retain(|sha, _| shas.contains(sha));
        let mut left: Vec<String> = shas
            .iter()
            .filter(|sha| self.of(sha).is_none())
            .cloned()
            .collect();
        left.sort();
        left.dedup();
        left
    }

    pub fn learn(&mut self, found: Vec<(String, Option<ByRun>)>) {
        self.0.extend(found);
    }
}

/// Who made each of `shas`. When two runs worked in a folder at once, the one
/// that began last. Runs git: not for the UI thread.
pub fn who_made(shas: Vec<String>, worked: &[Worked]) -> Vec<(String, Option<ByRun>)> {
    let mut made: HashMap<String, (u64, ByRun)> = HashMap::new();
    let mut logs: HashMap<&Path, Vec<(String, u64)>> = HashMap::new();
    for w in worked {
        let log = logs
            .entry(&w.folder)
            .or_insert_with(|| commits_made_in(&w.folder));
        for (sha, at) in log.iter() {
            let during = *at >= w.from && w.until.is_none_or(|until| *at <= until);
            if during && made.get(sha).is_none_or(|(from, _)| *from <= w.from) {
                made.insert(sha.clone(), (w.from, w.by));
            }
        }
    }
    shas.into_iter()
        .map(|sha| {
            let by = made.get(&sha).map(|(_, by)| *by);
            (sha, by)
        })
        .collect()
}

/// The commits made in the checkout at `dir`, with when. Empty when it is gone.
fn commits_made_in(dir: &Path) -> Vec<(String, u64)> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let args = [
        "log",
        "-g",
        "--date=unix",
        "--format=%H %gd %gs",
        "-n",
        ENTRIES,
        "HEAD",
        "--",
    ];
    let log = crate::git::read(dir, &args).unwrap_or_default();
    log.lines().filter_map(commit_made).collect()
}

/// `<sha> HEAD@{<when>} commit: Fix it`, when the entry made that commit.
fn commit_made(line: &str) -> Option<(String, u64)> {
    let mut parts = line.splitn(3, ' ');
    let (sha, when, what) = (parts.next()?, parts.next()?, parts.next()?);
    let at = when.split_once("@{")?.1.strip_suffix('}')?.parse().ok()?;
    let (did, how) = what.split_once(':').unwrap_or((what, ""));
    let makes = match did.split([' ', '(']).next()? {
        "commit" | "cherry-pick" | "revert" | "am" => true,
        // Only the steps in between: its start and its end are somewhere else.
        "rebase" => !["(start)", "(finish)", "(abort)"]
            .iter()
            .any(|step| did.contains(step)),
        // One that only moves forward takes commits someone else made.
        "merge" => how.contains("Merge made"),
        "pull" => how.contains("Merge made") || did.contains("(pick)"),
        _ => false,
    };
    makes.then(|| (sha.to_string(), at))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000;

    fn run(run: u64, automation: u64) -> ByRun {
        ByRun { run, automation }
    }

    /// Runs git in `dir` at the time `at`.
    fn git(dir: &Path, at: u64, args: &[&str]) -> String {
        let when = format!("{at} +0000");
        let out = crate::git::git(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_COMMITTER_DATE", &when)
            .env("GIT_AUTHOR_DATE", &when)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn commit(dir: &Path, at: u64) -> String {
        git(dir, at, &["commit", "--allow-empty", "-qm", "Work"]);
        git(dir, at, &["rev-parse", "HEAD"])
    }

    #[test]
    fn a_commit_belongs_to_the_run_at_work_where_it_was_made() {
        let root = std::env::temp_dir().join(format!("arakun-made-by-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (main, tree) = (root.join("main"), root.join("tree"));
        std::fs::create_dir_all(&main).unwrap();
        git(&main, T0, &["init", "-qb", "main"]);
        let before = commit(&main, T0);
        let path = tree.to_str().unwrap();
        git(&main, T0, &["worktree", "add", "-qb", "fix", path]);
        let theirs = commit(&tree, T0 + 100);
        // A second later: the same commit at the same time has the same id.
        let person = commit(&main, T0 + 101);
        let later = commit(&tree, T0 + 300);
        // Takes the commit over without making it.
        git(&main, T0 + 120, &["checkout", "-q", "--detach", &theirs]);

        let worked = [
            Worked {
                by: run(1, 7),
                folder: tree.clone(),
                from: T0 + 50,
                until: Some(T0 + 200),
            },
            Worked {
                by: run(2, 8),
                folder: main.clone(),
                from: T0 + 110,
                until: None,
            },
            Worked {
                by: run(3, 9),
                folder: root.join("gone"),
                from: 0,
                until: None,
            },
        ];
        let shas = vec![before, theirs.clone(), person, later];
        let found: Vec<_> = who_made(shas.clone(), &worked)
            .into_iter()
            .map(|(_, by)| by)
            .collect();
        assert_eq!(found, [None, Some(run(1, 7)), None, None]);
        // Two at work there: the one that began last.
        let both = [
            Worked {
                by: run(4, 9),
                from: T0 + 90,
                ..worked[0].clone()
            },
            worked[0].clone(),
        ];
        assert_eq!(
            who_made(vec![theirs.clone()], &both),
            [(theirs, Some(run(4, 9)))]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_an_entry_that_makes_a_commit_counts() {
        let made = |what: &str| commit_made(&format!("abc HEAD@{{12}} {what}")).is_some();
        for what in [
            "commit: Fix it",
            "commit (amend): Fix it",
            "commit (initial): Start",
            "commit (merge): Merge main",
            "cherry-pick: Fix it",
            "rebase (pick): Fix it",
            "merge main: Merge made by the 'ort' strategy.",
            "pull --rebase (pick): Fix it",
        ] {
            assert!(made(what), "{what}");
        }
        for what in [
            "checkout: moving from main to fix",
            "reset: moving to HEAD~1",
            "rebase (start): checkout origin/main",
            "rebase (finish): returning to refs/heads/fix",
            "merge origin/main: Fast-forward",
            "pull: Fast-forward",
            "pull --rebase (start): checkout abc",
            "clone: from github.com:o/r",
            "",
        ] {
            assert!(!made(what), "{what}");
        }
        assert_eq!(
            commit_made("abc HEAD@{12} commit: x"),
            Some(("abc".into(), 12))
        );
    }

    #[test]
    fn a_commit_is_looked_up_once() {
        let mut made = Makers::default();
        let shas = ["a".to_string(), "b".into(), "a".into(), String::new()];
        assert_eq!(made.unknown(&shas), ["a", "b"]);
        made.learn(vec![("a".into(), None), ("b".into(), Some(run(1, 7)))]);
        assert!(made.unknown(&shas).is_empty());
        assert_eq!(
            (made.of("a"), made.of("b")),
            (Some(None), Some(Some(run(1, 7))))
        );
        assert_eq!((made.of("c"), made.of("")), (None, Some(None)));
        // One GitHub no longer shows is forgotten.
        assert_eq!(made.unknown(&["c".to_string()]), ["c"]);
        assert_eq!(made.of("b"), None);
    }
}
