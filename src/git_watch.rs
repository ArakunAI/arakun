//! Watches an environment's work tree and git's index, HEAD and refs, so the
//! Changes list asks git again when something changed instead of every few
//! seconds. The shell keeps a slow poll behind it for what a watcher misses.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result, bail};
use futures::channel::mpsc::UnboundedSender;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher as _};

use crate::git;

/// FSEvents and ReadDirectoryChangesW watch a whole tree with one handle.
/// inotify (and kqueue) need one watch per folder, so there the folders git
/// ignores, `target/` and `node_modules` among them, are left out.
const RECURSIVE: bool = cfg!(any(target_os = "macos", windows));

/// More folders than this to watch one by one, and the poll is cheaper than
/// the watches: Linux allows a few thousand per user on older kernels.
const MAX_DIRS: usize = 20_000;

/// What the watcher asks of the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Something git reports may have changed: read the status again.
    Changed,
    /// A folder came or a `.gitignore` changed: what is watched is out of
    /// date. Start again, then read the status.
    Rescan,
}

/// One environment's watch. Dropping it stops watching.
pub struct GitWatch {
    pub dir: PathBuf,
    /// False once the watcher reported an error: events may be lost, so the
    /// shell polls at the old pace.
    healthy: Arc<AtomicBool>,
    _watcher: notify::RecommendedWatcher,
}

impl GitWatch {
    /// Watches `dir`, sending to `tx` when it changes. Runs git and walks the
    /// tree, so call it off the main thread. An error means: poll instead.
    pub fn start(dir: &Path, tx: UnboundedSender<Signal>) -> Result<GitWatch> {
        if network_fs(dir) {
            bail!("{} is on a network filesystem", dir.display());
        }
        let (git_dir, common) = git_dirs(dir)?;
        let tree = Tree::walk(dir, &common)?;
        let filter = Filter {
            root: dir.to_path_buf(),
            git_dir: git_dir.clone(),
            common: common.clone(),
            ignores: tree.ignores,
        };
        let healthy = Arc::new(AtomicBool::new(true));
        let flag = healthy.clone();
        let mut watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            let signal = match ev {
                Ok(ev) => filter.signal(&ev),
                Err(_) => {
                    flag.store(false, Ordering::Relaxed);
                    Some(Signal::Changed)
                }
            };
            if let Some(signal) = signal {
                let _ = tx.unbounded_send(signal);
            }
        })?;
        if RECURSIVE {
            watcher.watch(dir, RecursiveMode::Recursive)?;
        } else {
            if tree.dirs.len() > MAX_DIRS {
                bail!("{} has more than {MAX_DIRS} folders", dir.display());
            }
            for d in &tree.dirs {
                watcher
                    .watch(d, RecursiveMode::NonRecursive)
                    .with_context(|| format!("watching {}", d.display()))?;
            }
        }
        // HEAD and index; in a linked worktree they are in its own git dir.
        watcher.watch(&git_dir, RecursiveMode::NonRecursive)?;
        if common != git_dir {
            // packed-refs
            watcher.watch(&common, RecursiveMode::NonRecursive)?;
        }
        let refs = common.join("refs");
        if refs.is_dir() {
            watcher.watch(&refs, RecursiveMode::Recursive)?;
        }
        Ok(GitWatch {
            dir: dir.to_path_buf(),
            healthy,
            _watcher: watcher,
        })
    }

    pub fn healthy(&self) -> bool {
        self.healthy.load(Ordering::Relaxed)
    }
}

/// The environment's git dir and the common dir its refs are in. They are the
/// same folder except in a linked worktree.
fn git_dirs(dir: &Path) -> Result<(PathBuf, PathBuf)> {
    let out = git::git(dir)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ])
        .output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let (Some(git_dir), Some(common)) = (lines.next(), lines.next()) else {
        bail!("git rev-parse said too little");
    };
    Ok((PathBuf::from(git_dir), PathBuf::from(common)))
}

/// The folders to watch and the ignore rules, from one walk of the work tree.
struct Tree {
    /// Every folder git does not ignore, the root first.
    dirs: Vec<PathBuf>,
    ignores: Ignores,
}

impl Tree {
    fn walk(root: &Path, common: &Path) -> Result<Tree> {
        let mut dirs = Vec::new();
        let mut gitignores = Vec::new();
        let walk = ignore::WalkBuilder::new(root)
            .hidden(false)
            .parents(false)
            .require_git(false)
            .filter_entry(|e| e.file_name() != ".git")
            .build();
        for entry in walk {
            let entry = entry?;
            let Some(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                // A nested repository is not this one's to watch.
                if entry.depth() > 0 && entry.path().join(".git").exists() {
                    continue;
                }
                dirs.push(entry.into_path());
                // Too many to watch one by one: no need to count further.
                if !RECURSIVE && dirs.len() > MAX_DIRS {
                    break;
                }
            } else if entry.file_name() == ".gitignore" {
                gitignores.push(entry.into_path());
            }
        }
        Ok(Tree {
            dirs,
            ignores: Ignores::new(root, common, gitignores),
        })
    }
}

/// Git's ignore rules for a work tree, lowest precedence first: the user's
/// global excludes, `info/exclude`, then each `.gitignore` from the root down.
struct Ignores(Vec<(PathBuf, Gitignore)>);

impl Ignores {
    fn new(root: &Path, common: &Path, mut gitignores: Vec<PathBuf>) -> Ignores {
        let mut rules = Vec::new();
        let mut at_root = GitignoreBuilder::new(root);
        if let Some(global) = global_excludes(root) {
            at_root.add(global);
        }
        at_root.add(common.join("info").join("exclude"));
        if let Ok(gi) = at_root.build() {
            rules.push((root.to_path_buf(), gi));
        }
        // Shallow first, so a deeper file's rules win.
        gitignores.sort_by_key(|p| p.components().count());
        for file in gitignores {
            let Some(dir) = file.parent() else { continue };
            let mut b = GitignoreBuilder::new(dir);
            b.add(&file);
            if let Ok(gi) = b.build() {
                rules.push((dir.to_path_buf(), gi));
            }
        }
        Ignores(rules)
    }

    fn ignored(&self, path: &Path, is_dir: bool) -> bool {
        let mut ignored = false;
        for (dir, gi) in &self.0 {
            if !path.starts_with(dir) || path == dir {
                continue;
            }
            let m = gi.matched_path_or_any_parents(path, is_dir);
            if !m.is_none() {
                ignored = m.is_ignore();
            }
        }
        ignored
    }
}

/// `core.excludesFile`, or git's default for it.
fn global_excludes(root: &Path) -> Option<PathBuf> {
    let out = git::git(root)
        .args(["config", "--path", "--get", "core.excludesFile"])
        .output()
        .ok()?;
    let set = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && !set.is_empty() {
        return Some(PathBuf::from(set));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".config")))?;
    Some(config.join("git").join("ignore"))
}

/// Which events mean the status may have changed.
struct Filter {
    root: PathBuf,
    git_dir: PathBuf,
    common: PathBuf,
    ignores: Ignores,
}

impl Filter {
    fn signal(&self, ev: &notify::Event) -> Option<Signal> {
        if ev.need_rescan() {
            return Some(Signal::Rescan);
        }
        match ev.kind {
            // Reads, git's own and the line counts of untracked files among
            // them, change nothing; nor does an access time. A chmod waits
            // for the slow poll.
            EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => return None,
            _ => {}
        }
        let mut out = None;
        for path in &ev.paths {
            match self.path_signal(path, &ev.kind) {
                Some(Signal::Rescan) => return Some(Signal::Rescan),
                Some(Signal::Changed) => out = Some(Signal::Changed),
                None => {}
            }
        }
        out
    }

    fn path_signal(&self, path: &Path, kind: &EventKind) -> Option<Signal> {
        let name = path.file_name()?.to_str().unwrap_or_default();
        // In a linked worktree the common dir also holds the main checkout's
        // HEAD and index, which are not this environment's.
        let own = path.strip_prefix(&self.git_dir).ok().map(|rel| (rel, true));
        let shared = || path.strip_prefix(&self.common).ok().map(|rel| (rel, false));
        if let Some((rel, own)) = own.or_else(shared) {
            // git writes `index.lock` and renames it to `index`: the rename
            // is what counts.
            if name.ends_with(".lock") {
                return None;
            }
            let first = rel.components().next()?.as_os_str();
            let ours = first == "refs"
                || first == "packed-refs"
                || (own && (first == "HEAD" || first == "index"));
            return ours.then_some(Signal::Changed);
        }
        let rel = path.strip_prefix(&self.root).ok()?;
        // A submodule's or nested repository's git dir.
        if rel.components().any(|c| c.as_os_str() == ".git") {
            return None;
        }
        if name == ".gitignore" {
            return Some(Signal::Rescan);
        }
        let is_dir =
            matches!(kind, EventKind::Create(notify::event::CreateKind::Folder)) || path.is_dir();
        if self.ignores.ignored(path, is_dir) {
            return None;
        }
        // A new folder needs a watch of its own where each has one.
        let arrived = matches!(
            kind,
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
        );
        if !RECURSIVE && is_dir && arrived {
            return Some(Signal::Rescan);
        }
        Some(Signal::Changed)
    }
}

/// Watching a network share sees only this machine's writes, so there the
/// poll stays as it was.
#[cfg(target_os = "linux")]
fn network_fs(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `st` is a statfs to fill in.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    // NFS, SMB, CIFS, SMB2, FUSE (sshfs and the like), 9P (WSL's /mnt/c)
    const NETWORK: [u32; 6] = [
        0x6969,
        0x517B,
        0xFF53_4D42,
        0xFE53_4D42,
        0x6573_5546,
        0x0102_1997,
    ];
    NETWORK.contains(&(st.f_type as u32))
}

#[cfg(target_os = "macos")]
fn network_fs(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `st` is a statfs to fill in.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    // SAFETY: the kernel fills f_fstypename with a NUL-terminated name.
    let name = unsafe { std::ffi::CStr::from_ptr(st.f_fstypename.as_ptr()) };
    let name = name.to_string_lossy();
    ["nfs", "smbfs", "afpfs", "webdav", "macfuse", "osxfuse"]
        .iter()
        .any(|n| name.starts_with(n))
}

/// ReadDirectoryChangesW reports changes on SMB shares, so Windows watches
/// them too.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn network_fs(_dir: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, DataChange, RenameMode};

    fn repo(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arakun-git-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n*.log\n").unwrap();
        std::fs::write(dir.join("src/.gitignore"), "gen.rs\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        let ok = git::git(&dir).args(["init", "-q"]).status().unwrap();
        assert!(ok.success());
        // Canonical, as git reports it (/tmp is a link on macOS); without the
        // `\\?\` prefix Windows adds, which git cannot use.
        crate::platform::canonicalize(&dir).unwrap()
    }

    fn filter(dir: &Path) -> Filter {
        let (git_dir, common) = git_dirs(dir).unwrap();
        Filter {
            root: dir.to_path_buf(),
            git_dir,
            common: common.clone(),
            ignores: Tree::walk(dir, &common).unwrap().ignores,
        }
    }

    fn ev(kind: EventKind, paths: &[PathBuf]) -> notify::Event {
        let mut e = notify::Event::new(kind);
        for p in paths {
            e = e.add_path(p.clone());
        }
        e
    }

    const WRITE: EventKind = EventKind::Modify(ModifyKind::Data(DataChange::Any));

    #[test]
    fn walk_skips_ignored_folders_and_git() {
        let dir = repo("walk");
        let common = git_dirs(&dir).unwrap().1;
        let tree = Tree::walk(&dir, &common).unwrap();
        assert_eq!(tree.dirs, vec![dir.clone(), dir.join("src")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn work_tree_writes_count_unless_git_ignores_them() {
        let dir = repo("tree");
        let f = filter(&dir);
        let at = |p: &str| ev(WRITE, &[dir.join(p)]);
        assert_eq!(f.signal(&at("src/main.rs")), Some(Signal::Changed));
        assert_eq!(f.signal(&at("notes.txt")), Some(Signal::Changed));
        assert_eq!(f.signal(&at("target/debug/arakun")), None);
        assert_eq!(f.signal(&at("build.log")), None);
        assert_eq!(f.signal(&at("src/gen.rs")), None);
        // Only src/.gitignore names gen.rs.
        assert_eq!(f.signal(&at("gen.rs")), Some(Signal::Changed));
        assert_eq!(f.signal(&at(".gitignore")), Some(Signal::Rescan));
        // Reading a file is not a change.
        let read = ev(
            EventKind::Access(AccessKind::Any),
            &[dir.join("src/main.rs")],
        );
        assert_eq!(f.signal(&read), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn git_dir_counts_index_head_and_refs_but_not_locks() {
        let dir = repo("gitdir");
        let f = filter(&dir);
        let at = |p: &str| ev(WRITE, &[dir.join(".git").join(p)]);
        assert_eq!(f.signal(&at("index")), Some(Signal::Changed));
        assert_eq!(f.signal(&at("HEAD")), Some(Signal::Changed));
        assert_eq!(f.signal(&at("refs/heads/main")), Some(Signal::Changed));
        assert_eq!(f.signal(&at("packed-refs")), Some(Signal::Changed));
        assert_eq!(f.signal(&at("index.lock")), None);
        assert_eq!(f.signal(&at("refs/heads/main.lock")), None);
        assert_eq!(f.signal(&at("objects/ab/cdef")), None);
        assert_eq!(f.signal(&at("logs/HEAD")), None);
        assert_eq!(f.signal(&at("FETCH_HEAD")), None);
        // The lock renamed into place.
        let rename = ev(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[dir.join(".git/index.lock"), dir.join(".git/index")],
        );
        assert_eq!(f.signal(&rename), Some(Signal::Changed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_folder_rescans_where_each_folder_has_a_watch() {
        let dir = repo("folder");
        let f = filter(&dir);
        std::fs::create_dir(dir.join("lib")).unwrap();
        let made = ev(EventKind::Create(CreateKind::Folder), &[dir.join("lib")]);
        let want = if RECURSIVE {
            Signal::Changed
        } else {
            Signal::Rescan
        };
        assert_eq!(f.signal(&made), Some(want));
        let ignored = ev(
            EventKind::Create(CreateKind::Folder),
            &[dir.join("target/x")],
        );
        assert_eq!(f.signal(&ignored), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_worktree_watches_its_own_index_and_the_shared_refs() {
        let main = repo("linked");
        let run = |args: &[&str]| {
            let ok = git::git(&main)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap();
            assert!(ok.success());
        };
        run(&["add", "."]);
        run(&["commit", "-qm", "one"]);
        let wt = main.join("target/wt");
        run(&["worktree", "add", "-q", wt.to_str().unwrap()]);
        let f = filter(&wt);
        let own = f.git_dir.clone();
        assert_ne!(own, f.common);
        assert_eq!(
            f.signal(&ev(WRITE, &[own.join("index")])),
            Some(Signal::Changed)
        );
        assert_eq!(
            f.signal(&ev(WRITE, &[own.join("HEAD")])),
            Some(Signal::Changed)
        );
        let shared = f.common.join("refs/heads/x");
        assert_eq!(f.signal(&ev(WRITE, &[shared])), Some(Signal::Changed));
        // The main checkout's index is not this environment's.
        assert_eq!(f.signal(&ev(WRITE, &[f.common.join("index")])), None);
        let other = f.common.join("worktrees/other/index");
        assert_eq!(f.signal(&ev(WRITE, &[other])), None);
        let _ = std::fs::remove_dir_all(&main);
    }

    #[test]
    fn a_write_reaches_the_channel() {
        let dir = repo("live");
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let watch = GitWatch::start(&dir, tx).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() { }\n").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let got = loop {
            if let Ok(s) = rx.try_recv() {
                break Some(s);
            }
            if std::time::Instant::now() > deadline {
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(got, Some(Signal::Changed));
        assert!(watch.healthy());
        drop(watch);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
