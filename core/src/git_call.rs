//! What the Changes panel asks git in an environment's folder, as one request
//! ([`Call`]). The app runs it in its own folders, and a paired server runs it
//! in its folders when the app asks (`ClientMsg::Git`): both go through
//! [`Call::run`], so a server's environment shows and does what a local one does.

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::git::{self, Change, PrCommit};
use crate::vcs::forecast::{self, Forecast};
use crate::vcs::history::{self, Entry};
use crate::vcs::land::{self, How, Outcome};
use crate::vcs::restore::{self, Refused};

/// One thing to do or read with git in a folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Call {
    /// The changes and where the branch stands: a [`Status`].
    Status,
    /// The diff of one changed file: a [`DiffText`]. Past `limit` bytes it
    /// says how large it is instead, so a huge one does not travel.
    Diff {
        path: String,
        untracked: bool,
        #[serde(default)]
        limit: Option<u64>,
    },
    Stage {
        path: String,
    },
    Unstage {
        path: String,
    },
    Discard {
        change: Change,
    },
    Commit {
        message: String,
        all: bool,
    },
    Push {
        remote: String,
        branch: String,
    },
    Pull,
    Fetch,
    /// The checked-out branch's pull request, when it has one.
    PrView,
    /// What a new pull request starts with: a `git::PrPlan`. With `onto`,
    /// for that base, and nothing when the remote has no such branch.
    PrPlan {
        remote: String,
        branch: String,
        #[serde(default)]
        onto: Option<String>,
    },
    /// Pushes when it has to and opens the pull request: its address.
    PrCreate(NewPr),
    /// What a model writes a pull request's description from: a [`PrSource`].
    PrSource {
        remote: String,
        base: String,
        branch: String,
        max_diff: usize,
    },
    /// What a model writes a commit message from: a [`CommitSource`].
    CommitSource {
        all: bool,
        max_diff: usize,
    },
    /// The history of the folder's environment, newest first: a
    /// [`HistoryPage`] with `limit` entries at most.
    History {
        limit: usize,
    },
    /// What history entry `n` changed, as one diff: a [`DiffText`].
    EntryDiff {
        n: u64,
        #[serde(default)]
        limit: Option<u64>,
    },
    /// Who wrote each line of the file at `path` as it is now: the
    /// [`crate::vcs::authorship::Line`]s without their text, or none for a
    /// file git does not follow.
    Blame {
        path: String,
    },
    /// What the folder's environment would conflict with if merged now: a
    /// [`Conflicts`].
    Conflicts,
    /// Brings the environment's branch onto its base: a [`Landing`].
    Sync {
        #[serde(default)]
        onto: Option<String>,
        #[serde(default)]
        merge: bool,
        /// Leave a conflict in the files instead of changing nothing.
        #[serde(default)]
        start: bool,
    },
    /// Merges the branches of the environments `names` into this one: a
    /// [`Landing`].
    Land {
        names: Vec<String>,
    },
    /// Takes history entry `n` back: a [`PutBack`].
    Undo {
        n: u64,
    },
    /// Puts the files back as they were after history entry `n`: a [`PutBack`].
    Restore {
        n: u64,
    },
}

/// What the History section of the Changes panel shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryPage {
    pub entries: Vec<Entry>,
    /// Turns open in the environment now: undo waits for them.
    pub turns_open: usize,
    /// Checkpoints are turned off where the folder is: nothing new is kept.
    pub off: bool,
}

/// What an environment would conflict with, for its row in the window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflicts {
    /// Why there is no forecast, in words for a person.
    #[serde(default)]
    pub off: Option<String>,
    /// The base branch and each other environment it was compared with.
    #[serde(default)]
    pub with: Vec<Forecast>,
    /// The base branch, and how many commits it has that this branch lacks.
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub behind: u32,
}

fn conflicts(dir: &Path) -> Conflicts {
    let (base, behind) = forecast::behind(dir).unzip();
    let (with, off) = match forecast::now(dir) {
        Ok(with) => (with, None),
        Err(off) => (Vec::new(), Some(off.to_string())),
    };
    Conflicts {
        off,
        with,
        base,
        behind: behind.unwrap_or(0),
    }
}

/// How a sync or a landing from the window ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Landing {
    /// Set when nothing was done.
    #[serde(default)]
    pub refused: Option<Refused>,
    #[serde(default)]
    pub done: Outcome,
}

impl Landing {
    fn of(done: Result<Outcome, Refused>) -> Landing {
        match done {
            Ok(done) => Landing {
                refused: None,
                done,
            },
            Err(refused) => Landing {
                refused: Some(refused),
                done: Outcome::default(),
            },
        }
    }
}

/// How an undo or a restore from the window ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutBack {
    /// Set when nothing was put back.
    pub refused: Option<Refused>,
    /// The history entry the undo or restore made.
    pub entry: Option<u64>,
    /// Files written or deleted.
    pub files: usize,
    /// Files a later entry changed too, left alone.
    pub skipped: usize,
    /// The commit the branch went back to, when it moved.
    pub head: Option<String>,
    /// A remote branch still has the commits the branch left.
    pub pushed: bool,
}

impl PutBack {
    fn of(done: Result<restore::Done, Refused>) -> PutBack {
        match done {
            Err(refused) => PutBack {
                refused: Some(refused),
                ..PutBack::default()
            },
            Ok(done) => {
                let moved = done
                    .entry
                    .as_ref()
                    .filter(|e| e.after.head != e.before.head)
                    .and_then(|e| e.after.head.clone());
                PutBack {
                    refused: None,
                    entry: done.entry.as_ref().map(|e| e.n),
                    files: done.plan.write.len() + done.plan.delete.len(),
                    skipped: done.skipped.len(),
                    head: moved,
                    pushed: done.pushed,
                }
            }
        }
    }
}

/// The diff of history entry `n`, or its size once it is past `limit`.
fn entry_diff(dir: &Path, n: u64, limit: Option<u64>) -> Result<DiffText> {
    let entry = history::entry(dir, n).ok_or_else(|| anyhow::anyhow!("no history entry {n}"))?;
    let (Some(before), Some(after)) = (entry.before.checkpoint, entry.after.checkpoint) else {
        bail!("{}", Refused::NoCheckpoint);
    };
    let text = git::read(
        dir,
        &["diff", "--no-ext-diff", "--no-textconv", &before, &after],
    )?;
    Ok(match limit {
        Some(limit) if text.len() as u64 > limit => DiffText::TooLarge(text.len() as u64),
        _ => DiffText::Text(text),
    })
}

/// The changes in a folder and where its branch stands.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub changes: Vec<Change>,
    pub sync: git::Sync,
}

/// A file's diff, or its size when that is past what a tab shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffText {
    Text(String),
    TooLarge(u64),
}

/// A pull request to open from the Create pull request dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPr {
    pub remote: String,
    pub branch: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

/// What a model reads to write a pull request (`pr_writer`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrSource {
    pub commits: Vec<PrCommit>,
    /// `git diff --stat`: every changed file with its counts.
    pub stat: String,
    /// The diff, cut at `max_diff` characters.
    pub diff: String,
    pub cut: bool,
    pub template: Option<String>,
}

/// What a model reads to write a commit message (`pr_writer::commit`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSource {
    /// `git diff --stat` of what the commit takes, new files listed too.
    pub stat: String,
    /// The diff, cut at `max_diff` characters.
    pub diff: String,
    pub cut: bool,
    /// The last commits' subjects, newest first: the style to follow.
    pub recent: Vec<String>,
}

impl Call {
    /// Runs it in `dir`, blocking. What it found, as JSON: the same on both
    /// sides of a server's connection.
    pub fn run(self, dir: &Path) -> Result<Value> {
        Ok(match self {
            Call::Status => {
                let (changes, sync) = git::status_and_sync(dir)?;
                json!(Status { changes, sync })
            }
            Call::Diff {
                path,
                untracked,
                limit,
            } => {
                inside(&path)?;
                json!(diff(dir, &path, untracked, limit)?)
            }
            Call::Stage { path } => {
                inside(&path)?;
                json!(git::stage(dir, &path)?)
            }
            Call::Unstage { path } => {
                inside(&path)?;
                json!(git::unstage(dir, &path)?)
            }
            Call::Discard { change } => {
                inside(&change.path)?;
                json!(git::discard(dir, &change)?)
            }
            Call::Commit { message, all } => json!(git::commit(dir, &message, all)?),
            Call::Push { remote, branch } => {
                // A read-only Arakun sends nothing, the branch included.
                if crate::host::github_read_only() {
                    bail!("{}", crate::host::get().github_read_only);
                }
                name(&remote)?;
                name(&branch)?;
                json!(git::push(dir, &remote, &branch)?)
            }
            Call::Pull => json!(git::pull(dir)?),
            Call::Fetch => json!(git::fetch(dir)?),
            Call::PrView => json!(git::pr_view(dir)),
            Call::PrPlan {
                remote,
                branch,
                onto: None,
            } => json!(git::pr_plan(dir, &remote, &branch)),
            Call::PrPlan {
                remote,
                branch,
                onto: Some(onto),
            } => json!(git::pr_plan_onto(dir, &remote, &branch, &onto)),
            Call::PrCreate(pr) => json!(create_pr(dir, &pr, false)?),
            Call::PrSource {
                remote,
                base,
                branch,
                max_diff,
            } => json!(pr_source(dir, &remote, &base, &branch, max_diff)),
            Call::CommitSource { all, max_diff } => json!(commit_source(dir, all, max_diff)?),
            Call::History { limit } => {
                let off = !crate::settings::checkpoints();
                if !off {
                    // A commit made in a terminal just now shows too.
                    history::catch_up(dir);
                }
                json!(HistoryPage {
                    entries: history::read(dir, limit.min(500)),
                    turns_open: crate::vcs::checkpoint::top_of(dir)
                        .map_or(0, |top| history::turns_open(&top)),
                    off,
                })
            }
            Call::EntryDiff { n, limit } => json!(entry_diff(dir, n, limit)?),
            Call::Blame { path } => {
                let mut lines = crate::vcs::authorship::blame_file(dir, &path).unwrap_or_default();
                for line in &mut lines {
                    line.text.clear();
                }
                json!(lines)
            }
            Call::Conflicts => json!(conflicts(dir)),
            Call::Sync { onto, merge, start } => {
                let how = if merge { How::Merge } else { How::Rebase };
                json!(Landing::of(land::sync(
                    dir,
                    onto.as_deref(),
                    how,
                    start,
                    None
                )))
            }
            Call::Land { names } => json!(Landing::of(land::land(dir, &names, None))),
            Call::Undo { n } => json!(PutBack::of(restore::undo(dir, n, None))),
            Call::Restore { n } => json!(PutBack::of(restore::restore(dir, n, &[], None))),
        })
    }

    /// The longest it may take on the other side. A commit runs its hooks,
    /// and a push or pull goes as fast as the network.
    pub fn limit(&self) -> Duration {
        match self {
            Call::Commit { .. } | Call::Push { .. } | Call::Pull | Call::PrCreate(_) => {
                crate::platform::GIT_LONG
            }
            // Several reads, each with its own limit.
            Call::PrPlan { .. } | Call::PrSource { .. } | Call::CommitSource { .. } => {
                crate::platform::GIT_REMOTE * 3
            }
            _ => crate::platform::GIT_REMOTE,
        }
    }
}

/// Refuses a path that leaves the folder: a server takes these from a device.
/// Rooted and drive paths count on every platform, since the server may run
/// on another one than the app.
fn inside(path: &str) -> Result<()> {
    if path.is_empty()
        || Path::new(path).is_absolute()
        || path.starts_with(['/', '\\'])
        || path.as_bytes().get(1) == Some(&b':')
        || path.split(['/', '\\']).any(|c| c == "..")
    {
        bail!("refusing to touch {path}");
    }
    Ok(())
}

/// Refuses a remote or branch git would read as a flag: a server takes
/// these from a device too.
fn name(name: &str) -> Result<()> {
    if name.is_empty() || name.starts_with('-') {
        bail!("refusing to push to {name:?}");
    }
    Ok(())
}

/// The diff of `path`, or its size once it is past `limit`.
pub fn diff(dir: &Path, path: &str, untracked: bool, limit: Option<u64>) -> Result<DiffText> {
    // A new file that large makes a diff at least as large: git need not
    // read it. A tracked one's diff may be a line of it.
    if untracked
        && let Some(limit) = limit
        && let Ok(meta) = std::fs::metadata(dir.join(path))
        && meta.len() > limit
    {
        return Ok(DiffText::TooLarge(meta.len()));
    }
    let text = git::diff(dir, path, untracked)?;
    Ok(match limit {
        Some(limit) if text.len() as u64 > limit => DiffText::TooLarge(text.len() as u64),
        _ => DiffText::Text(text),
    })
}

/// Opens the pull request `pr` from the branch checked out in `dir`, pushing
/// it first when the remote lacks commits. `web` opens GitHub's form in this
/// machine's browser instead: then there is no address to give back.
pub fn create_pr(dir: &Path, pr: &NewPr, web: bool) -> Result<Option<String>> {
    let NewPr {
        remote,
        branch,
        base,
        title,
        body,
        draft,
    } = pr;
    // The push state below is the checkout's: of another branch it would
    // say nothing about this one.
    let on = git::current_branch(dir);
    if on.as_deref() != Some(branch.as_str()) {
        bail!(
            "The folder is on {} now. Check out {branch} to create its pull request.",
            on.as_deref().unwrap_or("no branch")
        );
    }
    // Read again: a commit made while the dialog was open would stay behind,
    // and gh pushes nothing with --head. Not knowing is no reason to skip
    // the push.
    let Some(needs_push) = git::needs_push(dir, remote) else {
        bail!("Couldn't read the branch's state, so nothing was pushed or created.");
    };
    if needs_push {
        // A read-only Arakun sends nothing, the branch included.
        if crate::host::github_read_only() {
            bail!("{}", crate::host::get().github_read_only);
        }
        git::push(dir, remote, branch)?;
    }
    // After the push: on a fork the head names its owner.
    let head = git::pr_head(dir, remote, branch);
    if web {
        git::pr_create_web(dir, &head, base, title).map(|()| None)
    } else {
        git::pr_create(dir, &head, base, title, body, *draft).map(Some)
    }
}

/// Reads what a model writes a pull request for `branch` into `base` from.
pub fn pr_source(dir: &Path, remote: &str, base: &str, branch: &str, max_diff: usize) -> PrSource {
    // The branch the dialog names, not whatever is checked out by now, and
    // one commit for every read, also when the branch moves meanwhile.
    let tip = git::branch_tip(dir, branch).unwrap_or_else(|| "HEAD".into());
    let (stat, diff, cut) = git::pr_diff(dir, remote, base, &tip, max_diff);
    PrSource {
        commits: git::pr_commits_at(dir, remote, base, &tip),
        stat,
        diff,
        cut,
        template: git::pr_template(dir, remote),
    }
}

/// Reads what a model writes the message of a commit from: all changes, or
/// only the staged ones.
pub fn commit_source(dir: &Path, all: bool, max_diff: usize) -> Result<CommitSource> {
    let (stat, diff, cut) = git::commit_diff(dir, all, max_diff)?;
    Ok(CommitSource {
        stat,
        diff,
        cut,
        recent: git::recent_subjects(dir, RECENT),
    })
}

/// How many earlier subjects show a model the repository's style.
const RECENT: usize = 12;

/// The server's answer to request `reference`. A git that ran out of time
/// says so, so the app waits before it asks again, as it does with its own.
pub fn reply(reference: u64, result: Result<Value>) -> Value {
    match result {
        Ok(value) => json!({ "type": "git", "ref": reference, "ok": value }),
        Err(error) if git::timed_out(&error) => json!({
            "type": "git", "ref": reference, "error": error.to_string(), "timed_out": true,
        }),
        Err(error) => json!({ "type": "git", "ref": reference, "error": error.to_string() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_reads_back_as_it_was_written() {
        let calls = [
            Call::Status,
            Call::Diff {
                path: "src/a.rs".into(),
                untracked: true,
                limit: Some(8),
            },
            Call::Commit {
                message: "fix: it".into(),
                all: false,
            },
            Call::History { limit: 30 },
            Call::EntryDiff { n: 4, limit: None },
            Call::Blame {
                path: "src/a.rs".into(),
            },
            Call::Conflicts,
            Call::Sync {
                onto: Some("main".into()),
                merge: false,
                start: true,
            },
            Call::Land {
                names: vec!["worker".into()],
            },
            Call::Undo { n: 4 },
            Call::Restore { n: 4 },
            Call::PrCreate(NewPr {
                remote: "origin".into(),
                branch: "fix".into(),
                base: "main".into(),
                title: "fix: it".into(),
                body: "why".into(),
                draft: true,
            }),
        ];
        for call in calls {
            let text = serde_json::to_string(&call).unwrap();
            assert_eq!(serde_json::from_str::<Call>(&text).unwrap(), call);
        }
        assert_eq!(
            serde_json::to_value(Call::Pull).unwrap(),
            json!({ "op": "pull" })
        );
    }

    #[test]
    fn paths_that_leave_the_folder_are_refused() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a\\..\\x",
            "\\Windows\\x",
            "C:\\x",
            "C:x",
        ] {
            assert!(inside(bad).is_err(), "{bad}");
        }
        for good in ["a.rs", "src/a.rs", "a..b/c"] {
            assert!(inside(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn a_diff_past_its_limit_says_its_size() {
        let dir = std::env::temp_dir().join(format!("arakun-git-call-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git::init(&dir).unwrap();
        std::fs::write(dir.join("big.txt"), "x".repeat(100)).unwrap();
        assert_eq!(
            diff(&dir, "big.txt", true, Some(10)).unwrap(),
            DiffText::TooLarge(100)
        );
        // The file is under the limit and its diff, with git's lines, over it.
        let DiffText::TooLarge(size) = diff(&dir, "big.txt", true, Some(100)).unwrap() else {
            panic!("shown whole");
        };
        assert!(size > 100);
        let DiffText::Text(text) = diff(&dir, "big.txt", true, None).unwrap() else {
            panic!("no diff");
        };
        assert!(text.contains("+xxx"));
        // A large tracked file with a small change shows that change.
        git::stage(&dir, "big.txt").unwrap();
        let committed = std::process::Command::new("git")
            .current_dir(&dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "big",
            ])
            .status()
            .unwrap();
        assert!(committed.success());
        std::fs::write(dir.join("big.txt"), "x".repeat(99) + "y").unwrap();
        let DiffText::Text(text) = diff(&dir, "big.txt", false, Some(1000)).unwrap() else {
            panic!("a small diff said too large");
        };
        assert!(text.contains("+xxx"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_git_would_read_as_flags_are_refused() {
        let push = |remote: &str, branch: &str| Call::Push {
            remote: remote.into(),
            branch: branch.into(),
        };
        let dir = Path::new("/nonexistent");
        for (remote, branch) in [("--receive-pack=x", "main"), ("origin", "-f"), ("", "main")] {
            let err = push(remote, branch).run(dir).unwrap_err().to_string();
            assert!(err.contains("refusing"), "{err}");
        }
        let discard = Call::Discard {
            change: Change {
                path: "C:\\x".into(),
                kind: git::ChangeKind::Modified,
                added: 0,
                removed: 0,
                staged: false,
                unstaged: true,
            },
        };
        assert!(discard.run(dir).is_err());
    }

    #[test]
    fn a_reply_carries_its_request() {
        assert_eq!(
            reply(3, Ok(json!(null))),
            json!({ "type": "git", "ref": 3, "ok": null })
        );
        assert_eq!(
            reply(4, Err(anyhow::anyhow!("no"))),
            json!({ "type": "git", "ref": 4, "error": "no" })
        );
        let slow = std::io::Error::new(std::io::ErrorKind::TimedOut, "git status took too long");
        assert_eq!(
            reply(5, Err(slow.into())),
            json!({ "type": "git", "ref": 5, "error": "git status took too long", "timed_out": true })
        );
    }
    #[test]
    fn an_environment_is_forecast_synced_and_landed_through_calls() {
        use crate::vcs::checkpoint::tests::Repo;
        let repo = Repo::new("call-land");
        let work = repo.worktree("work");
        repo.write("new.txt", "from main\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "base moves"]);
        std::fs::write(work.join("mine.txt"), "mine\n").unwrap();
        Repo::git_in(&work, &["add", "-A"]);
        Repo::git_in(&work, &["commit", "-qm", "my work"]);
        let found: Conflicts = serde_json::from_value(Call::Conflicts.run(&work).unwrap()).unwrap();
        assert_eq!((found.base.as_deref(), found.behind), (Some("main"), 1));
        assert!(found.off.is_none() && found.with[0].files.is_empty());
        let sync = Call::Sync {
            onto: None,
            merge: false,
            start: false,
        };
        let synced: Landing = serde_json::from_value(sync.run(&work).unwrap()).unwrap();
        assert!(synced.refused.is_none() && synced.done.entry.is_some());
        let land = Call::Land {
            names: vec!["work".into()],
        };
        let landed: Landing = serde_json::from_value(land.run(&repo.0).unwrap()).unwrap();
        assert_eq!(landed.done.with, ["work"]);
        let none = Call::Land {
            names: vec!["nobody".into()],
        };
        let none: Landing = serde_json::from_value(none.run(&repo.0).unwrap()).unwrap();
        assert!(matches!(none.refused, Some(Refused::Failed(_))));
    }
    #[test]
    fn the_history_is_read_and_an_entry_undone_through_calls() {
        use crate::vcs::checkpoint::tests::Repo;
        use crate::vcs::checkpoint::{Kind, Meta, take};
        let repo = Repo::new("call-history");
        let start = take(&repo.0, &Meta::turn(Kind::TurnStart, Some("s".into()), 1)).unwrap();
        repo.write("kept.txt", "changed\n");
        let end = take(&repo.0, &Meta::turn(Kind::TurnEnd, Some("s".into()), 1)).unwrap();
        history::record_turn(&repo.0, &start, &end, history::Who::default(), false).unwrap();
        let page = Call::History { limit: 30 }.run(&repo.0).unwrap();
        let page: HistoryPage = serde_json::from_value(page).unwrap();
        assert_eq!((page.entries.len(), page.turns_open), (1, 0));
        let n = page.entries[0].n;
        let diff = Call::EntryDiff { n, limit: None }.run(&repo.0).unwrap();
        let DiffText::Text(diff) = serde_json::from_value(diff).unwrap() else {
            panic!("too large");
        };
        assert!(diff.contains("+changed"), "{diff}");
        let small = Call::EntryDiff { n, limit: Some(4) }.run(&repo.0).unwrap();
        assert!(matches!(
            serde_json::from_value(small).unwrap(),
            DiffText::TooLarge(_)
        ));
        let blame = Call::Blame {
            path: "kept.txt".into(),
        };
        let lines: Vec<crate::vcs::authorship::Line> =
            serde_json::from_value(blame.run(&repo.0).unwrap()).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.is_empty());
        let back: PutBack = serde_json::from_value(Call::Undo { n }.run(&repo.0).unwrap()).unwrap();
        assert_eq!((back.refused, back.files, back.head), (None, 1, None));
        assert_eq!(
            std::fs::read_to_string(repo.0.join("kept.txt")).unwrap(),
            "a\nb\n"
        );
        let none: PutBack =
            serde_json::from_value(Call::Undo { n: 99 }.run(&repo.0).unwrap()).unwrap();
        assert_eq!(none.refused, Some(Refused::NoEntry(99)));
        assert!(Call::EntryDiff { n: 99, limit: None }.run(&repo.0).is_err());
    }
}
