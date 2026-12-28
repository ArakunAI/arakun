//! Checkpoints: the files of an environment at one moment, kept to go back
//! to. One is a commit nobody sees: its tree is the working files, its
//! parent the commit HEAD was at, and a ref under [`REFS`] keeps it from
//! git's cleanup. Such a ref is not pushed and not listed as a branch.
//!
//! The refs are shared ones with the environment's name in them. Git's
//! per-worktree refs (`refs/worktree/`) would go away with the worktree, but
//! `git gc` run from another checkout deletes what they point to.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Under it, `<environment>/<number>`.
pub const REFS: &str = "refs/arakun/checkpoints";

/// Files bigger than this stay out of a checkpoint. `git add` copies each
/// version into the checkout's `.git/objects`, where it stays until gc, so a
/// generated file (a database, a dataset) would add a copy every turn.
pub const MAX_FILE_BYTES: u64 = 1 << 20;

/// How long a checkpoint is kept, and how many per environment.
pub const KEPT_SECS: u64 = 14 * 86_400;
pub const KEPT: usize = 300;

/// Old checkpoints are looked for each time an environment's count passes a
/// multiple of this.
const PRUNE_EVERY: u64 = 50;

/// Tries at a free number when another session took the one just read.
const NUMBER_TRIES: u64 = 4;

/// A checkout's working files at one moment, as a git tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub(crate) top: PathBuf,
    pub(crate) tree: String,
    /// Files left out for their size, by their path from `top`.
    pub(crate) big: Vec<String>,
}

impl Files {
    pub fn tree(&self) -> &str {
        &self.tree
    }

    pub fn big(&self) -> &[String] {
        &self.big
    }
}

/// Why a checkpoint was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    TurnStart,
    TurnEnd,
    /// A person or an agent asked for it, with a name.
    Named,
    BeforeRestore,
    /// Arakun looked with no turn open, to record what happened meanwhile.
    Seen,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::TurnStart => "turn-start",
            Kind::TurnEnd => "turn-end",
            Kind::Named => "named",
            Kind::BeforeRestore => "before-restore",
            Kind::Seen => "seen",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        [
            Kind::TurnStart,
            Kind::TurnEnd,
            Kind::Named,
            Kind::BeforeRestore,
            Kind::Seen,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// What a checkpoint says about itself, in its commit message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub kind: Kind,
    /// The Arakun session whose turn it belongs to.
    pub session: Option<String>,
    /// That session's turn, counted from 1.
    pub turn: Option<u32>,
    pub name: Option<String>,
}

impl Meta {
    pub fn turn(kind: Kind, session: Option<String>, turn: u32) -> Meta {
        Meta {
            kind,
            session,
            turn: Some(turn),
            name: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// Its number in the environment, rising.
    pub n: u64,
    pub commit: String,
    /// The commit HEAD was at; None in a repository without commits.
    pub head: Option<String>,
    /// The branch HEAD was on; None when detached.
    pub branch: Option<String>,
    pub files: Files,
}

/// A checkpoint as [`list`] reads it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub n: u64,
    pub commit: String,
    /// When it was taken, in unix seconds.
    pub at: u64,
    pub kind: Option<Kind>,
    pub name: Option<String>,
    /// The session whose turn it belongs to.
    pub session: Option<String>,
    /// The branch HEAD was on.
    pub branch: Option<String>,
}

fn git(dir: &Path, index: Option<&Path>, args: &[&str], input: Option<&[u8]>) -> Option<Vec<u8>> {
    // Pinned and without hooks where the agent is sandboxed (`git::git`).
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    crate::platform::output_within(&mut cmd, input, crate::platform::GIT_LOCAL)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}

fn line(out: Vec<u8>) -> String {
    String::from_utf8_lossy(&out).trim().to_string()
}

/// The changed and untracked files over [`MAX_FILE_BYTES`], by their path
/// from `top`, for the index at `index`.
fn too_big(top: &Path, index: &Path) -> Option<Vec<String>> {
    let changed = git(
        top,
        Some(index),
        &[
            "ls-files",
            "-z",
            "--modified",
            "--others",
            "--exclude-standard",
        ],
        None,
    )?;
    Some(
        changed
            .split(|&b| b == 0)
            .filter_map(|p| std::str::from_utf8(p).ok())
            .filter(|p| {
                !p.is_empty()
                    && std::fs::metadata(top.join(p)).is_ok_and(|m| m.len() > MAX_FILE_BYTES)
            })
            .map(str::to_string)
            .collect(),
    )
}

/// Stages every file but `big` in the index at `index`, and takes `big` out of
/// it: an exclude only stops a file being updated, so a tracked one would
/// keep its older version.
fn stage(top: &Path, index: &Path, big: &[String]) -> Option<()> {
    let mut specs = b".\0".to_vec();
    let mut paths = Vec::new();
    for path in big {
        specs.extend_from_slice(b":(exclude,literal)");
        specs.extend_from_slice(path.as_bytes());
        specs.push(0);
        paths.extend_from_slice(path.as_bytes());
        paths.push(0);
    }
    git(
        top,
        Some(index),
        &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"],
        Some(&specs),
    )?;
    if !big.is_empty() {
        git(
            top,
            Some(index),
            &["update-index", "--force-remove", "-z", "--stdin"],
            Some(&paths),
        )?;
    }
    Some(())
}

/// The top folder of the checkout `dir` is in.
pub fn top_of(dir: &Path) -> Option<PathBuf> {
    // From `dir` rather than --show-toplevel, which resolves symlinks: paths
    // have to match the ones the agent's edit tools report.
    let cdup = line(git(dir, None, &["rev-parse", "--show-cdup"], None)?);
    let mut top = dir.to_path_buf();
    for c in Path::new(&cdup).components() {
        if c == Component::ParentDir {
            top.pop();
        }
    }
    Some(top)
}

/// The files of the checkout at `dir` as they are now, tracked and untracked
/// but not ignored, without touching its index. Nothing keeps the tree: git's
/// cleanup frees it unless a checkpoint is made of it ([`take`]).
pub fn files(dir: &Path) -> Option<Files> {
    static N: AtomicU64 = AtomicU64::new(0);
    let top = top_of(dir)?;
    let index = PathBuf::from(line(git(
        &top,
        None,
        &["rev-parse", "--git-path", "index"],
        None,
    )?));
    let index = if index.is_relative() {
        top.join(index)
    } else {
        index
    };
    let tmp = std::env::temp_dir().join(format!(
        "arakun-snap-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    // A copy keeps the index's stat cache, so only files changed since get hashed.
    // It also keeps the index's mtime: git rehashes entries modified in the same
    // second as the index ("racy" ones), and a fresh mtime would hide a same-size
    // edit made in that second.
    let _ = std::fs::copy(&index, &tmp);
    if let Ok(mtime) = std::fs::metadata(&index).and_then(|m| m.modified()) {
        let _ = std::fs::File::options()
            .write(true)
            .open(&tmp)
            .and_then(|f| f.set_modified(mtime));
    }
    let staged = too_big(&top, &tmp).and_then(|big| {
        stage(&top, &tmp, &big)?;
        Some((git(&top, Some(&tmp), &["write-tree"], None)?, big))
    });
    let _ = std::fs::remove_file(&tmp);
    let (tree, big) = staged?;
    Some(Files {
        top,
        tree: line(tree),
        big,
    })
}

/// The name of the environment whose checkout `dir` is in: the worktree's
/// name under `.git/worktrees`, or `main` for the main checkout.
pub fn environment_of(dir: &Path) -> Option<String> {
    let git_dir = PathBuf::from(line(git(
        dir,
        None,
        &["rev-parse", "--absolute-git-dir"],
        None,
    )?));
    let in_worktrees = git_dir
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "worktrees");
    if !in_worktrees {
        return Some("main".to_string());
    }
    Some(named(git_dir.file_name()?.to_str()?))
}

/// The environment of the worktree git calls `worktree`. Git made the name
/// safe for a path; a ref wants more, and `update-ref` refuses what it does
/// not take.
fn named(worktree: &str) -> String {
    if worktree == "main" {
        // A worktree may be named as the main checkout is here.
        "main.worktree".to_string()
    } else {
        worktree.to_string()
    }
}

/// The `.git` folder all environments of the repository share.
pub(crate) fn common_dir(dir: &Path) -> Option<PathBuf> {
    let common = PathBuf::from(line(git(
        dir,
        None,
        &["rev-parse", "--git-common-dir"],
        None,
    )?));
    Some(if common.is_relative() {
        dir.join(common)
    } else {
        common
    })
}

/// The names [`environment_of`] gives the environments the repository at
/// `repo` has now, by git's records of them. None when that can't be read.
pub fn existing(repo: &Path) -> Option<HashSet<String>> {
    let mut names = HashSet::from(["main".to_string()]);
    let entries = match std::fs::read_dir(common_dir(repo)?.join("worktrees")) {
        Ok(entries) => entries,
        // Git makes the folder with the first worktree.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(names),
        Err(_) => return None,
    };
    for entry in entries {
        names.insert(named(&entry.ok()?.file_name().to_string_lossy()));
    }
    Some(names)
}

fn refs_of(environment: &str) -> String {
    format!("{REFS}/{environment}/")
}

/// The numbers and commits under an environment's refs, lowest number first.
fn numbered(dir: &Path, environment: &str) -> Vec<(u64, String)> {
    let prefix = refs_of(environment);
    let Some(out) = git(
        dir,
        None,
        &["for-each-ref", "--format=%(refname) %(objectname)", &prefix],
        None,
    ) else {
        return Vec::new();
    };
    let mut all: Vec<(u64, String)> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let (name, commit) = l.split_once(' ')?;
            Some((
                name.strip_prefix(&prefix)?.parse().ok()?,
                commit.to_string(),
            ))
        })
        .collect();
    all.sort();
    all
}

fn message(meta: &Meta, branch: Option<&str>, big: &[String]) -> String {
    let kind = meta.kind.as_str();
    // l10n: a commit message, read with git.
    let mut text = format!("checkpoint: {kind}\n\nArakun-Kind: {kind}\n");
    // A trailer is one line.
    let mut trailer = |key: &str, value: &str| {
        let value = value.replace(['\n', '\r'], " ");
        text.push_str(&format!("{key}: {value}\n"));
    };
    if let Some(session) = &meta.session {
        trailer("Arakun-Session", session);
    }
    if let Some(turn) = meta.turn {
        trailer("Arakun-Turn", &turn.to_string());
    }
    if let Some(name) = &meta.name {
        trailer("Arakun-Name", name);
    }
    if let Some(branch) = branch {
        trailer("Arakun-Branch", branch);
    }
    for path in big {
        trailer("Arakun-Left-Out", path);
    }
    text
}

/// Takes a checkpoint of the checkout at `dir`. When the files and HEAD are
/// what the environment's newest checkpoint has, that one is returned and
/// nothing is written: the end of one turn is usually the start of the next.
pub fn take(dir: &Path, meta: &Meta) -> Option<Checkpoint> {
    let files = files(dir)?;
    let top = files.top.clone();
    let environment = environment_of(&top)?;
    let head = git(&top, None, &["rev-parse", "--verify", "-q", "HEAD"], None).map(line);
    let branch = git(&top, None, &["symbolic-ref", "-q", "--short", "HEAD"], None).map(line);
    let all = numbered(&top, &environment);
    if let Some((n, commit)) = all.last()
        && meta.kind != Kind::Named
        && same(&top, commit, &files.tree, head.as_deref())
    {
        return Some(Checkpoint {
            n: *n,
            commit: commit.clone(),
            head,
            branch,
            files,
        });
    }
    let text = message(meta, branch.as_deref(), &files.big);
    let mut args = vec!["commit-tree", "--no-gpg-sign", &files.tree];
    if let Some(head) = &head {
        args.extend(["-p", head]);
    }
    let mut cmd = crate::git::git(&top);
    // A fixed name: the commit is Arakun's record, not the person's work, and a
    // repository without `user.name` must still get one.
    cmd.args(&args)
        .env("GIT_AUTHOR_NAME", "Arakun")
        .env("GIT_AUTHOR_EMAIL", "checkpoint@arakun.invalid")
        .env("GIT_COMMITTER_NAME", "Arakun")
        .env("GIT_COMMITTER_EMAIL", "checkpoint@arakun.invalid");
    let commit =
        crate::platform::output_within(&mut cmd, Some(text.as_bytes()), crate::platform::GIT_LOCAL)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| line(o.stdout))?;
    let first = all.last().map_or(1, |(n, _)| n + 1);
    // An empty old value: the ref must not be there yet. Another session of
    // this environment may have taken the number since it was read.
    let n = (first..first + NUMBER_TRIES).find(|n| {
        let name = format!("{}{n}", refs_of(&environment));
        git(&top, None, &["update-ref", &name, &commit, ""], None).is_some()
    })?;
    // Here rather than in a daily pass: the app, a server and a cloud
    // environment all take checkpoints, and only this place knows each
    // repository that has them.
    if n % PRUNE_EVERY == 0 {
        prune(&top, crate::model::unix_now());
    }
    Some(Checkpoint {
        n,
        commit,
        head,
        branch,
        files,
    })
}

/// Whether the checkpoint `commit` has this tree and this parent.
fn same(top: &Path, commit: &str, tree: &str, head: Option<&str>) -> bool {
    let Some(out) = git(top, None, &["show", "-s", "--format=%T %P", commit], None) else {
        return false;
    };
    let out = line(out);
    let (its_tree, its_parent) = out.split_once(' ').unwrap_or((&out, ""));
    its_tree == tree && its_parent == head.unwrap_or("")
}

/// The files the checkpoint `commit` left out for their size.
pub fn left_out(dir: &Path, commit: &str) -> Vec<String> {
    git(
        dir,
        None,
        &[
            "show",
            "-s",
            "--format=%(trailers:key=Arakun-Left-Out,valueonly)",
            commit,
        ],
        None,
    )
    .map(|out| {
        String::from_utf8_lossy(&out)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// The checkpoints of the environment at `dir`, oldest first.
pub fn list(dir: &Path) -> Vec<Listed> {
    environment_of(dir).map_or_else(Vec::new, |e| listed(dir, &e))
}

/// The checkpoints of `environment`, read from any checkout of its repository.
pub fn listed(dir: &Path, environment: &str) -> Vec<Listed> {
    let prefix = refs_of(environment);
    // Unit separators between the fields, a record separator after each
    // checkpoint: a name is free text.
    let format = "--format=%(refname)\x1f%(objectname)\x1f%(committerdate:unix)\x1f\
                  %(trailers:key=Arakun-Kind,valueonly)\x1f\
                  %(trailers:key=Arakun-Name,valueonly)\x1f\
                  %(trailers:key=Arakun-Session,valueonly)\x1f\
                  %(trailers:key=Arakun-Branch,valueonly)\x1e";
    let Some(out) = git(dir, None, &["for-each-ref", format, &prefix], None) else {
        return Vec::new();
    };
    let mut all: Vec<Listed> = String::from_utf8_lossy(&out)
        .split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start().split('\x1f');
            let n = fields.next()?.strip_prefix(&prefix)?.parse().ok()?;
            let commit = fields.next()?.to_string();
            let at = fields.next()?.trim().parse().ok()?;
            let kind = Kind::parse(fields.next()?.trim());
            let mut text = || Some(fields.next()?.trim().to_string()).filter(|t| !t.is_empty());
            let (name, session, branch) = (text(), text(), text());
            Some(Listed {
                n,
                commit,
                at,
                kind,
                name,
                session,
                branch,
            })
        })
        .collect();
    all.sort_by_key(|c| c.n);
    all
}

/// Which of an environment's checkpoints go at `now`: those older than
/// [`KEPT_SECS`] and those past the newest [`KEPT`]. A named one stays, and so
/// does the newest, which the next turn compares with.
fn outdated(all: &[Listed], now: u64) -> Vec<u64> {
    let Some(newest) = all.last().map(|c| c.n) else {
        return Vec::new();
    };
    let past = all.len().saturating_sub(KEPT);
    all.iter()
        .enumerate()
        .filter(|(i, c)| {
            c.n != newest
                && c.kind != Some(Kind::Named)
                && (*i < past || now.saturating_sub(c.at) > KEPT_SECS)
        })
        .map(|(_, c)| c.n)
        .collect()
}

/// The environments that have checkpoints in the repository at `repo`.
pub fn environments(repo: &Path) -> Vec<String> {
    let prefix = format!("{REFS}/");
    let Some(out) = git(
        repo,
        None,
        &["for-each-ref", "--format=%(refname)", &prefix],
        None,
    ) else {
        return Vec::new();
    };
    let mut names: Vec<String> = String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let (environment, _) = l.strip_prefix(&prefix)?.rsplit_once('/')?;
            Some(environment.to_string())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn delete(repo: &Path, refs: &[String]) -> usize {
    if refs.is_empty() {
        return 0;
    }
    let mut input = Vec::new();
    for name in refs {
        // With -z the old value is a field of its own; empty, any value goes.
        input.extend_from_slice(format!("delete {name}\0\0").as_bytes());
    }
    match git(repo, None, &["update-ref", "--stdin", "-z"], Some(&input)) {
        Some(_) => refs.len(),
        None => 0,
    }
}

/// Deletes the refs of checkpoints that are no longer kept, in every
/// environment of the repository at `repo`. Git's own cleanup then frees
/// their objects. Says how many went.
pub fn prune(repo: &Path, now: u64) -> usize {
    let mut refs = Vec::new();
    for environment in environments(repo) {
        let all = listed(repo, &environment);
        refs.extend(
            outdated(&all, now)
                .into_iter()
                .map(|n| format!("{}{n}", refs_of(&environment))),
        );
    }
    delete(repo, &refs)
}

/// Deletes every checkpoint of an environment that is being removed.
pub fn forget(repo: &Path, environment: &str) -> usize {
    let refs: Vec<String> = numbered(repo, environment)
        .into_iter()
        .map(|(n, _)| format!("{}{n}", refs_of(environment)))
        .collect();
    delete(repo, &refs)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::process::Command;

    use super::*;

    /// A repository of its own in the temp folder, with one commit.
    pub(crate) struct Repo(pub PathBuf);

    impl Repo {
        pub(crate) fn new(name: &str) -> Repo {
            let dir = std::env::temp_dir()
                .join(format!("arakun-vcs-{name}-{}", std::process::id()))
                .join("repo");
            let _ = std::fs::remove_dir_all(dir.parent().unwrap());
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo(dir);
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "user.name", "t"]);
            repo.git(&["config", "user.email", "t@t"]);
            repo.git(&["config", "core.hooksPath", "/dev/null"]);
            // Git for Windows checks files out with CRLF by default, and a
            // restored file would differ from the one the test wrote.
            repo.git(&["config", "core.autocrlf", "false"]);
            repo.write("kept.txt", "a\nb\n");
            repo.write(".gitignore", "target\n");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-qm", "init"]);
            repo
        }

        pub(crate) fn git_in(dir: &Path, args: &[&str]) -> String {
            let out = crate::git::unpinned(&mut Command::new("git"))
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }

        pub(crate) fn git(&self, args: &[&str]) -> String {
            Repo::git_in(&self.0, args)
        }

        pub(crate) fn write(&self, path: &str, text: &str) {
            std::fs::write(self.0.join(path), text).unwrap();
        }

        /// A second environment beside the main checkout.
        pub(crate) fn worktree(&self, name: &str) -> PathBuf {
            let path = self.0.parent().unwrap().join(name);
            self.git(&["worktree", "add", "-q", "-b", name, path.to_str().unwrap()]);
            path
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn turn(kind: Kind) -> Meta {
        Meta::turn(kind, Some("s1".into()), 1)
    }

    #[test]
    fn a_checkpoint_is_a_commit_of_the_working_files_on_head() {
        let repo = Repo::new("commit");
        repo.write("staged.txt", "staged\n");
        repo.git(&["add", "staged.txt"]);
        repo.write("new.txt", "n\n");
        std::fs::remove_file(repo.0.join("kept.txt")).unwrap();
        std::fs::create_dir(repo.0.join("target")).unwrap();
        repo.write("target/x", "o\n");
        let head = repo.git(&["rev-parse", "HEAD"]);

        let cp = take(&repo.0, &turn(Kind::TurnStart)).unwrap();
        assert_eq!((cp.n, cp.head.as_deref()), (1, Some(head.as_str())));
        assert_eq!(cp.branch.as_deref(), Some("main"));
        assert_eq!(repo.git(&["rev-parse", &format!("{}^", cp.commit)]), head);
        assert_eq!(
            repo.git(&["ls-tree", "-r", "--name-only", &cp.commit]),
            ".gitignore\nnew.txt\nstaged.txt"
        );
        assert_eq!(
            repo.git(&["rev-parse", &format!("{REFS}/main/1")]),
            cp.commit
        );
        let message = repo.git(&["show", "-s", "--format=%an|%B", &cp.commit]);
        assert!(
            message.starts_with("Arakun|checkpoint: turn-start"),
            "{message}"
        );
        for trailer in [
            "Arakun-Session: s1",
            "Arakun-Turn: 1",
            "Arakun-Branch: main",
        ] {
            assert!(message.contains(trailer), "{message}");
        }
        // The checkout's own index and branches are as they were.
        let status = repo.git(&["status", "--porcelain"]);
        assert!(status.contains("A  staged.txt") && status.contains("?? new.txt"));
        assert_eq!(repo.git(&["branch", "--list"]), "* main");
    }

    #[test]
    fn an_unchanged_checkout_gets_the_checkpoint_it_has() {
        let repo = Repo::new("same");
        let first = take(&repo.0, &turn(Kind::TurnEnd)).unwrap();
        let again = take(&repo.0, &turn(Kind::TurnStart)).unwrap();
        assert_eq!((again.n, &again.commit), (first.n, &first.commit));
        // A commit with the same files is a new moment: HEAD moved.
        repo.write("kept.txt", "a\nB\n");
        let edited = take(&repo.0, &turn(Kind::TurnEnd)).unwrap();
        repo.git(&["commit", "-qam", "edit"]);
        let committed = take(&repo.0, &turn(Kind::TurnEnd)).unwrap();
        assert_eq!((edited.n, committed.n), (2, 3));
        assert_eq!(edited.files.tree, committed.files.tree);
        // A named one is always its own.
        let named = Meta {
            kind: Kind::Named,
            session: None,
            turn: None,
            name: Some("before the\nmigration".into()),
        };
        assert_eq!(take(&repo.0, &named).unwrap().n, 4);
        let all = list(&repo.0);
        assert_eq!(all.len(), 4);
        assert_eq!(all[3].kind, Some(Kind::Named));
        assert_eq!(all[3].name.as_deref(), Some("before the migration"));
        assert_eq!(all[0].kind, Some(Kind::TurnEnd));
        assert_eq!(all[0].session.as_deref(), Some("s1"));
        assert_eq!(all[0].branch.as_deref(), Some("main"));
        assert_eq!(all[3].session, None);
    }

    #[test]
    fn a_repository_without_commits_gets_a_checkpoint_too() {
        let repo = Repo::new("empty");
        let dir = repo.0.parent().unwrap().join("fresh");
        std::fs::create_dir_all(&dir).unwrap();
        Repo::git_in(&dir, &["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        let cp = take(&dir, &turn(Kind::TurnStart)).unwrap();
        assert_eq!(cp.head, None);
        assert_eq!(
            Repo::git_in(&dir, &["ls-tree", "--name-only", &cp.commit]),
            "a.txt"
        );
        assert_eq!(take(&dir, &turn(Kind::TurnEnd)).unwrap().n, 1);
    }

    #[test]
    fn a_big_file_stays_out_and_is_named() {
        let repo = Repo::new("big");
        std::fs::write(
            repo.0.join("data.db"),
            vec![b'a'; MAX_FILE_BYTES as usize + 1],
        )
        .unwrap();
        let cp = take(&repo.0, &turn(Kind::TurnStart)).unwrap();
        assert_eq!(cp.files.big, ["data.db"]);
        assert_eq!(left_out(&repo.0, &cp.commit), ["data.db"]);
        assert!(
            !repo
                .git(&["ls-tree", "--name-only", &cp.commit])
                .contains("data.db")
        );
        let message = repo.git(&["show", "-s", "--format=%B", &cp.commit]);
        assert!(message.contains("Arakun-Left-Out: data.db"), "{message}");
    }

    #[test]
    fn the_environments_that_exist_are_named_as_their_checkpoints_are() {
        let repo = Repo::new("existing");
        let names = |dir: &Path| {
            let mut names: Vec<_> = existing(dir).unwrap().into_iter().collect();
            names.sort();
            names
        };
        assert_eq!(names(&repo.0), ["main"]);
        let lilac = repo.worktree("lilac");
        // A worktree in a folder named as the main checkout is here.
        let nested = repo.0.parent().unwrap().join("nested/main");
        repo.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "other",
            nested.to_str().unwrap(),
        ]);
        assert_eq!(environment_of(&nested).as_deref(), Some("main.worktree"));
        assert_eq!(names(&repo.0), ["lilac", "main", "main.worktree"]);
        assert_eq!(names(&lilac), names(&repo.0));
        repo.git(&["worktree", "remove", lilac.to_str().unwrap()]);
        assert_eq!(names(&repo.0), ["main", "main.worktree"]);
        // Not a repository: nobody can say.
        assert_eq!(existing(&repo.0.join("missing")), None);
    }

    #[test]
    fn each_environment_has_its_own_checkpoints_and_gc_keeps_them() {
        let repo = Repo::new("envs");
        let other = repo.worktree("lilac");
        assert_eq!(environment_of(&repo.0).as_deref(), Some("main"));
        assert_eq!(environment_of(&other).as_deref(), Some("lilac"));
        std::fs::write(other.join("w.txt"), "w\n").unwrap();
        let theirs = take(&other, &turn(Kind::TurnEnd)).unwrap();
        repo.write("m.txt", "m\n");
        let mine = take(&repo.0, &turn(Kind::TurnEnd)).unwrap();
        assert_eq!((theirs.n, mine.n), (1, 1));
        assert_ne!(theirs.commit, mine.commit);
        assert_eq!(list(&other).len(), 1);
        // Cleanup run from the other checkout keeps both.
        repo.git(&["gc", "-q", "--prune=now"]);
        Repo::git_in(&other, &["gc", "-q", "--prune=now"]);
        for commit in [&theirs.commit, &mine.commit] {
            assert_eq!(repo.git(&["cat-file", "-t", commit]), "commit");
        }
        // Removing the environment takes its checkpoints, not the others'.
        crate::git::remove_worktree(&repo.0, &other, None).unwrap();
        assert_eq!(repo.git(&["for-each-ref", &format!("{REFS}/lilac/")]), "");
        assert_eq!(list(&repo.0).len(), 1);
    }

    #[test]
    fn the_cleanup_of_an_environment_takes_its_checkpoints_and_history() {
        let repo = Repo::new("cleaned");
        let env = repo.worktree("lilac");
        let refs = || repo.git(&["for-each-ref", &format!("{REFS}/lilac/")]);
        let turns = repo.0.join(".git/arakun/turns/lilac");
        take(&env, &turn(Kind::TurnEnd)).unwrap();
        std::fs::create_dir_all(&turns).unwrap();
        // Git refuses while a file is uncommitted: nothing is forgotten.
        std::fs::write(env.join("w.txt"), "w\n").unwrap();
        assert!(crate::git::remove_clean_worktree(&repo.0, &env).is_err());
        assert_ne!(refs(), "");
        std::fs::remove_file(env.join("w.txt")).unwrap();
        crate::git::remove_clean_worktree(&repo.0, &env).unwrap();
        assert_eq!(refs(), "");
        assert!(!turns.exists());
    }

    #[test]
    fn old_checkpoints_go_but_not_named_ones_or_the_newest() {
        let at = |n: u64, at: u64, kind: Kind| Listed {
            n,
            commit: String::new(),
            at,
            kind: Some(kind),
            name: None,
            session: None,
            branch: None,
        };
        let now = 100 * 86_400;
        let old = now - KEPT_SECS - 1;
        let all = [
            at(1, old, Kind::TurnEnd),
            at(2, old, Kind::Named),
            at(3, now, Kind::TurnEnd),
        ];
        assert_eq!(outdated(&all, now), [1]);
        // The newest stays whatever its age.
        assert!(outdated(&all[..1], now).is_empty());
        // Past the count, the oldest go.
        let many: Vec<Listed> = (1..=KEPT as u64 + 2)
            .map(|n| at(n, now, Kind::TurnEnd))
            .collect();
        assert_eq!(outdated(&many, now), [1, 2]);

        let repo = Repo::new("prune");
        take(&repo.0, &turn(Kind::TurnEnd)).unwrap();
        repo.write("kept.txt", "c\n");
        take(&repo.0, &turn(Kind::TurnEnd)).unwrap();
        let later = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + KEPT_SECS
            + 60;
        assert_eq!(prune(&repo.0, later), 1);
        assert_eq!(list(&repo.0).iter().map(|c| c.n).collect::<Vec<_>>(), [2]);
    }
}
