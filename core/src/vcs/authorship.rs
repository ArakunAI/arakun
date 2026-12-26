//! Authorship: which session wrote each line a commit added, worked out from
//! the checkpoints and the history, with no hook in any agent.
//!
//! When a commit appears on the branch, git blames its files over the chain
//! of checkpoints taken before it. A line that first shows in the checkpoint
//! at a turn's end is that session's; one that first shows between turns is
//! the person's; one that was there before the chain began is not recorded.
//! The result is a note on the commit ([`super::note`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::checkpoint;
use super::history::{self, Entry, Kind};
use super::note::{self, Author, Note};

/// The most checkpoints one commit is blamed over.
const MAX_CHAIN: usize = 64;
/// A commit that adds lines to more files gets no note: one blame per file.
const MAX_FILES: usize = 200;
/// The most replaced commits whose notes are looked at for one new commit.
const MAX_REPLACED: usize = 30;
/// How far back the list of what HEAD did is read.
const REFLOG: &str = "-n400";

fn run(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    crate::platform::output_within(&mut cmd, input, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    run(dir, args, None).map(|out| String::from_utf8_lossy(&out).to_string())
}

/// Who wrote what came between two points of an environment's history.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wrote {
    Session {
        session: String,
        turn: Option<u32>,
        agent: String,
        model: String,
    },
    Person,
    /// Two turns at once, a restore, or nothing recorded.
    Unknown,
}

fn wrote(entry: &Entry) -> Wrote {
    match (entry.kind, &entry.who.session) {
        (Kind::Turn, Some(session)) if !entry.shared => Wrote::Session {
            session: session.clone(),
            turn: entry.who.turn,
            agent: entry.who.agent.clone().unwrap_or_else(|| "arakun".into()),
            model: entry.who.model.clone().unwrap_or_default(),
        },
        (Kind::Git | Kind::Edit, _) => Wrote::Person,
        _ => Wrote::Unknown,
    }
}

/// One hunk of a diff without context lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hunk {
    old_len: u32,
    new_start: u32,
    new_len: u32,
}

fn span(text: &str) -> Option<(u32, u32)> {
    let (start, len) = text.split_once(',').unwrap_or((text, "1"));
    Some((start.parse().ok()?, len.parse().ok()?))
}

/// The hunks of a `git diff -U0`, by the new path of each file. A file whose
/// name git had to quote is left out.
fn hunks(diff: &str) -> Vec<(String, Vec<Hunk>)> {
    let mut out: Vec<(String, Vec<Hunk>)> = Vec::new();
    let mut open = false;
    // Lines of the hunk still to come: a line of code can look like a header.
    let mut body = 0u32;
    for line in diff.lines() {
        if body > 0 {
            if line.starts_with(['+', '-']) {
                body -= 1;
            }
            continue;
        }
        if let Some(path) = line.strip_prefix("+++ ") {
            let path = path.trim_end_matches('\t');
            open = match path.strip_prefix("b/") {
                Some(path) => {
                    out.push((path.to_string(), Vec::new()));
                    true
                }
                None => false,
            };
        } else if line.starts_with("diff --git ") {
            open = false;
        } else if let Some(rest) = line.strip_prefix("@@ -") {
            let mut parts = rest.split(' ');
            let (Some(old), Some(new)) = (
                parts.next().and_then(span),
                parts
                    .next()
                    .and_then(|p| p.strip_prefix('+'))
                    .and_then(span),
            ) else {
                continue;
            };
            body = old.1 + new.1;
            if open && let Some((_, list)) = out.last_mut() {
                list.push(Hunk {
                    old_len: old.1,
                    new_start: new.0,
                    new_len: new.1,
                });
            }
        }
    }
    out
}

fn added(hunks: &[Hunk]) -> Vec<u32> {
    hunks
        .iter()
        .flat_map(|h| h.new_start..h.new_start + h.new_len)
        .collect()
}

/// The line of the old file that line `line` of the new file is, when the
/// diff left it as it was.
fn old_line(hunks: &[Hunk], line: u32) -> Option<u32> {
    let mut shift = 0i64;
    for h in hunks {
        // A hunk that only deletes names the line before it.
        let first = if h.new_len > 0 {
            h.new_start
        } else {
            h.new_start + 1
        };
        if line < first {
            break;
        }
        if line < h.new_start + h.new_len {
            return None;
        }
        shift += i64::from(h.new_len) - i64::from(h.old_len);
    }
    u32::try_from(i64::from(line) - shift).ok()
}

const DIFF: [&str; 7] = [
    "-c",
    "core.quotePath=false",
    "diff",
    "-U0",
    "--no-renames",
    "--no-ext-diff",
    "--no-textconv",
];

/// What HEAD did here, newest first: the commit it came to, what git called
/// the step, and when.
fn reflog(dir: &Path) -> Vec<(String, String, u64)> {
    let format = "--format=%H%x1f%gs%x1f%gd";
    git(dir, &["log", "-g", REFLOG, "--date=unix", format, "HEAD"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut fields = l.split('\x1f');
            let (sha, step, at) = (fields.next()?, fields.next()?, fields.next()?);
            let at = at.split_once("@{")?.1.trim_end_matches('}').parse().ok()?;
            Some((sha.to_string(), step.to_string(), at))
        })
        .collect()
}

/// How a commit came to be in this environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Made {
    /// `git commit` here: what the checkpoints do not have is the committer's.
    Fresh,
    /// A rebase, cherry-pick or revert here: its lines come from other commits.
    Copied,
}

fn made(reflog: &[(String, String, u64)], commit: &str, since: u64) -> Option<Made> {
    reflog
        .iter()
        .filter(|(sha, _, at)| sha == commit && *at >= since)
        .find_map(|(_, step, _)| {
            let copied = ["cherry-pick", "revert", "am"]
                .iter()
                .any(|s| step.starts_with(s))
                || (step.contains("rebase")
                    && !step.contains("(start)")
                    && !step.contains("Fast-forward"));
            if step.starts_with("commit") {
                Some(Made::Fresh)
            } else if copied {
                Some(Made::Copied)
            } else {
                // A pull, a merge, a checkout: someone else's commit, or one
                // that was made at another time.
                None
            }
        })
}

/// The checkpoints `commit` is blamed over, oldest first, and who wrote what
/// each of them added. The oldest is where the chain begins: what it holds
/// was there before.
fn chain(dir: &Path, entry: &Entry, all: &[checkpoint::Listed]) -> Vec<(String, Wrote)> {
    let Some(end) = entry
        .before
        .checkpoint
        .as_ref()
        .and_then(|c| all.iter().position(|l| &l.commit == c))
    else {
        return Vec::new();
    };
    let from = (end + 1).saturating_sub(MAX_CHAIN);
    let window = &all[from..=end];
    // A checkpoint with the files of its commit has nothing uncommitted:
    // nothing older can have written a line of a later commit.
    let mut ask = String::new();
    for cp in window {
        ask.push_str(&format!("{0}^{{tree}}\n{0}^^{{tree}}\n", cp.commit));
    }
    let trees = run(dir, &["cat-file", "--batch-check"], Some(ask.as_bytes()))
        .map(|out| String::from_utf8_lossy(&out).to_string())
        .unwrap_or_default();
    let trees: Vec<&str> = trees
        .lines()
        .map(|l| l.split(' ').next().unwrap_or(""))
        .collect();
    let clean = |i: usize| {
        trees
            .get(i * 2)
            .zip(trees.get(i * 2 + 1))
            .is_some_and(|(a, b)| a == b)
    };
    let mut first = window.len() - 1;
    while first > 0 && !clean(first) {
        first -= 1;
    }
    let number: HashMap<&str, u64> = all.iter().map(|l| (l.commit.as_str(), l.n)).collect();
    let between = |e: &Entry| {
        let before = number.get(e.before.checkpoint.as_deref()?)?;
        let after = number.get(e.after.checkpoint.as_deref()?)?;
        Some((*before, *after))
    };
    let entries = history::read(dir, 400);
    window[first..]
        .iter()
        .enumerate()
        .map(|(i, cp)| {
            if i == 0 {
                return (cp.commit.clone(), Wrote::Unknown);
            }
            let within: Vec<&Entry> = entries
                .iter()
                .filter(|e| between(e).is_some_and(|(a, b)| a < cp.n && cp.n <= b))
                .collect();
            let turns: Vec<&&Entry> = within.iter().filter(|e| e.kind == Kind::Turn).collect();
            let who = match (within.as_slice(), turns.as_slice()) {
                ([one], _) => wrote(one),
                // A named checkpoint inside a turn.
                (_, [turn]) => wrote(turn),
                _ => Wrote::Unknown,
            };
            (cp.commit.clone(), who)
        })
        .collect()
}

/// For each line of `path` in `commit`, the commit of the chain that brought
/// it. `revs` is the file that tells git which commit follows which.
fn blame(dir: &Path, revs: &Path, commit: &str, path: &str) -> HashMap<u32, String> {
    let revs = revs.to_string_lossy();
    let out = git(
        dir,
        &["blame", "-S", &revs, "--porcelain", commit, "--", path],
    )
    .unwrap_or_default();
    porcelain(&out)
        .into_iter()
        .map(|l| (l.line, l.commit))
        .collect()
}

/// One line of `git blame --porcelain`.
struct Blamed {
    commit: String,
    /// The line's number in `commit`'s version of the file.
    was: u32,
    line: u32,
    /// The file's path in `commit`, with `--line-porcelain`.
    path: String,
    text: String,
}

fn porcelain(out: &str) -> Vec<Blamed> {
    let mut all = Vec::new();
    let mut head: Option<(String, u32, u32)> = None;
    let mut path = String::new();
    for line in out.lines() {
        if let Some(text) = line.strip_prefix('\t') {
            if let Some((commit, was, line)) = head.take() {
                all.push(Blamed {
                    commit,
                    was,
                    line,
                    path: std::mem::take(&mut path),
                    text: text.to_string(),
                });
            }
        } else if head.is_none() {
            let mut parts = line.split(' ');
            let (Some(sha), Some(was), Some(now)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if let (Ok(was), Ok(now)) = (was.parse(), now.parse()) {
                head = Some((sha.to_string(), was, now));
            }
        } else if let Some(name) = line.strip_prefix("filename ") {
            path = name.to_string();
        }
    }
    all
}

/// The person at this computer, as git names them: `Name <email>`.
fn person(dir: &Path) -> Option<String> {
    let ident = git(dir, &["var", "GIT_COMMITTER_IDENT"])?;
    let end = ident.rfind('>')?;
    Some(ident[..=end].to_string())
}

/// The notes of `commits`, for those that have one.
pub fn notes(dir: &Path, commits: &[String]) -> HashMap<String, Note> {
    let Some(list) = git(dir, &["notes", "--ref", note::REF, "list"]) else {
        return HashMap::new();
    };
    let wanted: HashSet<&str> = commits.iter().map(String::as_str).collect();
    let found: Vec<(&str, &str)> = list
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, commit)| wanted.contains(commit))
        .collect();
    if found.is_empty() {
        return HashMap::new();
    }
    let ask: String = found.iter().map(|(blob, _)| format!("{blob}\n")).collect();
    let Some(out) = run(dir, &["cat-file", "--batch"], Some(ask.as_bytes())) else {
        return HashMap::new();
    };
    let mut notes = HashMap::new();
    let mut rest = &out[..];
    for (_, commit) in found {
        let Some(nl) = rest.iter().position(|b| *b == b'\n') else {
            break;
        };
        let head = String::from_utf8_lossy(&rest[..nl]).to_string();
        rest = &rest[nl + 1..];
        let Some(size) = head
            .rsplit(' ')
            .next()
            .and_then(|s| s.parse::<usize>().ok())
        else {
            // "missing": no content follows.
            continue;
        };
        if rest.len() < size {
            break;
        }
        if let Some(note) = Note::parse(&String::from_utf8_lossy(&rest[..size])) {
            notes.insert(commit.to_string(), note);
        }
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    notes
}

/// Added lines nobody could be named for, by file.
type Unnamed = Vec<(String, Vec<u32>)>;

/// What is needed to work out the notes of one entry's commits.
struct Work<'a> {
    dir: &'a Path,
    entry: &'a Entry,
    all: Vec<checkpoint::Listed>,
    reflog: Vec<(String, String, u64)>,
    /// When the entry began: no commit of it is older.
    since: u64,
    person: Option<String>,
}

impl Work<'_> {
    /// The note of `commit` from the checkpoints, and the added lines nobody
    /// could be named for.
    fn by_checkpoints(&self, commit: &str, how: Made) -> Option<(Note, Unnamed)> {
        let last = match how {
            Made::Fresh => wrote(self.entry),
            Made::Copied => Wrote::Unknown,
        };
        let chain = chain(self.dir, self.entry, &self.all);
        self.named(commit, &chain, last)
    }

    /// [`Self::by_checkpoints`] over `chain`, where `last` wrote what the
    /// chain does not have.
    fn named(
        &self,
        commit: &str,
        chain: &[(String, Wrote)],
        last: Wrote,
    ) -> Option<(Note, Unnamed)> {
        let dir = self.dir;
        let parents = git(dir, &["rev-list", "--parents", "-n1", commit])?;
        let mut parents = parents.split_whitespace().skip(1);
        let parent = parents.next();
        if parents.next().is_some() {
            // A merge adds no lines of its own that a diff with one parent shows.
            return None;
        }
        let diff = git(
            dir,
            &[
                "-c",
                "core.quotePath=false",
                "show",
                "--format=",
                "-U0",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                commit,
            ],
        )?;
        let files: Vec<(String, Vec<u32>)> = hunks(&diff)
            .into_iter()
            .map(|(path, hunks)| (path, added(&hunks)))
            .filter(|(_, lines)| !lines.is_empty())
            .collect();
        if files.is_empty() || files.len() > MAX_FILES {
            return None;
        }
        let mut revs = String::new();
        let mut next = commit;
        for (cp, _) in chain.iter().rev() {
            revs.push_str(&format!("{next} {cp}\n"));
            next = cp;
        }
        match parent {
            Some(parent) => revs.push_str(&format!("{next} {parent}\n{parent}\n")),
            None => revs.push_str(&format!("{next}\n")),
        }
        let file = std::env::temp_dir().join(format!(
            "arakun-blame-{}-{}",
            std::process::id(),
            &commit[..commit.len().min(16)]
        ));
        std::fs::write(&file, revs).ok()?;
        let mut who: HashMap<&str, &Wrote> = chain.iter().map(|(c, w)| (c.as_str(), w)).collect();
        who.insert(commit, &last);
        let mut note = Note {
            base: parent.unwrap_or_default().to_string(),
            ..Note::default()
        };
        let mut unknown = Vec::new();
        for (path, lines) in &files {
            let from = blame(dir, &file, commit, path);
            // Keys in the order of their first line.
            let mut keys: Vec<(String, Vec<u32>)> = Vec::new();
            let mut nobody = Vec::new();
            for line in lines {
                let source = from.get(line).map(String::as_str).unwrap_or_default();
                let key = match who.get(source) {
                    Some(Wrote::Session {
                        session,
                        turn,
                        agent,
                        model,
                    }) => {
                        let key = note::session_key(agent, session);
                        note.sessions
                            .entry(key.clone())
                            .or_insert_with(|| note::Session {
                                agent_id: note::AgentId {
                                    tool: agent.clone(),
                                    id: session.clone(),
                                    model: model.clone(),
                                },
                                rest: BTreeMap::new(),
                            });
                        let trace = note::trace_key(&format!("{session}:{turn:?}:{source}"));
                        Some(format!("{key}::{trace}"))
                    }
                    Some(Wrote::Person) => self.person.as_ref().map(|ident| {
                        let key = note::human_key(ident);
                        note.humans.entry(key.clone()).or_insert(note::Human {
                            author: ident.clone(),
                        });
                        key
                    }),
                    _ => None,
                };
                match key {
                    Some(key) => match keys.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, list)) => list.push(*line),
                        None => keys.push((key, vec![*line])),
                    },
                    None => nobody.push(*line),
                }
            }
            for (key, lines) in keys {
                note.add(path, &key, &lines);
            }
            if !nobody.is_empty() {
                unknown.push((path.clone(), nobody));
            }
        }
        let _ = std::fs::remove_file(&file);
        Some((note, unknown))
    }

    /// The commits `commit` may have its lines from: those the entry took off
    /// the branch, and those HEAD was on that were written at the same time.
    fn replaced(&self, commit: &str) -> Vec<String> {
        let dir = self.dir;
        let mut out: Vec<String> = Vec::new();
        if let (Some(old), Some(new)) = (&self.entry.before.head, &self.entry.after.head)
            && old != new
        {
            let max = format!("--max-count={MAX_REPLACED}");
            let gone = git(dir, &["rev-list", &max, old, "--not", new]).unwrap_or_default();
            out.extend(gone.lines().map(str::to_string));
        }
        // A rebase or a cherry-pick keeps the time the commit was written.
        let seen: HashSet<&str> = self.reflog.iter().map(|(sha, _, _)| sha.as_str()).collect();
        let mut ask: String = seen.iter().map(|sha| format!("{sha}\n")).collect();
        ask.push_str(&format!("{commit}\n"));
        let times = run(
            dir,
            &["log", "--no-walk", "--format=%H %at", "--stdin"],
            Some(ask.as_bytes()),
        )
        .map(|out| String::from_utf8_lossy(&out).to_string())
        .unwrap_or_default();
        let times: Vec<(&str, &str)> = times.lines().filter_map(|l| l.split_once(' ')).collect();
        if let Some((_, written)) = times.iter().find(|(sha, _)| *sha == commit) {
            // Newest first, as the list of what HEAD did has them.
            for (sha, _, _) in &self.reflog {
                if times.iter().any(|(s, at)| s == sha && at == written) {
                    out.push(sha.clone());
                }
            }
        }
        let mut once = HashSet::new();
        out.retain(|sha| sha != commit && once.insert(sha.clone()));
        out.truncate(MAX_REPLACED);
        out
    }

    /// Names the writers of `unknown` lines of `commit` from the notes of the
    /// commits it replaced: a line the two have in common keeps its writer.
    fn carry(&self, commit: &str, note: &mut Note, unknown: &mut Unnamed) {
        let replaced = self.replaced(commit);
        if replaced.is_empty() {
            return;
        }
        let mut notes = notes(self.dir, &replaced);
        for old in &replaced {
            if unknown.is_empty() {
                return;
            }
            if !notes.contains_key(old) {
                // Made and replaced inside this entry: it never got a note.
                let Some(Made::Fresh) = made(&self.reflog, old, self.since) else {
                    continue;
                };
                match self.by_checkpoints(old, Made::Fresh) {
                    Some((found, _)) if !found.is_empty() => notes.insert(old.clone(), found),
                    _ => continue,
                };
            }
            let from = &notes[old];
            let mut args: Vec<&str> = DIFF.to_vec();
            args.extend([old.as_str(), commit, "--"]);
            args.extend(unknown.iter().map(|(path, _)| path.as_str()));
            let Some(diff) = git(self.dir, &args) else {
                continue;
            };
            let changed = hunks(&diff);
            for (path, lines) in unknown.iter_mut() {
                let hunks = changed
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, h)| h.as_slice())
                    .unwrap_or_default();
                let mut found: Vec<(String, Vec<u32>)> = Vec::new();
                lines.retain(|line| {
                    let key = old_line(hunks, *line).and_then(|was| from.key_at(path, was));
                    let Some(key) = key else {
                        return true;
                    };
                    match found.iter_mut().find(|(k, _)| k == key) {
                        Some((_, list)) => list.push(*line),
                        None => found.push((key.to_string(), vec![*line])),
                    }
                    false
                });
                for (key, lines) in found {
                    note.learn(&key, from);
                    note.add(path, &key, &lines);
                }
            }
            unknown.retain(|(_, lines)| !lines.is_empty());
        }
    }
}

/// Whether `git-ai` writes the notes of this repository. Two writers of one
/// note per commit would overwrite each other, so Arakun only reads then.
fn git_ai_writes(dir: &Path) -> bool {
    git_ai_folder(dir) && crate::agent::launch::which("git-ai").is_some()
}

/// Whether `git-ai` keeps its files in the repository `dir` is in.
fn git_ai_folder(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--git-common-dir"])
        .is_some_and(|common| dir.join(common.trim()).join("ai").is_dir())
}

/// Writes the notes of the commits `entry` brought to the branch, for those
/// that were made in this environment while the entry lasted. Says how many
/// notes it wrote.
pub fn record(dir: &Path, entry: &Entry) -> usize {
    if entry.commits.is_empty() || git_ai_writes(dir) {
        return 0;
    }
    let all = checkpoint::list(dir);
    let Some(since) = entry
        .before
        .checkpoint
        .as_ref()
        .and_then(|c| all.iter().find(|l| &l.commit == c))
        .map(|l| l.at)
    else {
        return 0;
    };
    let work = Work {
        dir,
        entry,
        reflog: reflog(dir),
        all,
        since,
        person: person(dir),
    };
    let had = notes(dir, &entry.commits);
    let mut wrote = 0;
    // Oldest first: a later commit may take lines from an earlier one's note.
    for commit in entry.commits.iter().rev() {
        let Some(how) = made(&work.reflog, commit, since) else {
            continue;
        };
        let Some((mut note, mut unknown)) = work.by_checkpoints(commit, how) else {
            continue;
        };
        if !unknown.is_empty() {
            work.carry(commit, &mut note, &mut unknown);
        }
        let text = note.text();
        let done = if !note.is_empty() {
            run(
                dir,
                &["notes", "--ref", note::REF, "add", "-f", "-F", "-", commit],
                Some(text.as_bytes()),
            )
            .is_some()
        } else if had.contains_key(commit) {
            // Git copied the note of the commit this one replaced, and none
            // of its lines could be found again.
            let _ = git(dir, &["notes", "--ref", note::REF, "remove", commit]);
            false
        } else {
            false
        };
        wrote += usize::from(done);
    }
    wrote
}

/// Who wrote the lines of the environment at `dir` that are not committed
/// yet, as a note on its files as they are now: the same blame over the
/// checkpoints, with the newest checkpoint in the place of the commit.
pub fn uncommitted(dir: &Path) -> Option<Note> {
    if !crate::settings::checkpoints() {
        return None;
    }
    let seen = checkpoint::Meta {
        kind: checkpoint::Kind::Seen,
        session: None,
        turn: None,
        name: None,
    };
    let now = checkpoint::take(dir, &seen)?;
    // An entry that starts at the files as they are: its chain ends there.
    let state = history::State::of(&now);
    let entry = Entry {
        n: 0,
        at: 0,
        kind: Kind::Edit,
        who: history::Who::default(),
        before: state.clone(),
        after: state,
        commits: Vec::new(),
        files: 0,
        shared: false,
        name: None,
        undoes: None,
    };
    let work = Work {
        dir,
        entry: &entry,
        all: checkpoint::list(dir),
        reflog: Vec::new(),
        since: 0,
        person: person(dir),
    };
    let chain = chain(dir, &entry, &work.all);
    let ((newest, last), before) = chain.split_last()?;
    let (note, _) = work.named(newest, before, last.clone())?;
    Some(note)
}

/// Who wrote a line, as `arakun vcs blame` says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Writer {
    Agent(note::AgentId),
    Person(String),
    /// Committed, and no note names a writer.
    NotRecorded,
    NotCommitted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub n: u32,
    #[serde(default)]
    pub commit: Option<String>,
    pub writer: Writer,
    /// Left out where the reader has the file's lines already.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

/// The lines of the file at `path` (from `dir`) as they are now, each with
/// who wrote it.
pub fn blame_file(dir: &Path, path: &str) -> Option<Vec<Line>> {
    let out = git(dir, &["blame", "--line-porcelain", "--", path])?;
    let lines = porcelain(&out);
    let mut commits: Vec<String> = lines.iter().map(|l| l.commit.clone()).collect();
    commits.sort();
    commits.dedup();
    let notes = notes(dir, &commits);
    let fresh = lines
        .iter()
        .any(|l| l.commit.bytes().all(|b| b == b'0'))
        .then(|| uncommitted(dir))
        .flatten();
    let named = |note: &Note, path: &str, line: u32| match note
        .key_at(path, line)
        .and_then(|key| note.author(key))
    {
        Some(Author::Agent(agent)) => Some(Writer::Agent(agent)),
        Some(Author::Person(who)) => Some(Writer::Person(who)),
        None => None,
    };
    // Blame names an uncommitted file by the path it was asked for.
    let top_path = git(dir, &["ls-files", "--full-name", "--", path])
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| path.to_string());
    Some(
        lines
            .into_iter()
            .map(|l| {
                let committed = l.commit.bytes().any(|b| b != b'0');
                let writer = if !committed {
                    fresh
                        .as_ref()
                        .and_then(|note| named(note, &top_path, l.line))
                        .unwrap_or(Writer::NotCommitted)
                } else {
                    let author = notes.get(&l.commit).and_then(|note| {
                        note.key_at(&l.path, l.was).and_then(|key| note.author(key))
                    });
                    match author {
                        Some(Author::Agent(agent)) => Writer::Agent(agent),
                        Some(Author::Person(who)) => Writer::Person(who),
                        None => Writer::NotRecorded,
                    }
                };
                Line {
                    n: l.line,
                    commit: committed.then_some(l.commit),
                    writer,
                    text: l.text,
                }
            })
            .collect(),
    )
}

/// How many of the lines some commits added each writer wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub commits: usize,
    pub added: u64,
    /// By agent and model, most lines first.
    pub agents: Vec<(String, String, u64)>,
    pub person: u64,
    pub not_recorded: u64,
}

/// The stats of the commits `range` names (what `git rev-list` takes), merges
/// left out, the newest 1000 at most.
pub fn stats(dir: &Path, range: &[String]) -> Option<Stats> {
    let mut args = vec![
        "log",
        "--no-merges",
        "--max-count=1000",
        "--no-renames",
        "--numstat",
        "--format=%x1e%H",
    ];
    args.extend(range.iter().map(String::as_str));
    args.push("--");
    let out = git(dir, &args)?;
    let mut added: Vec<(String, u64)> = Vec::new();
    for record in out.split('\x1e').filter(|r| !r.trim().is_empty()) {
        let mut lines = record.lines();
        let commit = lines.next()?.trim().to_string();
        // A binary file has "-" for its lines.
        let n = lines
            .filter_map(|l| l.split('\t').next()?.parse::<u64>().ok())
            .sum();
        added.push((commit, n));
    }
    let commits: Vec<String> = added.iter().map(|(c, _)| c.clone()).collect();
    let notes = notes(dir, &commits);
    let mut stats = Stats {
        commits: commits.len(),
        ..Stats::default()
    };
    let mut agents: BTreeMap<(String, String), u64> = BTreeMap::new();
    for (commit, n) in added {
        stats.added += n;
        let mut named = 0u64;
        if let Some(note) = notes.get(&commit) {
            for (key, count) in note.counts() {
                let count = u64::from(count);
                match note.author(key) {
                    Some(Author::Agent(agent)) => {
                        *agents.entry((agent.tool, agent.model)).or_insert(0) += count;
                    }
                    Some(Author::Person(_)) => stats.person += count,
                    None => continue,
                }
                named += count;
            }
        }
        stats.not_recorded += n.saturating_sub(named);
    }
    stats.agents = agents
        .into_iter()
        .map(|((tool, model), n)| (tool, model, n))
        .collect();
    stats.agents.sort_by_key(|a| std::cmp::Reverse(a.2));
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::tests::Repo;
    use crate::vcs::checkpoint::{Kind as Cp, Meta, take};
    use crate::vcs::history::{Who, catch_up, record_turn};

    /// A turn of `session` that runs `work` between its two checkpoints.
    fn turn_of(repo: &Repo, session: &str, shared: bool, work: impl FnOnce()) {
        let start = take(&repo.0, &Meta::turn(Cp::TurnStart, Some(session.into()), 1)).unwrap();
        work();
        let end = take(&repo.0, &Meta::turn(Cp::TurnEnd, Some(session.into()), 1)).unwrap();
        let who = Who {
            session: Some(session.into()),
            turn: Some(1),
            agent: Some("claude".into()),
            model: Some("fable".into()),
        };
        record_turn(&repo.0, &start, &end, who, shared);
    }

    fn turn(repo: &Repo, session: &str, work: impl FnOnce()) {
        turn_of(repo, session, false, work);
    }

    fn append(repo: &Repo, path: &str, text: &str) {
        let mut all = std::fs::read_to_string(repo.0.join(path)).unwrap_or_default();
        all.push_str(text);
        repo.write(path, &all);
    }

    fn commit(repo: &Repo, message: &str) {
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", message]);
    }

    /// Who wrote each line of `path`: a session's id, `person`, `-` for not
    /// recorded and `new` for not committed.
    fn writers(repo: &Repo, path: &str) -> Vec<String> {
        blame_file(&repo.0, path)
            .unwrap()
            .into_iter()
            .map(|l| match l.writer {
                Writer::Agent(agent) => agent.id,
                Writer::Person(_) => "person".into(),
                Writer::NotRecorded => "-".into(),
                Writer::NotCommitted => "new".into(),
            })
            .collect()
    }

    fn note_of(repo: &Repo, rev: &str) -> Option<Note> {
        let commit = repo.git(&["rev-parse", rev]);
        notes(&repo.0, std::slice::from_ref(&commit)).remove(&commit)
    }

    #[test]
    fn hunks_of_a_diff_and_the_lines_they_leave() {
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -2 +2,3 @@ fn x\n-old\n\
                    +new\n+++ b/trap\n+@@ -1 +1 @@\n@@ -9,2 +10,0 @@\n-gone\n-gone\n\
                    diff --git a/my file b/my file\n--- /dev/null\n+++ b/my file\t\n@@ -0,0 +1 @@\n+x\n\
                    diff --git a/d b/d\n--- a/d\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
        let all = hunks(diff);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, "a.rs");
        assert_eq!(added(&all[0].1), [2, 3, 4]);
        assert_eq!(all[1].0, "my file");
        assert_eq!(added(&all[1].1), [1]);
        let h = &all[0].1;
        assert_eq!(old_line(h, 1), Some(1));
        assert_eq!(old_line(h, 3), None);
        assert_eq!(old_line(h, 5), Some(3));
        assert_eq!(old_line(h, 10), Some(8));
        // After the two deleted lines.
        assert_eq!(old_line(h, 11), Some(11));
    }

    #[test]
    fn an_agent_a_person_and_a_second_agent_in_one_file() {
        let repo = Repo::new("author-three");
        turn(&repo, "s1", || repo.write("f.txt", "a1\na2\n"));
        append(&repo, "f.txt", "p1\n");
        catch_up(&repo.0);
        turn(&repo, "s2", || {
            append(&repo, "f.txt", "b1\n");
            commit(&repo, "three writers");
        });
        assert_eq!(writers(&repo, "f.txt"), ["s1", "s1", "person", "s2"]);
        let note = note_of(&repo, "HEAD").unwrap();
        assert_eq!(note.base, repo.git(&["rev-parse", "HEAD^"]));
        let agent = &note.sessions[&note::session_key("claude", "s1")].agent_id;
        assert_eq!((agent.id.as_str(), agent.model.as_str()), ("s1", "fable"));
        assert_eq!(note.humans.values().next().unwrap().author, "t <t@t>");
        // `git notes` shows it as the format has it.
        let text = repo.git(&["notes", "--ref=ai", "show", "HEAD"]);
        assert!(text.starts_with("f.txt\n  s_"), "{text}");
        assert!(text.contains("\"schema_version\": \"authorship/3.0.0\""));

        let stats = stats(&repo.0, &["-1".into(), "HEAD".into()]).unwrap();
        assert_eq!((stats.commits, stats.added), (1, 4));
        assert_eq!(stats.agents, [("claude".into(), "fable".into(), 3)]);
        assert_eq!((stats.person, stats.not_recorded), (1, 0));
        // The first commit was made before Arakun looked.
        let all = super::stats(&repo.0, &["HEAD".into()]).unwrap();
        assert_eq!((all.commits, all.not_recorded), (2, 3));
    }

    #[test]
    fn a_commit_of_half_the_changes_and_a_persons_commit_of_the_rest() {
        let repo = Repo::new("author-half");
        turn(&repo, "s1", || {
            repo.write("f.txt", "f1\n");
            repo.write("g.txt", "g1\ng2\n");
            repo.git(&["add", "f.txt"]);
            repo.git(&["commit", "-qm", "only f"]);
        });
        assert_eq!(writers(&repo, "f.txt"), ["s1"]);
        assert_eq!(note_of(&repo, "HEAD").unwrap().files.len(), 1);
        // The person commits what the agent left, with a line of their own.
        append(&repo, "g.txt", "mine\n");
        commit(&repo, "the rest");
        catch_up(&repo.0);
        assert_eq!(writers(&repo, "g.txt"), ["s1", "s1", "person"]);
    }

    #[test]
    fn lines_that_were_there_before_arakun_looked_are_not_recorded() {
        let repo = Repo::new("author-before");
        repo.write("f.txt", "old\n");
        turn(&repo, "s1", || {
            append(&repo, "f.txt", "s1\n");
            commit(&repo, "both");
        });
        assert_eq!(writers(&repo, "f.txt"), ["-", "s1"]);
        append(&repo, "f.txt", "later\n");
        assert_eq!(writers(&repo, "f.txt"), ["-", "s1", "new"]);
    }

    #[test]
    fn lines_not_committed_yet_have_their_writers_too() {
        let repo = Repo::new("author-fresh");
        repo.write("f.txt", "base\n");
        commit(&repo, "base");
        turn(&repo, "s1", || append(&repo, "f.txt", "agent one\n"));
        append(&repo, "f.txt", "person\n");
        catch_up(&repo.0);
        turn(&repo, "s2", || append(&repo, "f.txt", "agent two\n"));
        assert_eq!(writers(&repo, "f.txt"), ["-", "s1", "person", "s2"]);
        // A line typed after the last checkpoint has no writer yet.
        append(&repo, "f.txt", "just now\n");
        assert_eq!(writers(&repo, "f.txt")[4], "new");
        // Nothing was noted on a commit for it.
        assert!(note_of(&repo, "HEAD").is_none());
    }

    #[test]
    fn two_turns_at_once_name_nobody() {
        let repo = Repo::new("author-shared");
        turn_of(&repo, "s1", true, || {
            repo.write("f.txt", "whose\n");
            commit(&repo, "shared");
        });
        assert_eq!(writers(&repo, "f.txt"), ["-"]);
        assert!(note_of(&repo, "HEAD").is_none());
    }

    #[test]
    fn an_amend_keeps_the_first_writer_and_adds_the_second() {
        let repo = Repo::new("author-amend");
        turn(&repo, "s1", || {
            repo.write("f.txt", "first\n");
            commit(&repo, "one");
        });
        turn(&repo, "s2", || {
            repo.write("f.txt", "zero\nfirst\nsecond\n");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-q", "--amend", "-m", "one, amended"]);
        });
        assert_eq!(writers(&repo, "f.txt"), ["s2", "s1", "s2"]);
    }

    #[test]
    fn a_rebase_onto_a_base_that_moved_the_lines() {
        let repo = Repo::new("author-rebase");
        repo.write("f.txt", "1\n2\n3\n4\n5\n6\n");
        commit(&repo, "six lines");
        repo.git(&["switch", "-q", "-c", "work"]);
        turn(&repo, "s1", || {
            append(&repo, "f.txt", "agent\n");
            commit(&repo, "a line at the end");
        });
        repo.git(&["switch", "-q", "main"]);
        repo.write("f.txt", "top\ntop\n1\n2\n3\n4\n5\n6\n");
        commit(&repo, "two lines at the top");
        repo.git(&["switch", "-q", "work"]);
        repo.git(&["rebase", "-q", "main"]);
        catch_up(&repo.0);
        let lines = writers(&repo, "f.txt");
        assert_eq!(lines[8], "s1", "{lines:?}");
        assert_eq!(lines[2..8], ["-", "-", "-", "-", "-", "-"]);
        let note = note_of(&repo, "HEAD").unwrap();
        assert_eq!(note.base, repo.git(&["rev-parse", "HEAD^"]));
        assert_eq!(note.files[0].1[0].ranges, [(9, 9)]);
    }

    #[test]
    fn a_squash_of_three_commits_keeps_their_writers() {
        let repo = Repo::new("author-squash");
        turn(&repo, "s1", || {
            for n in 1..=2 {
                append(&repo, "f.txt", &format!("s1 {n}\n"));
                commit(&repo, "s1");
            }
        });
        turn(&repo, "s2", || {
            append(&repo, "f.txt", "s2\n");
            commit(&repo, "s2");
        });
        repo.git(&["reset", "-q", "--soft", "HEAD~3"]);
        repo.git(&["commit", "-qm", "all three"]);
        catch_up(&repo.0);
        assert_eq!(writers(&repo, "f.txt"), ["s1", "s1", "s2"]);
    }

    #[test]
    fn a_cherry_pick_takes_the_note_along() {
        let repo = Repo::new("author-pick");
        repo.git(&["switch", "-q", "-c", "work"]);
        turn(&repo, "s1", || {
            repo.write("f.txt", "picked\n");
            commit(&repo, "to pick");
        });
        repo.git(&["switch", "-q", "main"]);
        repo.write("kept.txt", "x\na\nb\n");
        commit(&repo, "main moves");
        repo.git(&["cherry-pick", "work"]);
        catch_up(&repo.0);
        assert_eq!(writers(&repo, "f.txt"), ["s1"]);
        assert_eq!(writers(&repo, "kept.txt")[0], "person");
    }

    #[test]
    fn a_commit_from_elsewhere_gets_no_note() {
        let repo = Repo::new("author-elsewhere");
        turn(&repo, "s1", || repo.write("mine.txt", "x\n"));
        let other = repo.worktree("other");
        std::fs::write(other.join("theirs.txt"), "theirs\n").unwrap();
        Repo::git_in(&other, &["add", "-A"]);
        Repo::git_in(&other, &["commit", "-qm", "made in another environment"]);
        turn(&repo, "s2", || {
            repo.git(&["merge", "-q", "--ff-only", "other"]);
        });
        assert!(note_of(&repo, "HEAD").is_none());
        assert_eq!(writers(&repo, "theirs.txt"), ["-"]);
    }

    #[test]
    fn git_ai_in_the_repository_keeps_arakun_from_writing() {
        let repo = Repo::new("author-git-ai");
        assert!(!git_ai_folder(&repo.0));
        std::fs::create_dir_all(repo.0.join(".git/ai")).unwrap();
        assert!(git_ai_folder(&repo.0));
    }
}
