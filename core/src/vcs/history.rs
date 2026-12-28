//! The history of an environment: what happened to its files and branches,
//! one JSON line per entry in `<git common dir>/arakun/history/<environment>.jsonl`.
//! Each entry holds the branch, its commit and the checkpoint before and
//! after, so any of them can be taken back.
//!
//! Arakun does not stand between an agent and git. It learns what happened
//! when it takes a checkpoint: at a turn's start and end, and when the
//! history is read ([`catch_up`]).

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::checkpoint::{self, Checkpoint};

/// Commits listed in one entry; a pull can bring thousands.
const MAX_COMMITS: usize = 50;

/// How much of the file's end [`read`] looks at. An entry is a few hundred
/// bytes, so this is over a thousand of them.
const TAIL_BYTES: u64 = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A turn of a session, with what its agent did with git inside it.
    Turn,
    /// HEAD or the branch moved with no turn open: a commit, a pull, a checkout.
    Git,
    /// Files changed with no turn open: a person's edits, or a terminal's.
    Edit,
    Restore,
    Undo,
    Sync,
    Land,
    /// A checkpoint with a name.
    Named,
}

/// Where an environment stood at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// None with a detached HEAD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The checkpoint's commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
}

impl State {
    pub fn of(cp: &Checkpoint) -> State {
        State {
            head: cp.head.clone(),
            branch: cp.branch.clone(),
            checkpoint: Some(cp.commit.clone()),
        }
    }

    /// Whether HEAD or the branch is elsewhere than in `before`.
    pub fn moved_from(&self, before: &State) -> bool {
        self.head != before.head || self.branch != before.branch
    }
}

/// Whose turn an entry was.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Who {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u32>,
    /// The agent's id, such as `claude`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its number in the environment, rising from 1.
    pub n: u64,
    /// Unix seconds.
    pub at: u64,
    pub kind: Kind,
    #[serde(flatten)]
    pub who: Who,
    pub before: State,
    pub after: State,
    /// The commits that are new on the branch, newest first, at most
    /// [`MAX_COMMITS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    /// How many files differ between the two checkpoints.
    #[serde(default)]
    pub files: u32,
    /// Another session had a turn open in this environment meanwhile, so the
    /// files this one changed cannot be told from the other's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// For an undo: the entry it took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<u64>,
}

/// One writer per file at a time: sessions of one environment end their
/// turns on different threads of this process.
static WRITING: Mutex<()> = Mutex::new(());

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    crate::platform::output_within(&mut cmd, None, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The folder in the repository's shared `.git` that holds the history files.
fn folder(dir: &Path) -> Option<PathBuf> {
    Some(checkpoint::common_dir(dir)?.join("arakun").join("history"))
}

/// The history file of the environment whose checkout `dir` is in.
pub fn file(dir: &Path) -> Option<PathBuf> {
    let environment = checkpoint::environment_of(dir)?;
    Some(folder(dir)?.join(format!("{environment}.jsonl")))
}

fn parse(text: &str) -> Vec<Entry> {
    // A line cut short by a crash, or written by a newer Arakun, is skipped.
    text.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn read_tail(path: &Path) -> Vec<Entry> {
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(TAIL_BYTES);
    let mut bytes = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    // The first line of a tail is likely cut.
    let text = match (from, text.find('\n')) {
        (0, _) => &text[..],
        (_, Some(nl)) => &text[nl + 1..],
        (_, None) => "",
    };
    parse(text)
}

/// The newest `limit` entries of the environment at `dir`, newest first.
pub fn read(dir: &Path, limit: usize) -> Vec<Entry> {
    let Some(path) = file(dir) else {
        return Vec::new();
    };
    let mut all = read_tail(&path);
    all.reverse();
    all.truncate(limit);
    all
}

/// One entry by its number.
pub fn entry(dir: &Path, n: u64) -> Option<Entry> {
    let path = file(dir)?;
    if let Some(found) = read_tail(&path).into_iter().find(|e| e.n == n) {
        return Some(found);
    }
    // Older than the tail.
    parse(&std::fs::read_to_string(&path).ok()?)
        .into_iter()
        .find(|e| e.n == n)
}

/// What an entry is made from; [`append`] gives it its number and time.
#[derive(Clone, Debug)]
pub struct New {
    pub kind: Kind,
    pub who: Who,
    pub before: State,
    pub after: State,
    pub shared: bool,
    pub name: Option<String>,
    pub undoes: Option<u64>,
}

impl New {
    pub fn of(kind: Kind, before: State, after: State) -> New {
        New {
            kind,
            who: Who::default(),
            before,
            after,
            shared: false,
            name: None,
            undoes: None,
        }
    }
}

/// The commits on `after` that `before` does not have, newest first.
fn new_commits(dir: &Path, before: &State, after: &State) -> Vec<String> {
    let (Some(old), Some(new)) = (&before.head, &after.head) else {
        return Vec::new();
    };
    if old == new {
        return Vec::new();
    }
    let max = format!("--max-count={MAX_COMMITS}");
    git(dir, &["rev-list", &max, &format!("{old}..{new}")])
        .map(|out| out.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn files_changed(dir: &Path, before: &State, after: &State) -> u32 {
    let (Some(old), Some(new)) = (&before.checkpoint, &after.checkpoint) else {
        return 0;
    };
    if old == new {
        return 0;
    }
    git(dir, &["diff", "--name-only", "--no-renames", old, new]).map_or(0, |out| {
        out.lines().filter(|l| !l.is_empty()).count() as u32
    })
}

/// Adds an entry to the history of the environment at `dir`, and notes who
/// wrote the lines of the commits it brought.
pub fn append(dir: &Path, new: New) -> Option<Entry> {
    let entry = write(dir, new)?;
    super::authorship::record(dir, &entry);
    Some(entry)
}

fn write(dir: &Path, new: New) -> Option<Entry> {
    let path = file(dir)?;
    let commits = new_commits(dir, &new.before, &new.after);
    let files = files_changed(dir, &new.before, &new.after);
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(path.parent()?).ok()?;
    // The window and an `arakun vcs` in an agent's shell both write here.
    let _lock = FileLock::take(&path.with_extension("lock"));
    let n = read_tail(&path).last().map_or(1, |e| e.n + 1);
    let entry = Entry {
        n,
        at: crate::model::unix_now(),
        kind: new.kind,
        who: new.who,
        before: new.before,
        after: new.after,
        commits,
        files,
        shared: new.shared,
        name: new.name,
        undoes: new.undoes,
    };
    let mut line = serde_json::to_vec(&entry).ok()?;
    line.push(b'\n');
    let mut f = std::fs::File::options()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    // A crash may have left half a line: start on a fresh one.
    if f.metadata().is_ok_and(|m| m.len() > 0) && !ends_with_newline(&path) {
        line.insert(0, b'\n');
    }
    // One write, so a reader never sees half of this entry.
    f.write_all(&line).ok()?;
    Some(entry)
}

/// A lock file beside the history, held while one process reads the last
/// number and writes the next entry.
struct FileLock(PathBuf);

impl FileLock {
    /// How long to wait for another writer, and when its lock counts as left
    /// behind by a process that died.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(2);
    const STALE: std::time::Duration = std::time::Duration::from_secs(10);

    fn take(path: &Path) -> FileLock {
        let start = std::time::Instant::now();
        loop {
            let made = std::fs::File::options()
                .write(true)
                .create_new(true)
                .open(path);
            let stale = || {
                std::fs::metadata(path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > Self::STALE)
            };
            // Past the wait the entry is written anyway: a number used twice
            // is better than a turn that is not recorded.
            if made.is_ok() || start.elapsed() > Self::WAIT || stale() {
                return FileLock(path.to_path_buf());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn ends_with_newline(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return true;
    };
    let mut last = [0u8];
    f.seek(SeekFrom::End(-1)).is_ok() && f.read_exact(&mut last).is_ok() && last[0] == b'\n'
}

/// Records what happened since the last entry with no turn open, when `now`
/// differs from where that entry left the environment: `git` when HEAD or the
/// branch moved, else `edit`. The first checkpoint of an environment records
/// nothing: there is no "before" to compare with.
pub fn record_outside(dir: &Path, now: &Checkpoint) -> Option<Entry> {
    let after = State::of(now);
    let before = match read(dir, 1).into_iter().next() {
        Some(last) => last.after,
        None => baseline(dir, now)?,
    };
    if before == after {
        return None;
    }
    let kind = if after.moved_from(&before) {
        Kind::Git
    } else {
        Kind::Edit
    };
    append(dir, New::of(kind, before, after))
}

/// Where the environment stood before its history began: the checkpoint
/// before `now`, when it has one.
fn baseline(dir: &Path, now: &Checkpoint) -> Option<State> {
    let all = checkpoint::list(dir);
    let earlier = all.iter().rev().find(|c| c.n < now.n)?;
    let head = git(
        dir,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("{}^", earlier.commit),
        ],
    );
    Some(State {
        head,
        branch: now.branch.clone(),
        checkpoint: Some(earlier.commit.clone()),
    })
}

/// Records a turn that changed files, HEAD or the branch. A turn that left
/// all three as they were is not history.
pub fn record_turn(
    dir: &Path,
    start: &Checkpoint,
    end: &Checkpoint,
    who: Who,
    shared: bool,
) -> Option<Entry> {
    let (before, after) = (State::of(start), State::of(end));
    if before == after {
        return None;
    }
    append(
        dir,
        New {
            who,
            shared,
            ..New::of(Kind::Turn, before, after)
        },
    )
}

/// Takes a checkpoint now and records what changed with no turn open, so a
/// reader of the history sees a commit a person just made. Not while a turn
/// is open in the environment: its end records that.
pub fn catch_up(dir: &Path) -> Option<Entry> {
    let top = checkpoint::top_of(dir)?;
    if turns_open(&top) > 0 {
        return None;
    }
    let now = checkpoint::take(
        dir,
        &checkpoint::Meta {
            kind: checkpoint::Kind::Seen,
            session: None,
            turn: None,
            name: None,
        },
    )?;
    record_outside(dir, &now)
}

/// The environments that have a history, or notes of open turns, in the
/// repository at `repo`.
pub fn environments(repo: &Path) -> Vec<String> {
    let Some(folder) = folder(repo) else {
        return Vec::new();
    };
    let names = |dir: &Path| -> Vec<String> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect()
    };
    let mut all: Vec<String> = names(&folder)
        .iter()
        .filter_map(|n| n.strip_suffix(".jsonl"))
        .map(str::to_string)
        .collect();
    all.extend(names(&folder.with_file_name("turns")));
    all.sort();
    all.dedup();
    all
}

/// Deletes the history of an environment that is being removed.
pub fn forget(repo: &Path, environment: &str) {
    if let Some(folder) = folder(repo) {
        let _ = std::fs::remove_file(folder.join(format!("{environment}.jsonl")));
        if let Some(arakun) = folder.parent() {
            let _ = std::fs::remove_dir_all(arakun.join("turns").join(environment));
        }
    }
}

// ---------------------------------------------------------------------------
// Turns that are open

struct Open {
    id: u64,
    shared: bool,
}

/// The turns open in each checkout in this process, by its top folder.
static OPEN: Mutex<Option<HashMap<PathBuf, Vec<Open>>>> = Mutex::new(None);

/// A turn that is open in a checkout. Dropping it closes the turn.
#[derive(Debug)]
pub struct OpenTurn {
    top: PathBuf,
    id: u64,
    /// The file that tells other processes, such as an `arakun vcs` in an
    /// agent's shell, that the turn is open.
    marker: Option<PathBuf>,
}

/// The folder with one file per open turn of the environment at `top`, named
/// `<process id>-<number>`. Its lines are the turn's session, then the commit
/// of its start checkpoint, the commit HEAD was at and the branch.
fn markers(top: &Path) -> Option<PathBuf> {
    let environment = checkpoint::environment_of(top)?;
    Some(folder(top)?.parent()?.join("turns").join(environment))
}

/// How many turns are open in the environment at `top`, in any process,
/// leaving out those of the session `me`. A turn whose process is gone does
/// not count.
pub fn open_except(top: &Path, me: Option<&str>) -> usize {
    let Some(dir) = markers(top) else {
        return 0;
    };
    let Ok(files) = std::fs::read_dir(dir) else {
        return 0;
    };
    files
        .flatten()
        .filter(|f| {
            let name = f.file_name();
            let pid = name
                .to_str()
                .and_then(|n| n.split_once('-'))
                .and_then(|(pid, _)| pid.parse::<u32>().ok());
            if !pid.is_some_and(crate::platform::process_alive) {
                // Left by a process that died.
                let _ = std::fs::remove_file(f.path());
                return false;
            }
            let marker = std::fs::read_to_string(f.path()).unwrap_or_default();
            me.is_none_or(|me| marker.lines().next() != Some(me))
        })
        .count()
}

pub fn turns_open(top: &Path) -> usize {
    open_except(top, None)
}

/// Where the open turn of session `me` started in the environment at `top`.
pub fn own_start(top: &Path, me: &str) -> Option<State> {
    let files = std::fs::read_dir(markers(top)?).ok()?;
    files.flatten().find_map(|f| {
        let marker = std::fs::read_to_string(f.path()).ok()?;
        let mut lines = marker.lines();
        if lines.next() != Some(me) {
            return None;
        }
        let mut field = || lines.next().filter(|l| !l.is_empty()).map(str::to_string);
        let checkpoint = field()?;
        Some(State {
            checkpoint: Some(checkpoint),
            head: field(),
            branch: field(),
        })
    })
}

/// Notes that a turn of `session` opened in the checkout whose top folder is
/// `top`, at the checkpoint `start`. Every turn open there at the same time,
/// this one too, is from then on shared.
pub fn open_turn(top: &Path, session: Option<&str>, start: Option<&Checkpoint>) -> OpenTurn {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let marker = markers(top).and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        let file = dir.join(format!("{}-{id}", std::process::id()));
        let at = start.map(State::of).unwrap_or_default();
        let text = [
            session.unwrap_or_default(),
            at.checkpoint.as_deref().unwrap_or_default(),
            at.head.as_deref().unwrap_or_default(),
            at.branch.as_deref().unwrap_or_default(),
        ]
        .join("\n");
        std::fs::write(&file, text).ok()?;
        Some(file)
    });
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    let turns = open
        .get_or_insert_with(HashMap::new)
        .entry(top.to_path_buf())
        .or_default();
    let shared = !turns.is_empty();
    for turn in turns.iter_mut() {
        turn.shared = true;
    }
    turns.push(Open { id, shared });
    OpenTurn {
        top: top.to_path_buf(),
        id,
        marker,
    }
}

impl OpenTurn {
    /// Whether another turn was open in the checkout during this one.
    pub fn shared(&self) -> bool {
        let open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        open.as_ref()
            .and_then(|m| m.get(&self.top))
            .and_then(|turns| turns.iter().find(|t| t.id == self.id))
            .is_some_and(|t| t.shared)
    }
}

impl Drop for OpenTurn {
    fn drop(&mut self) {
        if let Some(marker) = &self.marker {
            let _ = std::fs::remove_file(marker);
        }
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = open.as_mut()
            && let Some(turns) = map.get_mut(&self.top)
        {
            turns.retain(|t| t.id != self.id);
            if turns.is_empty() {
                map.remove(&self.top);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::tests::Repo;
    use crate::vcs::checkpoint::{Kind as Cp, Meta, take};

    fn turn(kind: Cp) -> Meta {
        Meta::turn(kind, Some("s1".into()), 1)
    }

    fn who() -> Who {
        Who {
            session: Some("s1".into()),
            turn: Some(1),
            agent: Some("claude".into()),
            model: Some("m".into()),
        }
    }

    #[test]
    fn a_turn_that_commits_is_one_entry_with_its_commit() {
        let repo = Repo::new("h-turn");
        let start = take(&repo.0, &turn(Cp::TurnStart)).unwrap();
        repo.write("kept.txt", "a\nB\n");
        repo.write("new.txt", "n\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "work"]);
        repo.write("loose.txt", "l\n");
        let end = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        let entry = record_turn(&repo.0, &start, &end, who(), false).unwrap();
        assert_eq!((entry.n, entry.kind, entry.files), (1, Kind::Turn, 3));
        assert_eq!(entry.commits, [repo.git(&["rev-parse", "HEAD"])]);
        assert_eq!(entry.before.head, start.head);
        assert_eq!(entry.after.branch.as_deref(), Some("main"));
        assert_eq!(entry.who.agent.as_deref(), Some("claude"));
        // A turn that changed nothing is not history.
        let again = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        assert!(record_turn(&repo.0, &end, &again, who(), false).is_none());
        assert_eq!(read(&repo.0, 10), std::slice::from_ref(&entry));
        assert_eq!(super::entry(&repo.0, 1), Some(entry));
    }

    #[test]
    fn the_environments_with_a_history_are_listed_until_it_is_forgotten() {
        let repo = Repo::new("h-environments");
        assert!(environments(&repo.0).is_empty());
        let lilac = repo.worktree("lilac");
        let start = take(&lilac, &turn(Cp::TurnStart)).unwrap();
        std::fs::write(lilac.join("new.txt"), "n\n").unwrap();
        let end = take(&lilac, &turn(Cp::TurnEnd)).unwrap();
        record_turn(&lilac, &start, &end, who(), false).unwrap();
        // Only a turn was opened here, so there is no history file.
        let rose = repo.worktree("rose");
        let open = open_turn(&rose, Some("s1"), None);
        assert_eq!(environments(&repo.0), ["lilac", "rose"]);
        drop(open);
        forget(&repo.0, "lilac");
        forget(&repo.0, "rose");
        assert!(environments(&repo.0).is_empty());
    }

    #[test]
    fn a_reset_keeps_the_commit_it_left_behind() {
        let repo = Repo::new("h-reset");
        repo.write("kept.txt", "c\n");
        repo.git(&["commit", "-qam", "second"]);
        let second = repo.git(&["rev-parse", "HEAD"]);
        let start = take(&repo.0, &turn(Cp::TurnStart)).unwrap();
        repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
        let end = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        let entry = record_turn(&repo.0, &start, &end, who(), false).unwrap();
        assert_eq!(entry.before.head.as_deref(), Some(second.as_str()));
        assert!(entry.commits.is_empty());
        assert_eq!(entry.files, 1);
    }

    #[test]
    fn what_happens_between_turns_is_git_or_edit() {
        let repo = Repo::new("h-outside");
        let first = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        // Nothing to compare the first checkpoint with.
        assert!(record_outside(&repo.0, &first).is_none());
        repo.write("kept.txt", "mine\n");
        let edited = catch_up(&repo.0).unwrap();
        assert_eq!((edited.kind, edited.files), (Kind::Edit, 1));
        assert_eq!(
            edited.before.checkpoint.as_deref(),
            Some(first.commit.as_str())
        );
        repo.git(&["commit", "-qam", "mine"]);
        let committed = catch_up(&repo.0).unwrap();
        assert_eq!(committed.kind, Kind::Git);
        assert_eq!(committed.commits.len(), 1);
        // Same files, so none changed; only HEAD moved.
        assert_eq!(committed.files, 0);
        repo.git(&["switch", "-qc", "other"]);
        let switched = catch_up(&repo.0).unwrap();
        assert_eq!(switched.kind, Kind::Git);
        assert_eq!(switched.after.branch.as_deref(), Some("other"));
        assert!(catch_up(&repo.0).is_none());
        let kinds: Vec<_> = read(&repo.0, 2).iter().map(|e| (e.n, e.kind)).collect();
        assert_eq!(kinds, [(3, Kind::Git), (2, Kind::Git)]);
    }

    #[test]
    fn turns_open_together_are_shared_and_hold_back_catch_up() {
        let repo = Repo::new("h-shared");
        take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        let top = checkpoint::top_of(&repo.0).unwrap();
        let one = open_turn(&top, Some("s1"), None);
        assert!(!one.shared());
        // Its own session is not in its way; any other is.
        assert_eq!(open_except(&top, Some("s1")), 0);
        assert_eq!(open_except(&top, Some("s2")), 1);
        repo.write("kept.txt", "x\n");
        assert!(catch_up(&repo.0).is_none());
        let two = open_turn(&top, None, None);
        assert!(one.shared() && two.shared());
        drop(two);
        // It stays shared: the other's changes are in its stretch.
        assert!(one.shared());
        drop(one);
        assert!(!open_turn(&top, None, None).shared());
        assert_eq!(catch_up(&repo.0).unwrap().kind, Kind::Edit);
    }

    #[test]
    fn a_torn_line_is_skipped_and_each_environment_has_its_file() {
        let repo = Repo::new("h-torn");
        let other = repo.worktree("lilac");
        let a = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        repo.write("kept.txt", "1\n");
        let b = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        record_turn(&repo.0, &a, &b, who(), true).unwrap();
        let path = file(&repo.0).unwrap();
        assert!(path.ends_with("arakun/history/main.jsonl"));
        // One folder for every environment; the worktree may spell it through a link.
        let folder = |p: &Path| p.parent().unwrap().canonicalize().unwrap();
        assert_eq!(folder(&file(&other).unwrap()), folder(&path));
        assert!(file(&other).unwrap().ends_with("lilac.jsonl"));
        std::fs::File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{\"n\": 2, \"at\"")
            .unwrap();
        repo.write("kept.txt", "2\n");
        let c = take(&repo.0, &turn(Cp::TurnEnd)).unwrap();
        let next = record_turn(&repo.0, &b, &c, who(), false).unwrap();
        assert_eq!(next.n, 2);
        let all = read(&repo.0, 10);
        assert_eq!(all.len(), 2);
        assert!(all[1].shared && !all[0].shared);
        assert!(read(&other, 10).is_empty());
        forget(&repo.0, "main");
        assert!(read(&repo.0, 10).is_empty());
    }
}
