//! What removed environments leave behind: git's records of folders that are
//! gone, folders under the workspaces folder that git no longer lists, and the
//! checkpoints and history of environments that no longer exist.
//!
//! A leftover folder goes by itself only when all it holds is build output
//! nobody touched for a day. Arakun can't tell whose any other file is, so a
//! folder with one is only reported.

use std::ffi::OsStr;
use std::fs::Metadata;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use super::rules::expendable;
use super::size;
use crate::git;
use crate::housekeep::DAY;
use crate::platform::canonicalize;
use crate::t;
use crate::vcs::{checkpoint, history};

/// A folder among a project's environments that git has no worktree for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    /// Bytes on disk.
    pub size: u64,
    /// Nothing but build output and system junk is in it.
    pub only_build_output: bool,
}

/// The folder the environments of the project called `name` are made in. None
/// for a name that would lead to another folder, such as `..`.
pub fn folder_of(name: &str) -> Option<PathBuf> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Some(crate::model::workspaces_root().join(name)),
        _ => None,
    }
}

/// The leftover folders in `folder` ([`folder_of`]) of the project whose
/// repository is at `repo`. Removes nothing. Slow: reads every file's size.
pub fn survey(repo: &Path, folder: &Path) -> Vec<Leftover> {
    leftovers(repo, folder)
        .into_iter()
        .map(|path| Leftover {
            size: size::on_disk(&path),
            only_build_output: only_build_output(&path),
            path,
        })
        .collect()
}

/// The folders right in `folder` that git has no worktree in. Empty when git
/// or the file system can't say.
fn leftovers(repo: &Path, folder: &Path) -> Vec<PathBuf> {
    // A checkout can be where the environments would go, when a project was
    // cloned into the workspaces folder. Its own folders are not leftovers.
    if !is_folder(folder) || exists(&folder.join(".git")) {
        return Vec::new();
    }
    let (Ok(real), Ok(listed), Ok(entries)) = (
        canonicalize(folder),
        git::worktree_paths(repo),
        std::fs::read_dir(folder),
    ) else {
        return Vec::new();
    };
    // Git lists real paths, and with forward slashes on Windows.
    let listed: Vec<PathBuf> = listed
        .into_iter()
        .map(|p| canonicalize(&p).unwrap_or(p))
        .collect();
    if listed.iter().any(|w| real.starts_with(w)) {
        return Vec::new();
    }
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            let real = real.join(e.file_name());
            // A branch with a slash can put an environment one folder deeper.
            !listed.iter().any(|w| w.starts_with(&real))
        })
        .map(|e| e.path())
        .filter(|p| is_folder(p) && !is_worktree(p))
        .collect();
    found.sort();
    found
}

/// Whether `path` is a folder itself, not a link to one.
fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether something is at `path`; a link that leads nowhere is something.
fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Whether some repository has a worktree at `dir`: two projects of the same
/// name make their environments in one folder.
fn is_worktree(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(".git")).is_ok_and(|text| {
        text.trim()
            .strip_prefix("gitdir: ")
            .is_some_and(|git_dir| dir.join(git_dir).exists())
    })
}

/// Whether `dir` holds only build folders and system junk, with no repository
/// anywhere in them: an editable Python package is a clone in `.venv/src`.
fn only_build_output(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let name = entry.file_name();
        let (Some(name), Ok(kind)) = (name.to_str(), entry.file_type()) else {
            return false;
        };
        let expendable = if kind.is_dir() {
            expendable(&format!("{name}/"))
        } else {
            kind.is_file() && expendable(name)
        };
        if !expendable {
            return false;
        }
    }
    all_below(dir, &|name, _| name != ".git")
}

/// Whether nothing in `dir` changed for a day before `now`. An environment
/// that is being made right now is newer than that.
fn unchanged_for_a_day(dir: &Path, now: SystemTime) -> bool {
    let old = |meta: &Metadata| {
        meta.modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|since| since >= DAY)
    };
    std::fs::symlink_metadata(dir).is_ok_and(|m| old(&m)) && all_below(dir, &|_, meta| old(meta))
}

/// Whether `ok` holds for everything below `dir`, by name and metadata. Does
/// not follow links. False when something can't be read.
fn all_below(dir: &Path, ok: &impl Fn(&OsStr, &Metadata) -> bool) -> bool {
    let Ok(mut entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.all(|entry| {
        let Ok(entry) = entry else { return false };
        // `DirEntry::metadata` does not follow a link.
        let Ok(meta) = entry.metadata() else {
            return false;
        };
        ok(&entry.file_name(), &meta) && (!meta.is_dir() || all_below(&entry.path(), ok))
    })
}

/// The daily pass over one project: drops git's records of folders that are
/// gone, removes the leftover folders that hold only build output and did not
/// change for a day before `now`, and forgets the checkpoints and history of
/// environments that are gone. Returns the folders it removed.
pub fn sweep(repo: &Path, folder: Option<&Path>, now: SystemTime) -> Vec<Leftover> {
    if let Err(e) = git::prune_worktrees(repo) {
        eprintln!(
            "arakun: could not clear git's records of removed environments in {}: {e}",
            repo.display()
        );
        return Vec::new();
    }
    let removed = folder.map_or_else(Vec::new, |folder| remove(repo, folder, now));
    forget_gone(repo);
    removed
}

fn remove(repo: &Path, folder: &Path, now: SystemTime) -> Vec<Leftover> {
    let mut found = survey(repo, folder);
    found.retain(|l| {
        // Asked last: a file that came since the survey changed its folder.
        if !l.only_build_output || !unchanged_for_a_day(&l.path, now) {
            return false;
        }
        // Does not follow links.
        let gone = std::fs::remove_dir_all(&l.path);
        if let Err(e) = &gone {
            eprintln!(
                "arakun: could not remove the leftover folder {}: {e}",
                l.path.display()
            );
        }
        gone.is_ok()
    });
    found
}

/// Removes the leftover folder at `path` in `folder` for a person who asked,
/// so without the wait of the daily pass, and returns the bytes that gave
/// back. Fails when it is no leftover folder or holds more than build output.
pub fn remove_asked(repo: &Path, folder: &Path, path: &Path) -> anyhow::Result<u64> {
    let listed = leftovers(repo, folder).iter().any(|l| l == path);
    anyhow::ensure!(listed, t!("cleanup-failed-gone"));
    anyhow::ensure!(only_build_output(path), t!("cleanup-leftover-files"));
    let size = size::on_disk(path);
    // Does not follow links.
    std::fs::remove_dir_all(path)?;
    Ok(size)
}

/// Forgets the checkpoints and history of environments git has no record of.
fn forget_gone(repo: &Path) {
    // Listed before the environments that exist, so one made in between is
    // not taken for gone.
    let mut names = checkpoint::environments(repo);
    names.extend(history::environments(repo));
    names.sort();
    names.dedup();
    let Some(existing) = checkpoint::existing(repo) else {
        return;
    };
    for name in names.iter().filter(|n| !existing.contains(*n)) {
        checkpoint::forget(repo, name);
        history::forget(repo, name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::{Kind, Meta};

    /// A repository and the folder its environments are in, in a temp folder
    /// of their own.
    struct Project {
        root: PathBuf,
        repo: PathBuf,
        folder: PathBuf,
    }

    impl Project {
        fn new(name: &str) -> Project {
            let root =
                std::env::temp_dir().join(format!("arakun-strays-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let p = Project {
                repo: root.join("repo"),
                folder: root.join("workspaces/repo"),
                root,
            };
            std::fs::create_dir_all(&p.repo).unwrap();
            std::fs::create_dir_all(&p.folder).unwrap();
            init(&p.repo);
            p
        }

        fn git(&self, args: &[&str]) {
            git_in(&self.repo, args);
        }

        fn env(&self, name: &str) -> PathBuf {
            let dir = self.folder.join(name);
            let branch = name.replace('/', "-");
            self.git(&[
                "worktree",
                "add",
                "-q",
                "-b",
                &branch,
                dir.to_str().unwrap(),
            ]);
            dir
        }

        /// Writes a file at `path` under the environments' folder.
        fn file(&self, path: &str) -> PathBuf {
            let path = self.folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, vec![1u8; 10_000]).unwrap();
            path
        }

        /// The names of the leftover folders, and whether each holds only
        /// build output.
        fn survey(&self) -> Vec<(String, bool)> {
            survey(&self.repo, &self.folder)
                .into_iter()
                .map(|l| (crate::model::dir_name(&l.path), l.only_build_output))
                .collect()
        }

        /// The names of the folders the pass removes `days` from now.
        fn sweep_in(&self, days: u32) -> Vec<String> {
            sweep(
                &self.repo,
                Some(&self.folder),
                SystemTime::now() + days * DAY,
            )
            .into_iter()
            .map(|l| crate::model::dir_name(&l.path))
            .collect()
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn git_in(dir: &Path, args: &[&str]) {
        let out = git::git(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init(dir: &Path) {
        git_in(dir, &["init", "-q", "-b", "main"]);
        git_in(dir, &["config", "user.email", "t@example.com"]);
        git_in(dir, &["config", "user.name", "t"]);
        git_in(dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
    }

    fn only(name: &str) -> Vec<(String, bool)> {
        vec![(name.to_string(), true)]
    }

    #[test]
    fn a_folder_of_build_output_is_reported_and_goes_after_a_day() {
        let p = Project::new("build");
        p.file("env-old/target/debug/bin");
        p.file("env-old/node_modules/a/index.js");
        p.file("env-old/.DS_Store");
        let found = survey(&p.repo, &p.folder);
        assert_eq!(p.survey(), only("env-old"));
        assert!(found[0].size >= 30_000, "{}", found[0].size);
        assert_eq!(found[0].path, p.folder.join("env-old"));
        let gone = sweep(&p.repo, Some(&p.folder), SystemTime::now() + 2 * DAY);
        assert_eq!(gone, found);
        assert!(!p.folder.join("env-old").exists());
        assert!(p.folder.exists());
    }

    #[test]
    fn a_folder_with_any_other_file_is_reported_and_never_goes() {
        let p = Project::new("files");
        p.file("env-notes/target/bin");
        p.file("env-notes/notes.md");
        p.file("env-src/src/main.rs");
        // A file is not a build folder because it is called as one.
        p.file("env-target/target");
        assert_eq!(
            sorted(p.survey()),
            [
                ("env-notes".to_string(), false),
                ("env-src".to_string(), false),
                ("env-target".to_string(), false),
            ]
        );
        assert!(p.sweep_in(400).is_empty());
        assert!(p.folder.join("env-notes/target/bin").exists());
        assert!(p.folder.join("env-src/src/main.rs").exists());
        assert!(p.folder.join("env-target/target").exists());
    }

    #[test]
    fn a_folder_goes_at_once_when_a_person_asks_unless_it_holds_files() {
        let p = Project::new("asked");
        p.file("env-new/target/bin");
        p.file("env-notes/target/bin");
        p.file("env-notes/notes.md");
        let env = p.env("env-plain");
        std::fs::create_dir_all(env.join("target")).unwrap();
        let ask = |path: &Path| remove_asked(&p.repo, &p.folder, path);
        assert!(ask(&p.folder.join("env-new")).unwrap() >= 10_000);
        assert!(!p.folder.join("env-new").exists());
        for kept in [&p.folder.join("env-notes"), &env, &p.repo, &p.folder] {
            assert!(ask(kept).is_err(), "{kept:?}");
            assert!(kept.exists());
        }
        assert!(ask(&p.folder.join("env-new")).is_err(), "gone already");
    }

    fn sorted(mut all: Vec<(String, bool)>) -> Vec<(String, bool)> {
        all.sort();
        all
    }

    #[test]
    fn a_folder_that_changed_within_a_day_stays() {
        let p = Project::new("recent");
        // As a new environment looks before git has its record, or a build
        // that still runs in a removed one.
        p.file("env-new/node_modules/a/index.js");
        std::fs::create_dir(p.folder.join("env-empty")).unwrap();
        assert!(p.sweep_in(0).is_empty());
        assert!(p.folder.join("env-new").exists());
        assert!(p.folder.join("env-empty").exists());
        // One new file deep in a folder that is otherwise old.
        let deep = p.file("env-new/node_modules/a/b/c/new.js");
        let f = std::fs::File::options().write(true).open(&deep).unwrap();
        f.set_modified(SystemTime::now() + 2 * DAY).unwrap();
        assert_eq!(p.sweep_in(2), ["env-empty"]);
        assert!(deep.exists());
        assert_eq!(p.sweep_in(4), ["env-new"]);
    }

    #[test]
    fn environments_are_not_leftovers() {
        let p = Project::new("listed");
        let plain = p.env("env-plain");
        std::fs::create_dir_all(plain.join("target")).unwrap();
        // One folder deeper, as a server makes a branch with a slash.
        p.env("env/nested");
        let locked = p.env("env-locked");
        p.git(&["worktree", "lock", locked.to_str().unwrap()]);
        assert_eq!(p.survey(), []);
        assert!(p.sweep_in(400).is_empty());
        assert!(plain.exists() && locked.exists());
        assert!(p.folder.join("env/nested").exists());

        // Git calls these prunable or keeps them by their lock, and either way
        // still lists them: not leftovers until the record goes.
        std::fs::remove_file(plain.join(".git")).unwrap();
        std::fs::remove_file(locked.join(".git")).unwrap();
        std::fs::create_dir_all(locked.join("target")).unwrap();
        assert_eq!(p.survey(), []);
        // The sweep drops the record of the first, and keeps the locked one.
        p.sweep_in(400);
        assert_eq!(p.survey(), []);
        assert!(locked.exists() && !plain.exists());
    }

    #[test]
    fn another_repository_in_the_folder_is_left_alone() {
        let p = Project::new("other");
        // Another project of the same name makes its environments here too.
        let other = p.root.join("elsewhere/repo");
        std::fs::create_dir_all(&other).unwrap();
        init(&other);
        let theirs = p.folder.join("env-theirs");
        git_in(
            &other,
            &["worktree", "add", "-q", "-b", "x", theirs.to_str().unwrap()],
        );
        assert_eq!(p.survey(), []);
        // A repository of its own is not known to anyone here, so it shows.
        let clone = p.folder.join("clone");
        std::fs::create_dir_all(&clone).unwrap();
        init(&clone);
        // So does one inside a build folder, such as an editable Python
        // package in `.venv/src`.
        let package = p.folder.join("env-python/.venv/src/package");
        std::fs::create_dir_all(&package).unwrap();
        init(&package);
        assert_eq!(
            sorted(p.survey()),
            [
                ("clone".to_string(), false),
                ("env-python".to_string(), false)
            ]
        );
        assert!(p.sweep_in(400).is_empty());
        assert!(theirs.exists() && clone.exists() && package.exists());
    }

    #[test]
    fn a_checkout_in_the_place_of_the_folder_is_left_alone() {
        let p = Project::new("inside");
        // The project itself was cloned into the workspaces folder, so its
        // own folders are where its environments would be.
        std::fs::create_dir_all(p.repo.join("web/dist")).unwrap();
        assert_eq!(survey(&p.repo, &p.repo), []);
        assert_eq!(survey(&p.repo, &p.repo.join("web")), []);
        // Another project's repository is there.
        init(&p.folder);
        p.file("web/dist/index.js");
        assert_eq!(p.survey(), []);
        assert!(p.sweep_in(400).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_followed_or_removed() {
        use std::os::unix::fs::symlink;
        let p = Project::new("links");
        let outside = p.root.join("outside");
        std::fs::create_dir_all(outside.join("target")).unwrap();
        std::fs::write(outside.join("target/bin"), "x").unwrap();
        // The folder is a link.
        symlink(&outside, p.folder.join("env-link")).unwrap();
        // Its build folder is a link.
        std::fs::create_dir(p.folder.join("env-shared")).unwrap();
        symlink(outside.join("target"), p.folder.join("env-shared/target")).unwrap();
        // A link inside build output goes, what it leads to stays.
        p.file("env-inner/node_modules/a.js");
        symlink(&outside, p.folder.join("env-inner/node_modules/linked")).unwrap();
        assert_eq!(
            sorted(p.survey()),
            [
                ("env-inner".to_string(), true),
                ("env-shared".to_string(), false)
            ]
        );
        assert_eq!(p.sweep_in(2), ["env-inner"]);
        assert!(p.folder.join("env-link").is_symlink());
        assert!(p.folder.join("env-shared/target").is_symlink());
        assert!(outside.join("target/bin").exists());

        // The environments' folder itself is a link.
        std::fs::create_dir_all(outside.join("dist")).unwrap();
        let linked = p.root.join("workspaces/linked");
        std::fs::create_dir_all(p.root.join("real/env-a/dist")).unwrap();
        symlink(p.root.join("real"), &linked).unwrap();
        assert_eq!(survey(&p.repo, &linked), []);
    }

    #[test]
    fn nothing_goes_when_git_can_not_say() {
        let p = Project::new("no-git");
        p.file("env-old/target/bin");
        let missing = p.root.join("missing");
        assert_eq!(survey(&missing, &p.folder), []);
        let now = SystemTime::now() + 400 * DAY;
        assert_eq!(sweep(&missing, Some(&p.folder), now), []);
        assert!(p.folder.join("env-old/target/bin").exists());
    }

    #[test]
    fn checkpoints_and_history_go_with_the_environment() {
        let p = Project::new("checkpoints");
        let (kept, gone) = (p.env("env-kept"), p.env("env-gone"));
        let named = Meta {
            kind: Kind::Named,
            session: None,
            turn: None,
            name: Some("one".into()),
        };
        for dir in [&p.repo, &kept, &gone] {
            checkpoint::take(dir, &named).unwrap();
            std::fs::write(dir.join("new.txt"), "n").unwrap();
            let after = checkpoint::take(dir, &named).unwrap();
            history::record_outside(dir, &after);
            // Leaves a file for the environment, as an open turn does.
            history::open_turn(dir, None, None);
        }
        let all = ["env-gone", "env-kept", "main"];
        assert_eq!(checkpoint::environments(&p.repo), all);
        assert_eq!(history::environments(&p.repo), all);
        // Still there, so nothing is forgotten.
        sweep(&p.repo, Some(&p.folder), SystemTime::now());
        assert_eq!(checkpoint::environments(&p.repo), all);
        // Removed outside Arakun; a project without a folder is swept too.
        std::fs::remove_dir_all(&gone).unwrap();
        sweep(&p.repo, None, SystemTime::now());
        assert_eq!(checkpoint::environments(&p.repo), all[1..]);
        assert_eq!(history::environments(&p.repo), all[1..]);
        assert!(git::worktree_paths(&p.repo).unwrap().len() == 2);
    }

    #[test]
    fn a_project_name_leads_to_one_folder_of_the_workspaces() {
        let root = crate::model::workspaces_root();
        assert_eq!(folder_of("arakun"), Some(root.join("arakun")));
        for name in ["", ".", "..", "../x", "a/b", "/etc"] {
            assert_eq!(folder_of(name), None, "{name}");
        }
    }
}
