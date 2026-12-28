//! Which files git ignores a folder can lose without a word.

use std::path::Path;

/// Ignored folders a build or package manager makes again, so losing them is
/// fine. Anything else ignored, like a `.env`, keeps the environment.
pub const REBUILDABLE: &[&str] = &[
    "target",
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".turbo",
    ".cache",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".gradle",
];

/// Files the system leaves behind that nobody misses.
const JUNK: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

/// Whether one line of `git ls-files --others --ignored --directory` is safe
/// to lose: a whole rebuildable folder, or system junk.
pub fn expendable(entry: &str) -> bool {
    let (path, is_dir) = match entry.strip_suffix('/') {
        Some(dir) => (dir, true),
        None => (entry, false),
    };
    let name = path.rsplit('/').next().unwrap_or(path);
    if is_dir {
        REBUILDABLE.contains(&name)
    } else {
        JUNK.contains(&name) || name.ends_with(".pyc")
    }
}

/// `git worktree remove` deletes ignored files without a word, and
/// `git status` never lists them, so ask for them on their own. `--directory`
/// lists an ignored folder once instead of every file in it.
pub fn ignored_files_kept(dir: &Path) -> bool {
    let args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "-z",
    ];
    match crate::git::read(dir, &args) {
        Ok(out) => out.split('\0').any(|e| !e.is_empty() && !expendable(e)),
        // Can't tell: keep it.
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_build_output_and_junk_may_be_lost() {
        for e in [
            "target/",
            "web/node_modules/",
            "a/b/__pycache__/",
            ".DS_Store",
            "src/.DS_Store",
            "x/y.pyc",
        ] {
            assert!(expendable(e), "{e}");
        }
        // A file named like a build folder is not one.
        for e in [
            ".env",
            "notes.md",
            "config/local.toml",
            "target",
            "secrets/",
        ] {
            assert!(!expendable(e), "{e}");
        }
    }

    #[test]
    fn an_ignored_file_keeps_the_environment() {
        let dir = std::env::temp_dir().join(format!("arakun-cleanup-ign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = crate::git::git(&dir)
            .args(["init", "-q", "-b", "main"])
            .output()
            .unwrap();
        assert!(out.status.success());
        std::fs::write(dir.join(".gitignore"), "target/\n.env\n").unwrap();
        assert!(!ignored_files_kept(&dir));
        std::fs::create_dir_all(dir.join("target/debug")).unwrap();
        std::fs::write(dir.join("target/debug/app"), "bin").unwrap();
        std::fs::write(dir.join(".DS_Store"), "").unwrap();
        assert!(!ignored_files_kept(&dir));
        std::fs::write(dir.join(".env"), "TOKEN=1").unwrap();
        assert!(ignored_files_kept(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
