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

/// How the agent makes the page and checks it. A server has neither the
/// skill nor the `arakun artifact` commands: the app shows the page from a
/// copy, so the page must need nothing but its own folder.
fn how(path: &str, on_server: bool) -> (&'static str, String) {
    if on_server {
        (
            "This machine has no `arakun` command. Make it one self-contained HTML page: its \
             styles, scripts and data in the page or in files beside it in artifacts/, and \
             nothing else from this machine.",
            "Open it in no browser; the person looks at it in Arakun's Artifacts tab.".into(),
        )
    } else {
        (
            "Use the arakun-artifacts skill, or read `arakun artifact docs` if you don't have it.",
            checks(path),
        )
    }
}

/// The first prompt of the session. The arakun-artifacts skill carries the
/// how; this only says which file and what to check. `on_server`: the
/// session runs on a server, which has no `arakun` commands.
pub fn prompt(ask: &Ask, on_server: bool) -> String {
    match ask {
        Ask::New { path, words } => {
            let path = path.display().to_string();
            let (how, checks) = how(&path, on_server);
            format!(
                "{words}\n\n{how} Write this as a new artifact, one HTML page, in {path}. {checks}"
            )
        }
        Ask::Change {
            path,
            words,
            copied_from,
        } => {
            let path = path.display().to_string();
            let (how, checks) = how(&path, on_server);
            let mut p = format!(
                "{words}\n\n{how} Change the artifact in {path} in place and keep its file \
                 name. {checks}"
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
        let p = prompt(&new, false);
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
        let p = prompt(&change, false);
        assert!(p.contains("in place and keep its file name"));
        assert!(p.contains("a copy of \"Hello, artifact\""));
    }

    #[test]
    fn a_server_is_asked_for_no_arakun_command() {
        let new = Ask::New {
            path: "artifacts/flow.html".into(),
            words: "Show the deploy flow".into(),
        };
        let p = prompt(&new, true);
        assert!(p.contains("new artifact, one HTML page, in artifacts/flow.html"));
        assert!(p.contains("self-contained"));
        assert!(!p.contains("arakun artifact"));
        assert!(!p.contains("arakun page"));
    }
}
