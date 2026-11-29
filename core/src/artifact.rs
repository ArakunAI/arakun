//! What makes a file an artifact: an HTML page in the `artifacts/` folder of
//! an environment. The app's Artifacts tab shows these pages; the chat offers
//! to open one when an agent writes it. A server lists and sends the files of
//! that folder ([`files`], [`read`]) so the app can show a server's
//! artifacts too.

use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The folder of an environment that holds its artifacts.
pub const DIR: &str = "artifacts";

/// Whether `file` is a page of `env`'s `artifacts/` folder: a visible
/// `.html` file right in it, as the Artifacts tab lists them. The file need
/// not exist yet.
pub fn is_page(env: &Path, file: &Path) -> bool {
    let Ok(rel) = file.strip_prefix(env.join(DIR)) else {
        return false;
    };
    let mut parts = rel.components();
    let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
        return false;
    };
    let name = Path::new(name);
    !name.to_string_lossy().starts_with('.')
        && name
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// The largest file of the folder that is sent to another machine: a page,
/// its data or a picture, not a video.
pub const MAX_SENT: u64 = crate::agent::attach::MAX_IMAGE_BYTES;

/// How far down the folder is looked at: a page, and the files in folders
/// beside it, two levels deep, as the Artifacts tab watches them.
const DEPTH: u8 = 2;

/// More files than a folder of pages should hold: the rest are not listed.
const MAX_LISTED: usize = 1000;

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

/// A file of an `artifacts/` folder, as a server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// Relative to the folder, with `/` between its parts.
    pub path: String,
    pub size: u64,
    /// Milliseconds since 1970, 0 when the system does not say.
    pub modified: u64,
}

/// The files of `env`'s `artifacts/` folder, by path, that are not hidden:
/// what the Artifacts tab shows and reloads on. A missing folder has none.
pub fn files(env: &Path) -> Vec<Listed> {
    fn walk(dir: &Path, prefix: &str, depth: u8, out: &mut Vec<Listed>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || out.len() >= MAX_LISTED {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = format!("{prefix}{name}");
            if meta.is_dir() {
                if depth > 0 {
                    walk(&entry.path(), &format!("{path}/"), depth - 1, out);
                }
            } else {
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64);
                out.push(Listed {
                    path,
                    size: meta.len(),
                    modified,
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(&env.join(DIR), "", DEPTH, &mut out);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// The bytes of `rel`, a file of `env`'s `artifacts/` folder, or why not.
pub fn read(env: &Path, rel: &str) -> Result<Vec<u8>, String> {
    let file =
        inside(&env.join(DIR), rel).ok_or_else(|| format!("{rel} is not a file of {DIR}/"))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > MAX_SENT {
        return Err(format!(
            "{rel} is larger than {} MB",
            MAX_SENT / (1024 * 1024)
        ));
    }
    std::fs::read(&file).map_err(|e| format!("{rel}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_keeps_to_the_folder() {
        let tmp = crate::stored::tests::scratch("artifact-inside");
        let root = tmp.join("artifacts");
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(root.join("data/x.json"), "{}").unwrap();
        std::fs::write(root.join(".env"), "S").unwrap();
        std::fs::write(tmp.join("out.txt"), "o").unwrap();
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
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[cfg(unix)]
    #[test]
    fn inside_follows_no_link_out() {
        let tmp = crate::stored::tests::scratch("artifact-link");
        let root = tmp.join("artifacts");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(tmp.join("out.txt"), "o").unwrap();
        std::os::unix::fs::symlink(tmp.join("out.txt"), root.join("link.txt")).unwrap();
        assert!(inside(&root, "link.txt").is_none());
        assert!(read(&tmp, "link.txt").is_err());
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn files_lists_the_folder_two_levels_down() {
        let env = crate::stored::tests::scratch("artifact-files");
        let dir = env.join(DIR);
        std::fs::create_dir_all(dir.join("data/a/b")).unwrap();
        std::fs::write(dir.join("flow.html"), "<p>").unwrap();
        std::fs::write(dir.join("data/x.json"), "{}").unwrap();
        std::fs::write(dir.join("data/a/y.json"), "{}").unwrap();
        std::fs::write(dir.join("data/a/b/deep.json"), "{}").unwrap();
        std::fs::write(dir.join(".draft.html"), "").unwrap();
        std::fs::write(env.join("README.md"), "").unwrap();
        let paths: Vec<String> = files(&env).into_iter().map(|f| f.path).collect();
        assert_eq!(paths, ["data/a/y.json", "data/x.json", "flow.html"]);
        assert_eq!(files(&env)[2].size, 3);
        assert!(files(&env.join("none")).is_empty());
        assert_eq!(read(&env, "data/x.json").unwrap(), b"{}");
        assert!(read(&env, "../README.md").is_err());
        assert!(read(&env, ".draft.html").is_err());
        let _ = std::fs::remove_dir_all(env);
    }

    #[test]
    fn only_html_in_the_folder_is_a_page() {
        let env = Path::new("/p/env");
        assert!(is_page(env, Path::new("/p/env/artifacts/flow.html")));
        assert!(is_page(env, Path::new("/p/env/artifacts/Slides.HTML")));
        for file in [
            "/p/env/flow.html",
            "/p/env/artifacts/data.json",
            "/p/env/artifacts",
            "/p/env/artifacts/../flow.html",
            "/p/env/artifacts/.draft.html",
            "/p/env/artifacts/deck/slides.html",
            "/p/other/artifacts/flow.html",
        ] {
            assert!(!is_page(env, Path::new(file)), "{file}");
        }
    }
}
