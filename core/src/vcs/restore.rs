//! Going back: files put back as a checkpoint has them ([`restore`]), and a
//! history entry taken back, files and branch ([`undo`]). Each takes a
//! checkpoint first and is an entry itself, so it can be undone and nothing
//! is lost by it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::checkpoint::{self, Kind as Cp, Meta};
use super::history::{self, Entry, Kind, New, State};

/// Why nothing was put back.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    /// The folder is not in a git repository, or git failed.
    NoRepository,
    NoEntry(u64),
    /// The entry's checkpoint is no longer kept.
    NoCheckpoint,
    /// Another session's turn is open in the environment; its agent is
    /// writing the files.
    TurnOpen,
    /// The branch is not where the entry left it. With the later entry that
    /// moved it, when the history has one.
    BranchMoved(Option<u64>),
    /// Git refused a step; its files and branch are as the message says.
    Failed(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // l10n: replies of `arakun vcs`, read in a terminal and by agents.
        match self {
            // l10n: a reply of `arakun vcs`.
            Refused::NoRepository => write!(f, "not in a git repository"),
            // l10n: a reply of `arakun vcs`.
            Refused::NoEntry(n) => write!(f, "the history has no entry {n}"),
            Refused::NoCheckpoint => {
                // l10n: a reply of `arakun vcs`.
                write!(f, "the checkpoint of that entry is no longer kept")
            }
            Refused::TurnOpen => write!(
                f,
                // l10n: a reply of `arakun vcs`.
                "another session's turn is open in this environment; stop it or wait for it to end"
            ),
            Refused::BranchMoved(Some(n)) => write!(
                f,
                // l10n: a reply of `arakun vcs`.
                "the branch moved since, in entry {n}; undo that entry first"
            ),
            Refused::BranchMoved(None) => {
                // l10n: a reply of `arakun vcs`.
                write!(f, "the branch is not where that entry left it")
            }
            Refused::Failed(why) => write!(f, "{why}"),
        }
    }
}

/// What a restore would do, by paths from the top of the checkout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The checkpoint's commit.
    pub target: String,
    /// Files written as the checkpoint has them.
    pub write: Vec<String>,
    /// Files the checkpoint does not have, deleted.
    pub delete: Vec<String>,
    /// Files left as they are: too big to be in a checkpoint, then or now.
    pub left_out: Vec<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.write.is_empty() && self.delete.is_empty()
    }
}

/// What was put back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// The history entry of the restore or undo.
    pub entry: Option<Entry>,
    pub plan: Plan,
    /// Undo of an older entry: files a later entry changed too, left alone.
    pub skipped: Vec<String>,
    /// Undo moved the branch back from commits a remote branch has.
    pub pushed: bool,
    /// Undo inside an open turn writes no entry; the files as they were
    /// before it are this checkpoint.
    pub kept: Option<u64>,
}

fn git(dir: &Path, args: &[&str], input: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut cmd = crate::git::git(dir);
    // Paths are given as they are, not as patterns.
    cmd.args(args).env("GIT_LITERAL_PATHSPECS", "1");
    crate::platform::output_within(&mut cmd, input, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}

fn text(out: Vec<u8>) -> String {
    String::from_utf8_lossy(&out).trim().to_string()
}

/// The paths that differ between two trees, with git's letter for each:
/// `A` only in `to`, `D` only in `from`, `M` in both.
fn differing(top: &Path, from: &str, to: &str, paths: &[String]) -> Option<Vec<(char, String)>> {
    let mut args = vec![
        "diff",
        "--name-status",
        "--no-renames",
        "-z",
        from,
        to,
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    let out = git(top, &args, None)?;
    let mut fields = out
        .split(|&b| b == 0)
        .map(|f| String::from_utf8_lossy(f).to_string());
    let mut all = Vec::new();
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        if let Some(letter) = status.chars().next() {
            all.push((letter, path));
        }
    }
    Some(all)
}

/// The paths between two checkpoints of one history entry.
fn changed_in(top: &Path, entry: &Entry) -> BTreeSet<String> {
    let (Some(from), Some(to)) = (&entry.before.checkpoint, &entry.after.checkpoint) else {
        return BTreeSet::new();
    };
    differing(top, from, to, &[])
        .unwrap_or_default()
        .into_iter()
        .map(|(_, path)| path)
        .collect()
}

/// What putting the files back as the checkpoint `target` has them would do:
/// all of them, or only `paths` (from the top of the checkout).
pub fn plan(dir: &Path, target: &str, paths: &[String]) -> Result<Plan, Refused> {
    let now = checkpoint::files(dir).ok_or(Refused::NoRepository)?;
    let top = now.top.clone();
    if git(
        &top,
        &["cat-file", "-e", &format!("{target}^{{commit}}")],
        None,
    )
    .is_none()
    {
        return Err(Refused::NoCheckpoint);
    }
    // A file too big for a checkpoint is in neither tree, so the trees say
    // nothing true about it.
    let mut big: BTreeSet<String> = now.big.iter().cloned().collect();
    big.extend(checkpoint::left_out(&top, target));
    let mut plan = Plan {
        target: target.to_string(),
        ..Plan::default()
    };
    for (letter, path) in differing(&top, &now.tree, target, paths).ok_or(Refused::NoRepository)? {
        if big.contains(&path) {
            plan.left_out.push(path);
        } else if letter == 'D' {
            plan.delete.push(path);
        } else {
            plan.write.push(path);
        }
    }
    Ok(plan)
}

fn nul_separated(paths: &[String]) -> Vec<u8> {
    let mut all = Vec::new();
    for path in paths {
        all.extend_from_slice(path.as_bytes());
        all.push(0);
    }
    all
}

/// Writes and deletes what `plan` says. The index is not touched.
fn put_back(top: &Path, plan: &Plan) -> Result<(), Refused> {
    if !plan.write.is_empty() {
        let source = format!("--source={}", plan.target);
        git(
            top,
            &[
                "restore",
                &source,
                "--worktree",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ],
            Some(&nul_separated(&plan.write)),
        )
        // l10n: a reply of `arakun vcs`.
        .ok_or_else(|| Refused::Failed("git could not write the files back".into()))?;
    }
    for path in &plan.delete {
        let file = top.join(path);
        let _ = std::fs::remove_file(&file);
        // Folders the file left empty, up to the top.
        let mut folder = file.parent();
        while let Some(dir) = folder.filter(|d| *d != top && d.starts_with(top)) {
            if std::fs::remove_dir(dir).is_err() {
                break;
            }
            folder = dir.parent();
        }
    }
    Ok(())
}

pub(super) fn meta(kind: Cp) -> Meta {
    Meta {
        kind,
        session: None,
        turn: None,
        name: None,
    }
}

/// The top of the checkout, unless a turn of a session other than `me` is
/// open there. An agent may take back its own work in its own turn.
pub(super) fn top_and_idle(dir: &Path, me: Option<&str>) -> Result<PathBuf, Refused> {
    let top = checkpoint::top_of(dir).ok_or(Refused::NoRepository)?;
    if history::open_except(&top, me) > 0 {
        return Err(Refused::TurnOpen);
    }
    Ok(top)
}

/// Puts files back as they were after history entry `n`: all of them, or
/// only `paths`. HEAD and the branch stay.
pub fn restore(dir: &Path, n: u64, paths: &[String], me: Option<&str>) -> Result<Done, Refused> {
    let top = top_and_idle(dir, me)?;
    history::catch_up(&top);
    let entry = history::entry(&top, n).ok_or(Refused::NoEntry(n))?;
    let target = entry.after.checkpoint.ok_or(Refused::NoCheckpoint)?;
    restore_to(&top, &target, paths)
}

/// Puts files back as checkpoint number `n` of the environment has them.
pub fn restore_checkpoint(
    dir: &Path,
    n: u64,
    paths: &[String],
    me: Option<&str>,
) -> Result<Done, Refused> {
    let top = top_and_idle(dir, me)?;
    history::catch_up(&top);
    let target = checkpoint::list(&top)
        .into_iter()
        .find(|c| c.n == n)
        .ok_or(Refused::NoCheckpoint)?
        .commit;
    restore_to(&top, &target, paths)
}

fn restore_to(top: &Path, target: &str, paths: &[String]) -> Result<Done, Refused> {
    let plan = plan(top, target, paths)?;
    let entry = apply(top, &plan, Kind::Restore, None)?;
    Ok(Done {
        entry,
        plan,
        skipped: Vec::new(),
        pushed: false,
        kept: None,
    })
}

/// Takes the checkpoint before, puts the files back, and records it.
fn apply(
    top: &Path,
    plan: &Plan,
    kind: Kind,
    undoes: Option<u64>,
) -> Result<Option<Entry>, Refused> {
    let before = checkpoint::take(top, &meta(Cp::BeforeRestore)).ok_or(Refused::NoRepository)?;
    put_back(top, plan)?;
    // Inside an open turn, that turn's entry will hold the outcome.
    if history::turns_open(top) > 0 {
        return Ok(None);
    }
    let after = checkpoint::take(top, &meta(Cp::Seen)).ok_or(Refused::NoRepository)?;
    let (before, after) = (State::of(&before), State::of(&after));
    if before == after {
        return Ok(None);
    }
    Ok(history::append(
        top,
        New {
            undoes,
            ..New::of(kind, before, after)
        },
    ))
}

/// Where HEAD is now: the commit and the branch.
fn head_now(top: &Path) -> (Option<String>, Option<String>) {
    (
        git(top, &["rev-parse", "--verify", "-q", "HEAD"], None).map(text),
        git(top, &["symbolic-ref", "-q", "--short", "HEAD"], None).map(text),
    )
}

/// Moves HEAD and the branch from where `entry` left them back to where it
/// found them. The files are not touched; the index is made to agree with
/// the commit, so what was staged is no longer staged.
fn move_back(top: &Path, before: &State, after: &State) -> Result<(), Refused> {
    // l10n: replies of `arakun vcs`.
    let failed = |what: &str| Refused::Failed(format!("git could not {what}"));
    let Some(old_head) = &before.head else {
        // Back to a repository without commits: not something to undo.
        return Err(Refused::Failed(
            // l10n: a reply of `arakun vcs`.
            "that entry made the repository's first commit; it stays".into(),
        ));
    };
    match (&before.branch, &after.branch) {
        (Some(was), Some(is)) if was == is => {
            let name = format!("refs/heads/{was}");
            // The old value is the compare-and-swap: git refuses when the
            // branch is no longer where the entry left it.
            let mut args = vec!["update-ref", name.as_str(), old_head.as_str()];
            if let Some(new_head) = &after.head {
                args.push(new_head);
            }
            git(top, &args, None).ok_or(Refused::BranchMoved(None))?;
        }
        (Some(was), _) => {
            // The entry left the branch `was`: go back onto it, if it still
            // is where the entry found it.
            let name = format!("refs/heads/{was}");
            let tip = git(top, &["rev-parse", "--verify", "-q", &name], None).map(text);
            if tip.as_deref() != Some(old_head.as_str()) {
                return Err(Refused::BranchMoved(None));
            }
            git(top, &["symbolic-ref", "HEAD", &name], None)
                // l10n: a reply of `arakun vcs`.
                .ok_or_else(|| failed("go back to the branch"))?;
        }
        (None, _) => {
            git(top, &["update-ref", "--no-deref", "HEAD", old_head], None)
                // l10n: a reply of `arakun vcs`.
                .ok_or_else(|| failed("move HEAD back"))?;
        }
    }
    // l10n: a reply of `arakun vcs`.
    git(top, &["reset", "-q"], None).ok_or_else(|| failed("reset the index"))?;
    Ok(())
}

/// Whether git knows a remote branch that has `commit`.
fn is_pushed(top: &Path, commit: &str) -> bool {
    git(top, &["branch", "-r", "--contains", commit], None).is_some_and(|out| !text(out).is_empty())
}

/// Takes history entry `n` back: the files it changed go back to how they
/// were before it, and so does the branch when it moved it. An older entry
/// gives back only the files no later entry changed.
pub fn undo(dir: &Path, n: u64, me: Option<&str>) -> Result<Done, Refused> {
    let top = top_and_idle(dir, me)?;
    // What a person did since is an entry of its own, and stays.
    history::catch_up(&top);
    let entry = history::entry(&top, n).ok_or(Refused::NoEntry(n))?;
    let target = entry
        .before
        .checkpoint
        .clone()
        .ok_or(Refused::NoCheckpoint)?;
    let later: Vec<Entry> = history::read(&top, usize::MAX)
        .into_iter()
        .take_while(|e| e.n > n)
        .collect();
    let moved = entry.after.moved_from(&entry.before);
    if moved {
        let (head, branch) = head_now(&top);
        if head != entry.after.head || branch != entry.after.branch {
            let by = later
                .iter()
                .rev()
                .find(|e| e.after.moved_from(&e.before))
                .map(|e| e.n);
            return Err(Refused::BranchMoved(by));
        }
    }
    let mine = changed_in(&top, &entry);
    let theirs: BTreeSet<String> = later.iter().flat_map(|e| changed_in(&top, e)).collect();
    let skipped: Vec<String> = mine.intersection(&theirs).cloned().collect();
    let paths: Vec<String> = mine.difference(&theirs).cloned().collect();
    let plan = if paths.is_empty() {
        Plan {
            target: target.clone(),
            ..Plan::default()
        }
    } else {
        plan(&top, &target, &paths)?
    };
    // Only commits the entry itself brought can be "pushed and now undone".
    let pushed = moved
        && entry
            .commits
            .first()
            .is_some_and(|newest| is_pushed(&top, newest));
    let before = checkpoint::take(&top, &meta(Cp::BeforeRestore)).ok_or(Refused::NoRepository)?;
    if matches!(entry.kind, Kind::Sync | Kind::Land) && later.is_empty() {
        // A sync or landing that stopped on a conflict is still going on.
        super::land::abort_started(&top);
    }
    if moved {
        move_back(&top, &entry.before, &entry.after)?;
    }
    put_back(&top, &plan)?;
    let mut done = Done {
        entry: None,
        plan,
        skipped,
        pushed,
        kept: None,
    };
    if history::turns_open(&top) > 0 {
        done.kept = Some(before.n);
        return Ok(done);
    }
    let after = checkpoint::take(&top, &meta(Cp::Seen)).ok_or(Refused::NoRepository)?;
    let (before, after) = (State::of(&before), State::of(&after));
    if before != after {
        done.entry = history::append(
            &top,
            New {
                undoes: Some(n),
                ..New::of(Kind::Undo, before, after)
            },
        );
    }
    Ok(done)
}

/// Inside the open turn of session `me`: puts the files and the branch back
/// to where that turn started. No entry is written; the turn's own entry will
/// say what it changed in the end.
pub fn undo_turn(dir: &Path, me: &str) -> Result<Done, Refused> {
    let top = top_and_idle(dir, Some(me))?;
    let before = history::own_start(&top, me).ok_or(Refused::NoCheckpoint)?;
    let start = before.checkpoint.clone().ok_or(Refused::NoCheckpoint)?;
    let kept = checkpoint::take(&top, &meta(Cp::BeforeRestore)).ok_or(Refused::NoRepository)?;
    let now = State::of(&kept);
    let moved = now.moved_from(&before);
    let pushed = moved && now.head.as_ref().is_some_and(|head| is_pushed(&top, head));
    if moved {
        move_back(&top, &before, &now)?;
    }
    let plan = plan(&top, &start, &[])?;
    put_back(&top, &plan)?;
    Ok(Done {
        entry: None,
        plan,
        skipped: Vec::new(),
        pushed,
        kept: Some(kept.n),
    })
}

/// What going back to before turn number `turn` of `session` would do: the
/// files that session's turns changed from then on, as they were before the
/// first of them. None when the history has no such turn, or its checkpoint
/// is no longer kept; the caller then goes by what it knows itself.
pub fn plan_since_turn(dir: &Path, session: &str, turn: u32) -> Option<(PathBuf, Plan)> {
    let top = checkpoint::top_of(dir)?;
    let all = history::read(&top, usize::MAX);
    let of_session = |e: &&Entry| {
        e.kind == Kind::Turn
            && e.who.session.as_deref() == Some(session)
            && e.who.turn.is_some_and(|t| t >= turn)
    };
    // After an earlier rewind a turn number is used again: the newest entry
    // with the lowest number is where this run of turns began.
    let lowest = all
        .iter()
        .filter(of_session)
        .filter_map(|e| e.who.turn)
        .min()?;
    let first = all
        .iter()
        .filter(of_session)
        .find(|e| e.who.turn == Some(lowest))?;
    let target = first.before.checkpoint.clone()?;
    let paths: BTreeSet<String> = all
        .iter()
        .filter(of_session)
        .filter(|e| e.n >= first.n)
        .flat_map(|e| changed_in(&top, e))
        .collect();
    if paths.is_empty() {
        return None;
    }
    let paths: Vec<String> = paths.into_iter().collect();
    let plan = plan(&top, &target, &paths).ok()?;
    Some((top, plan))
}

/// Puts back what `plan` says in the checkout at `top`, with a checkpoint
/// before and a history entry, as a restore.
pub fn put_back_recorded(top: &Path, plan: &Plan) -> Result<(), Refused> {
    apply(top, plan, Kind::Restore, None).map(|_| ())
}

/// Whether a turn of session `me` is open in the environment at `dir`.
pub fn in_own_turn(dir: &Path, me: &str) -> bool {
    checkpoint::top_of(dir)
        .is_some_and(|top| history::turns_open(&top) > history::open_except(&top, Some(me)))
}

/// The newest entry, to undo when none is named.
pub fn newest(dir: &Path) -> Option<u64> {
    history::catch_up(dir);
    history::read(dir, 1).first().map(|e| e.n)
}
