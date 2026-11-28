//! Artifacts: pages an agent makes for you to look at, keep and share. An
//! artifact is one HTML file in the environment's `artifacts/` folder; the
//! Artifacts tab (`crate::artifacts_view`) lists and shows them.

use std::path::{Component, Path, PathBuf};

pub mod ask;
pub mod cli;
pub mod export;
pub mod kit;
pub mod list;
pub mod server;
pub mod starters;

/// The folder of an environment that holds its artifacts.
pub const DIR: &str = "artifacts";

/// The file `rel` of `root`, when it is one inside it: no `..`, no absolute
/// path, no hidden file, and no link that leads out of the folder. A page is
/// written by an agent, and what it names must not reach the rest of the disk.
pub fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    let path = Path::new(rel);
    let plain = !rel.is_empty()
        && path.components().all(|c| match c {
            Component::Normal(name) => !name.to_string_lossy().starts_with('.'),
            _ => false,
        });
    if !plain {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let file = root.join(path).canonicalize().ok()?;
    (file.starts_with(&root) && file.is_file()).then_some(file)
}

/// The address the app serves `file` at. `file` must lie in the `artifacts/`
/// folder of the environment `env`.
pub fn url(env: &Path, file: &Path) -> Result<String, String> {
    let dir = env.join(DIR);
    let not_inside = || format!("{} is not in {}", file.display(), dir.display());
    let root = dir.canonicalize().map_err(|_| not_inside())?;
    let file = file
        .canonicalize()
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let rel = file.strip_prefix(&root).map_err(|_| not_inside())?;
    let rel = rel.to_string_lossy().replace('\\', "/");
    inside(&root, &rel).ok_or_else(not_inside)?;
    server::url(&root, &rel)
}

/// An empty folder of its own for a test, removed when dropped.
#[cfg(test)]
pub(crate) struct Scratch(PathBuf);

#[cfg(test)]
impl Scratch {
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
pub(crate) fn scratch() -> Scratch {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    Scratch(crate::stored::tests::scratch(&format!("artifacts-{n}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_keeps_to_the_folder() {
        let tmp = crate::artifacts::scratch();
        let root = tmp.path().join("artifacts");
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(root.join("data/x.json"), "{}").unwrap();
        std::fs::write(root.join(".env"), "S").unwrap();
        std::fs::write(tmp.path().join("out.txt"), "o").unwrap();
        assert!(inside(&root, "data/x.json").is_some());
        for rel in [
            "",
            "../out.txt",
            "data/../../out.txt",
            "/etc/passwd",
            ".env",
            "data",
            "no.txt",
        ] {
            assert!(inside(&root, rel).is_none(), "{rel}");
        }
    }

    #[test]
    fn url_only_for_files_of_the_folder() {
        let tmp = crate::artifacts::scratch();
        let env = tmp.path();
        std::fs::create_dir_all(env.join("artifacts")).unwrap();
        std::fs::write(env.join("artifacts/a.html"), "").unwrap();
        std::fs::write(env.join("b.html"), "").unwrap();
        let address = url(env, &env.join("artifacts/a.html")).unwrap();
        assert!(address.starts_with("http://127.0.0.1:") && address.ends_with("/a.html"));
        assert!(url(env, &env.join("b.html")).is_err());
        assert!(url(env, &env.join("artifacts/missing.html")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn inside_follows_no_link_out() {
        let tmp = crate::artifacts::scratch();
        let root = tmp.path().join("artifacts");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(tmp.path().join("out.txt"), "o").unwrap();
        std::os::unix::fs::symlink(tmp.path().join("out.txt"), root.join("link.txt")).unwrap();
        assert!(inside(&root, "link.txt").is_none());
    }
}
