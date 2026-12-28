//! Frees build output: the folders git ignores that a build or a package
//! manager makes again, such as `target` and `node_modules`. The environment
//! itself stays. Off until the user picks a number of days in Settings >
//! Branches; the shell (`shell::cleanup`) picks the environments.

use std::path::{Path, PathBuf};

use super::rules::REBUILDABLE;
use super::size;
use crate::git;

/// The choices Settings offers, in days; 0 is off.
pub const CHOICES: [u8; 4] = [0, 3, 7, 14];

/// Days an environment must sit unused before its build output goes; `None`
/// when off.
pub fn days() -> Option<u8> {
    crate::settings::read(|s| s.branches.free_build_output)
}

/// Frees build output after `days`, or never with 0.
pub fn set_days(days: u8) {
    crate::settings::change(|s| s.branches.free_build_output = (days > 0).then_some(days));
}

/// The build output in `dir` with its size on disk. Slow: runs git and reads
/// every folder it found.
pub fn found(dir: &Path) -> Vec<(PathBuf, u64)> {
    folders(dir)
        .into_iter()
        .map(|path| {
            let size = size::on_disk(&path);
            (path, size)
        })
        .collect()
}

/// Deletes the build output in `dir` and returns the bytes that gave back.
/// Slow, like [`found`].
pub fn free(dir: &Path) -> u64 {
    found(dir)
        .into_iter()
        .map(|(path, size)| {
            // Removes a link itself, not what it points to.
            if let Err(e) = std::fs::remove_dir_all(&path) {
                eprintln!("arakun: could not delete all of {}: {e}", path.display());
            }
            size.saturating_sub(size::on_disk(&path))
        })
        .sum()
}

/// The real path of every worktree of the repository at `dir`; None when git
/// can't say or one can't be looked up, as it may be in a folder that would go.
///
/// Compare them only with paths from `fs::canonicalize`, as these are. On
/// Windows `platform::canonicalize` keeps the `\\?\` prefix of a long path
/// only, so a worktree deep in a folder would not match that folder.
pub(super) fn real_worktrees(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut real = Vec::new();
    for worktree in git::worktree_paths(dir).ok()? {
        match worktree.canonicalize() {
            Ok(path) => real.push(path),
            // Its folder is gone, and nothing in it can be lost.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(real)
}

/// The folders, and links in the place of one, that may go. Empty when git
/// can't say.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ];
    let (Ok(listed), Some(worktrees), Ok(root)) = (
        git::read(dir, &args),
        real_worktrees(dir),
        dir.canonicalize(),
    ) else {
        return Vec::new();
    };
    listed
        .split('\0')
        .filter(|entry| {
            let path = entry.trim_end_matches('/');
            REBUILDABLE.contains(&path.rsplit('/').next().unwrap_or(path))
        })
        // Git also lists a folder that is not ignored when all that is in it
        // is, such as a `venv` with only an ignored `.env`.
        .filter(|entry| git::read(dir, &["check-ignore", "-q", "--", entry]).is_ok())
        .map(|entry| dir.join(entry.trim_end_matches('/')))
        .filter(|path| {
            let Ok(meta) = path.symlink_metadata() else {
                return false;
            };
            if meta.is_symlink() {
                return true;
            }
            // Git does not say that a worktree is in an ignored folder.
            meta.is_dir()
                && path.canonicalize().is_ok_and(|real| {
                    real.starts_with(&root) && !worktrees.iter().any(|w| w.starts_with(&real))
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository on `main` that ignores what `ignore` says, in a temp
    /// folder of its own that goes with it.
    struct Repo {
        root: PathBuf,
        dir: PathBuf,
    }

    impl Repo {
        fn new(name: &str, ignore: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("arakun-build-output-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let dir = root.join("repo");
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo { root, dir };
            repo.git(&["init", "-q", "-b", "main"]);
            repo.git(&["config", "user.email", "t@example.com"]);
            repo.git(&["config", "user.name", "t"]);
            repo.write(".gitignore", ignore);
            repo.git(&["add", ".gitignore"]);
            repo.git(&["commit", "-q", "-m", "one"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            let out = crate::git::git(&self.dir).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}");
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn has(&self, path: &str) -> bool {
            self.dir.join(path).symlink_metadata().is_ok()
        }

        /// What [`found`] lists, relative and sorted.
        fn found(&self) -> Vec<String> {
            let mut names: Vec<String> = found(&self.dir)
                .into_iter()
                .map(|(path, _)| {
                    let path = path.strip_prefix(&self.dir).unwrap();
                    path.to_string_lossy().replace('\\', "/")
                })
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn frees_ignored_build_folders_and_says_how_much() {
        let repo = Repo::new("frees", "target/\nnode_modules/\n.env\nnotes/\n");
        repo.write("target/debug/bin", &"x".repeat(200_000));
        repo.write("web/node_modules/pkg/index.js", "x");
        repo.write(".env", "TOKEN=1");
        repo.write("notes/plan.md", "mine");
        repo.write("web/new.js", "not committed");
        assert_eq!(repo.found(), ["target", "web/node_modules"]);
        assert!(found(&repo.dir).iter().all(|(_, size)| *size > 0));

        assert!(free(&repo.dir) >= 200_000);
        assert!(!repo.has("target") && !repo.has("web/node_modules"));
        for kept in [".env", "notes/plan.md", "web/new.js", ".gitignore"] {
            assert!(repo.has(kept), "{kept}");
        }
        assert_eq!(free(&repo.dir), 0);
    }

    #[test]
    fn a_folder_git_does_not_ignore_stays() {
        let repo = Repo::new("tracked", "node_modules/\n");
        repo.write("target/tracked.rs", "x");
        repo.git(&["add", "target"]);
        repo.git(&["commit", "-q", "-m", "two"]);
        repo.write("build/untracked.rs", "x");
        assert!(repo.found().is_empty());
        assert_eq!(free(&repo.dir), 0);
        assert!(repo.has("target/tracked.rs") && repo.has("build/untracked.rs"));
    }

    /// Git lists a folder when all that is in it is ignored, also when the
    /// folder is not.
    #[test]
    fn a_folder_that_only_holds_ignored_files_stays() {
        let repo = Repo::new("holds", ".env\n");
        repo.write("venv/.env", "TOKEN=1");
        assert!(repo.found().is_empty());
        assert_eq!(free(&repo.dir), 0);
        assert!(repo.has("venv/.env"));
    }

    #[test]
    fn an_ignored_folder_with_a_committed_file_stays() {
        let repo = Repo::new("committed", "dist/\n");
        repo.write("dist/kept.js", "x");
        repo.git(&["add", "-f", "dist/kept.js"]);
        repo.git(&["commit", "-q", "-m", "two"]);
        repo.write("dist/made.js", "x");
        assert!(repo.found().is_empty());
        assert_eq!(free(&repo.dir), 0);
        assert!(repo.has("dist/kept.js") && repo.has("dist/made.js"));
    }

    #[test]
    fn a_folder_with_an_environment_in_it_stays() {
        let repo = Repo::new("nested", "target/\nout/\n");
        repo.git(&["worktree", "add", "-q", "-b", "env", "target/env"]);
        repo.write("target/env/new.rs", "not committed");
        repo.write("out/made", "x");
        assert_eq!(repo.found(), ["out"]);
        assert!(free(&repo.dir) > 0);
        assert!(repo.has("target/env/new.rs"));

        // Git calls its record prunable then, but the files are still there.
        std::fs::remove_file(repo.dir.join("target/env/.git")).unwrap();
        assert_eq!(free(&repo.dir), 0);
        assert!(repo.has("target/env/new.rs"));
    }

    #[test]
    fn a_folder_an_environment_is_gone_from_goes() {
        let repo = Repo::new("gone", "target/\n");
        repo.git(&["worktree", "add", "-q", "-b", "env", "target/env"]);
        std::fs::remove_dir_all(repo.dir.join("target/env")).unwrap();
        repo.write("target/bin", "x");
        assert_eq!(repo.found(), ["target"]);
    }

    /// It may be in a folder that would go.
    #[cfg(unix)]
    #[test]
    fn nothing_goes_when_an_environment_can_not_be_looked_up() {
        use std::os::unix::fs::PermissionsExt as _;
        let repo = Repo::new("closed", "target/\n");
        let closed = repo.root.join("closed");
        std::fs::create_dir(&closed).unwrap();
        repo.git(&["worktree", "add", "-q", "-b", "env", "../closed/env"]);
        repo.write("target/bin", "x");
        let mode = |mode| {
            std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);
        // Root reads it anyway.
        let looked_up = closed.join("env").canonicalize().is_ok();
        let found = repo.found();
        mode(0o755);
        assert_eq!(found.is_empty(), !looked_up);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_goes_and_what_it_points_to_stays() {
        let repo = Repo::new("link", "node_modules\ntarget/\n");
        let outside = repo.root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("pkg.js"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, repo.dir.join("node_modules")).unwrap();
        repo.write("target/bin", "x");
        std::os::unix::fs::symlink(&outside, repo.dir.join("target/linked")).unwrap();
        assert_eq!(repo.found(), ["node_modules", "target"]);

        free(&repo.dir);
        assert!(!repo.has("node_modules") && !repo.has("target"));
        assert!(outside.join("pkg.js").exists());
    }

    #[test]
    fn nothing_goes_where_git_can_not_say() {
        let dir =
            std::env::temp_dir().join(format!("arakun-build-output-no-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("target")).unwrap();
        assert!(found(&dir).is_empty());
        assert_eq!(free(&dir), 0);
        assert!(dir.join("target").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
