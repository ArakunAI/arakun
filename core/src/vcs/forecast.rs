//! The conflict forecast: which files of an environment would conflict with
//! its base branch or with another environment if the two were merged now.
//! Git merges the two in memory (`git merge-tree`); no file and no branch
//! changes. It compares checkpoints, so work that is not committed counts.

use std::path::Path;

use super::checkpoint;

/// The first git with `merge-tree --write-tree`.
const NEEDS: (u32, u32) = (2, 38);
/// The most other environments one forecast looks at.
const MAX_ENVIRONMENTS: usize = 30;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    crate::platform::output_within(&mut cmd, None, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().strip_prefix("git version ")?.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?;
    let digits = minor.find(|c: char| !c.is_ascii_digit());
    let minor = minor[..digits.unwrap_or(minor.len())].parse().ok()?;
    Some((major, minor))
}

/// Why there is no forecast.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Off {
    /// The git here is older than 2.38; the text is what it calls itself.
    OldGit(String),
    NotARepository,
}

impl std::fmt::Display for Off {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Off::OldGit(found) => write!(
                f,
                // l10n: a reply of `arakun vcs conflicts`, read in a terminal and by agents.
                "the conflict forecast needs git {}.{} or newer; this is {found}",
                NEEDS.0, NEEDS.1
            ),
            // l10n: a reply of `arakun vcs conflicts`.
            Off::NotARepository => write!(f, "not in a git repository"),
        }
    }
}

/// The files that would conflict when `theirs` is merged into `ours` (two
/// commits). Empty when the merge is clean; None when git cannot merge the
/// two at all, as with histories that share no commit.
pub fn against(dir: &Path, ours: &str, theirs: &str) -> Option<Vec<String>> {
    let mut cmd = crate::git::git(dir);
    cmd.args([
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
        ours,
        theirs,
    ]);
    let out = crate::platform::output_within(&mut cmd, None, crate::platform::GIT_LOCAL).ok()?;
    // 0 is a clean merge and 1 a merge with conflicts.
    if !matches!(out.status.code(), Some(0 | 1)) {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    // The tree of the merge comes first. Git also ends with 1 and no tree
    // when it does not know one of the two commits.
    let mut fields = text.split('\0');
    let tree = fields.next()?;
    if tree.len() < 40 || !tree.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut files: Vec<String> = fields
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    Some(files)
}

/// What one environment was compared with, and the files that would conflict.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Forecast {
    /// The base branch (`origin/main`), or the other environment's name.
    pub with: String,
    pub base: bool,
    /// The branch the other environment is on.
    pub branch: Option<String>,
    pub files: Vec<String>,
}

/// The branch new work here is merged into: the remote's default branch, or
/// the local one of that name.
pub(super) fn base(dir: &Path) -> Option<String> {
    let name = crate::git::default_base(dir, "origin");
    [format!("origin/{name}"), name].into_iter().find(|b| {
        git(
            dir,
            &["rev-parse", "--verify", "-q", &format!("{b}^{{commit}}")],
        )
        .is_some()
    })
}

/// The forecast of the environment at `dir`, whose files are in the commit
/// `ours` (a checkpoint, or HEAD): against its base branch, then against the
/// newest checkpoint of every other environment of the repository. A pair git
/// cannot merge is left out.
pub fn of(dir: &Path, ours: &str) -> Result<Vec<Forecast>, Off> {
    let found = git(dir, &["--version"]).ok_or(Off::NotARepository)?;
    if version(&found).is_none_or(|v| v < NEEDS) {
        return Err(Off::OldGit(found));
    }
    let me = checkpoint::environment_of(dir).ok_or(Off::NotARepository)?;
    let mut all = Vec::new();
    if let Some(base) = base(dir)
        && let Some(files) = against(dir, ours, &base)
    {
        all.push(Forecast {
            with: base,
            base: true,
            branch: None,
            files,
        });
    }
    let others = checkpoint::environments(dir)
        .into_iter()
        .filter(|e| *e != me)
        .take(MAX_ENVIRONMENTS);
    for other in others {
        let Some(newest) = checkpoint::listed(dir, &other).pop() else {
            continue;
        };
        if let Some(files) = against(dir, ours, &newest.commit) {
            all.push(Forecast {
                with: other,
                base: false,
                branch: newest.branch,
                files,
            });
        }
    }
    Ok(all)
}

/// The forecast of the environment at `dir` with its files as they are now;
/// with checkpoints off, with what is committed.
pub fn now(dir: &Path) -> Result<Vec<Forecast>, Off> {
    let seen = checkpoint::Meta {
        kind: checkpoint::Kind::Seen,
        session: None,
        turn: None,
        name: None,
    };
    let ours = match crate::settings::checkpoints() {
        true => checkpoint::take(dir, &seen).map(|cp| cp.commit),
        false => None,
    }
    .unwrap_or_else(|| "HEAD".to_string());
    of(dir, &ours)
}

/// The base branch of the environment at `dir`, and how many commits it has
/// that the environment's branch does not.
pub fn behind(dir: &Path) -> Option<(String, u32)> {
    let base = base(dir)?;
    let count = git(dir, &["rev-list", "--count", &format!("HEAD..{base}")])?;
    Some((base, count.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::tests::Repo;
    use crate::vcs::checkpoint::{Checkpoint, Kind, Meta, take};

    fn seen(dir: &Path) -> Checkpoint {
        let meta = Meta {
            kind: Kind::Seen,
            session: None,
            turn: None,
            name: None,
        };
        take(dir, &meta).unwrap()
    }

    #[test]
    fn counts_the_commits_the_base_is_ahead() {
        let repo = Repo::new("forecast-behind");
        let work = repo.worktree("work");
        assert_eq!(behind(&work), Some(("main".to_string(), 0)));
        repo.write("new.txt", "x\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "base moves"]);
        assert_eq!(behind(&work), Some(("main".to_string(), 1)));
        assert_eq!(now(&work).unwrap()[0].with, "main");
    }

    #[test]
    fn reads_gits_version() {
        assert_eq!(version("git version 2.54.0 (Apple Git-157)"), Some((2, 54)));
        assert_eq!(version("git version 2.37.1.windows.1\n"), Some((2, 37)));
        assert_eq!(version("git version 3.0rc1"), Some((3, 0)));
        assert_eq!(version("hg 6"), None);
        assert!((2, 37) < NEEDS && (2, 38) >= NEEDS && (3, 0) >= NEEDS);
        let off = Off::OldGit("git version 2.30.0".into()).to_string();
        assert!(off.contains("2.38") && off.contains("2.30.0"), "{off}");
    }

    #[test]
    fn uncommitted_edits_to_one_line_in_two_environments_conflict() {
        let repo = Repo::new("forecast-two");
        let other = repo.worktree("other");
        repo.write("kept.txt", "mine\nb\n");
        repo.write("only-here.txt", "x\n");
        std::fs::write(other.join("kept.txt"), "theirs\nb\n").unwrap();
        std::fs::write(other.join("only-there.txt"), "y\n").unwrap();
        seen(&other);
        let mine = seen(&repo.0);
        let all = of(&repo.0, &mine.commit).unwrap();
        // The repository has no remote: `main` is the base, and it has not moved.
        assert_eq!(all.len(), 2);
        assert!(all[0].base && all[0].with == "main" && all[0].files.is_empty());
        assert_eq!(all[1].with, "other");
        assert_eq!(all[1].branch.as_deref(), Some("other"));
        assert_eq!(all[1].files, ["kept.txt"]);
        // Nothing was written by the forecast.
        assert_eq!(
            std::fs::read_to_string(repo.0.join("kept.txt")).unwrap(),
            "mine\nb\n"
        );
        assert_eq!(
            repo.git(&["status", "--porcelain", "--", "kept.txt"]),
            "M kept.txt"
        );
    }

    #[test]
    fn edits_to_different_files_and_a_rename_against_an_edit_are_clean() {
        let repo = Repo::new("forecast-clean");
        let other = repo.worktree("other");
        repo.write("kept.txt", "a\nb\nmine\n");
        Repo::git_in(&other, &["mv", "kept.txt", "moved.txt"]);
        std::fs::write(other.join("new.txt"), "y\n").unwrap();
        seen(&other);
        let mine = seen(&repo.0);
        let all = of(&repo.0, &mine.commit).unwrap();
        assert_eq!(all[1].with, "other");
        assert!(all[1].files.is_empty(), "{:?}", all[1].files);
    }

    #[test]
    fn a_base_that_moved_under_a_branch_conflicts_with_it() {
        let repo = Repo::new("forecast-base");
        let other = repo.worktree("other");
        std::fs::write(other.join("kept.txt"), "branch\nb\n").unwrap();
        let theirs = seen(&other);
        repo.write("kept.txt", "main\nb\n");
        repo.git(&["commit", "-qam", "main moves"]);
        let all = of(&other, &theirs.commit).unwrap();
        assert!(all[0].base);
        assert_eq!(all[0].files, ["kept.txt"]);
        assert_eq!(
            against(&repo.0, "main", "main").unwrap(),
            Vec::<String>::new()
        );
        assert!(against(&repo.0, "main", "no-such-commit").is_none());
    }
}
