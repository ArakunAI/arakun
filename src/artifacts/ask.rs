//! What the Artifacts tab asks an agent for: the file a new artifact goes in,
//! and the prompt that starts its session.

use std::path::{Path, PathBuf};

/// A request for an agent session. `path` is relative to the environment.
pub enum Ask {
    New {
        path: PathBuf,
        words: String,
    },
    Change {
        path: PathBuf,
        words: String,
        /// The artifact that ships with Arakun it was copied from, when it was.
        copied_from: Option<String>,
    },
}

/// A file name from free text: its first five words, lowercase ASCII
/// letters and digits joined by `-`, at most 40 characters.
pub fn slug(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(5)
        .map(str::to_ascii_lowercase)
        .collect();
    let mut s = words.join("-");
    s.truncate(40);
    let s = s.trim_matches('-');
    if s.is_empty() {
        "artifact".into()
    } else {
        s.into()
    }
}

/// `dir/<base>.html`, or the first of `<base>-2.html`, `-3`… that is
/// neither on disk nor in `taken`: files already asked for whose agent has
/// not written them yet.
pub fn free_path_except(dir: &Path, base: &str, taken: &[PathBuf]) -> PathBuf {
    let free = |p: &PathBuf| !p.exists() && !taken.contains(p);
    std::iter::once(dir.join(format!("{base}.html")))
        .chain((2..).map(|n| dir.join(format!("{base}-{n}.html"))))
        .find(free)
        .expect("some number is free")
}

/// How the agent checks its work; the same for a new page and a changed one.
fn checks(path: &str) -> String {
    format!(
        "Check it with `arakun artifact check {path}`. Then look at it: \
         `arakun page open \"$(arakun artifact url {path})\"`, `arakun page screenshot` and \
         `arakun page console`, before you finish."
    )
}

/// The first prompt of the session. The arakun-artifacts skill carries the
/// how; this only says which file and what to check.
pub fn prompt(ask: &Ask) -> String {
    const HOW: &str = "Use the arakun-artifacts skill, or read `arakun artifact docs` if you \
                       don't have it.";
    match ask {
        Ask::New { path, words } => {
            let path = path.display().to_string();
            format!(
                "{words}\n\n{HOW} Write this as a new artifact, one HTML page, in {path}. {}",
                checks(&path)
            )
        }
        Ask::Change {
            path,
            words,
            copied_from,
        } => {
            let path = path.display().to_string();
            let mut p = format!(
                "{words}\n\n{HOW} Change the artifact in {path} in place and keep its file \
                 name. {}",
                checks(&path)
            );
            if let Some(name) = copied_from {
                p.push_str(&format!(
                    "\n\nIt is a copy of \"{name}\", an artifact that ships with Arakun."
                ));
            }
            p
        }
    }
}

/// The session's title: "Artifact: " and the first six words.
pub fn title(ask: &Ask) -> String {
    let (Ask::New { words, .. } | Ask::Change { words, .. }) = ask;
    let words: Vec<&str> = words.split_whitespace().take(6).collect();
    format!("Artifact: {}", words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_basic() {
        assert_eq!(
            slug("Our Deploy pipeline, as a diagram!"),
            "our-deploy-pipeline-as-a"
        );
        assert_eq!(slug("🙂 !!!"), "artifact");
        let long = slug(&"a".repeat(100));
        assert!(long.len() <= 40 && !long.ends_with('-'));
    }

    #[test]
    fn free_path_skips_files_and_requests() {
        let tmp = crate::artifacts::scratch();
        let dir = tmp.path();
        assert_eq!(free_path_except(dir, "flow", &[]), dir.join("flow.html"));
        std::fs::write(dir.join("flow.html"), "").unwrap();
        let asked = [dir.join("flow-2.html")];
        assert_eq!(
            free_path_except(dir, "flow", &asked),
            dir.join("flow-3.html")
        );
    }

    #[test]
    fn prompts_name_the_file_and_the_checks() {
        let new = Ask::New {
            path: "artifacts/flow.html".into(),
            words: "Show the deploy flow".into(),
        };
        let p = prompt(&new);
        assert!(p.starts_with("Show the deploy flow\n\n"));
        assert!(p.contains("new artifact, one HTML page, in artifacts/flow.html"));
        assert!(p.contains("arakun artifact check artifacts/flow.html"));
        assert!(p.contains("arakun artifact url artifacts/flow.html"));
        assert_eq!(title(&new), "Artifact: Show the deploy flow");

        let change = Ask::Change {
            path: "artifacts/hello.html".into(),
            words: "Make it blue".into(),
            copied_from: Some("Hello, artifact".into()),
        };
        let p = prompt(&change);
        assert!(p.contains("in place and keep its file name"));
        assert!(p.contains("a copy of \"Hello, artifact\""));
    }
}
