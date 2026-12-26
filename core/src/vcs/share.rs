//! Sharing authorship: when a repository asks for it, the notes on
//! `refs/notes/ai` go to the remote with a push and come back with a fetch.
//! The switch is git's own setting `arakun.shareAuthorship` in the
//! repository, off unless set, so it holds wherever the repository is used.

use std::path::Path;

use super::note;

/// The setting in the repository's git config.
pub const SETTING: &str = "arakun.shareAuthorship";

fn git(dir: &Path, limit: std::time::Duration, args: &[&str]) -> Option<String> {
    let mut cmd = crate::git::git(dir);
    cmd.args(args);
    crate::platform::output_within(&mut cmd, None, limit)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn local(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, crate::platform::GIT_LOCAL, args)
}

fn remote(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, crate::platform::GIT_REMOTE, args)
}

/// Whether the repository `dir` is in shares its authorship notes.
pub fn on(dir: &Path) -> bool {
    local(dir, &["config", "--bool", "--get", SETTING]).as_deref() == Some("true")
}

/// Turns sharing on or off for the repository `dir` is in.
pub fn set(dir: &Path, share: bool) -> bool {
    match share {
        true => local(dir, &["config", "--local", SETTING, "true"]).is_some(),
        // Unsetting what is not set fails, and is as good.
        false => local(dir, &["config", "--local", "--unset-all", SETTING]).is_some() || !on(dir),
    }
}

/// Where the notes a remote has are kept before they are merged in.
fn fetched_ref(name: &str) -> String {
    format!("refs/notes/ai-remote/{name}")
}

fn has(dir: &Path, name: &str) -> bool {
    local(dir, &["rev-parse", "--verify", "-q", name]).is_some()
}

/// Brings the notes `name` (a remote) has into the repository's own. A note
/// both sides wrote for one commit stays as it is here. Says whether the
/// remote had notes.
pub fn fetch(dir: &Path, name: &str) -> bool {
    if !on(dir) || name.is_empty() || name.starts_with('-') {
        return false;
    }
    let theirs = fetched_ref(name);
    let spec = format!("+{}:{theirs}", note::REF);
    // A remote without notes fails here.
    if remote(dir, &["fetch", "--quiet", "--no-tags", name, &spec]).is_none() {
        return false;
    }
    if has(dir, note::REF) {
        local(
            dir,
            &[
                "notes",
                "--ref",
                note::REF,
                "merge",
                "-q",
                "-s",
                "ours",
                &theirs,
            ],
        )
        .is_some()
    } else {
        local(dir, &["update-ref", note::REF, &theirs]).is_some()
    }
}

/// [`fetch`] from every remote of the repository.
pub fn fetch_all(dir: &Path) {
    if !on(dir) {
        return;
    }
    for name in local(dir, &["remote"]).unwrap_or_default().lines() {
        fetch(dir, name);
    }
}

/// Sends the repository's notes to the remote `name`, after a push of a
/// branch. When the remote has notes this repository lacks, they are fetched
/// and merged first. Says whether notes were sent; a failure never fails the
/// push that came before it.
pub fn push(dir: &Path, name: &str) -> bool {
    if !on(dir) || name.is_empty() || name.starts_with('-') || !has(dir, note::REF) {
        return false;
    }
    let send = || remote(dir, &["push", "--quiet", "--no-verify", name, note::REF]).is_some();
    send() || (fetch(dir, name) && send())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::checkpoint::tests::Repo;

    /// `repo` with a bare repository beside it as `origin`, and a second
    /// clone of that. The branch is pushed.
    fn with_remote(repo: &Repo) -> std::path::PathBuf {
        let root = repo.0.parent().unwrap();
        let bare = root.join("origin.git");
        Repo::git_in(root, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        repo.git(&["remote", "add", "origin", bare.to_str().unwrap()]);
        repo.git(&["push", "-q", "-u", "origin", "main"]);
        Repo::git_in(root, &["clone", "-q", "origin.git", "second"]);
        let second = root.join("second");
        Repo::git_in(&second, &["config", "user.name", "t"]);
        Repo::git_in(&second, &["config", "user.email", "t@t"]);
        second
    }

    fn note(dir: &Path, rev: &str, text: &str) {
        Repo::git_in(dir, &["notes", "--ref=ai", "add", "-f", "-m", text, rev]);
    }

    fn shown(dir: &Path, rev: &str) -> Option<String> {
        local(dir, &["notes", "--ref=ai", "show", rev])
    }

    #[test]
    fn nothing_is_sent_or_fetched_until_the_repository_asks() {
        let repo = Repo::new("share-off");
        let second = with_remote(&repo);
        note(&repo.0, "HEAD", "mine");
        assert!(!on(&repo.0));
        assert!(!push(&repo.0, "origin"));
        let bare = repo.0.parent().unwrap().join("origin.git");
        assert!(!has(&bare, note::REF));

        assert!(set(&repo.0, true) && on(&repo.0));
        assert!(push(&repo.0, "origin"));
        assert!(has(&bare, note::REF));
        // The other clone has not asked.
        assert!(!fetch(&second, "origin"));
        assert!(shown(&second, "HEAD").is_none());
        assert!(set(&second, true));
        assert!(fetch(&second, "origin"));
        assert_eq!(shown(&second, "HEAD").as_deref(), Some("mine"));

        assert!(set(&repo.0, false) && !on(&repo.0));
        assert!(set(&repo.0, false));
        assert!(!push(&repo.0, "-x") && !fetch(&repo.0, "-x"));
    }

    #[test]
    fn notes_from_both_sides_come_together() {
        let repo = Repo::new("share-both");
        let second = with_remote(&repo);
        set(&repo.0, true);
        set(&second, true);
        // Each side notes a commit of its own, and both note the first one.
        repo.write("a.txt", "a\n");
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-qm", "a"]);
        let a = repo.git(&["rev-parse", "HEAD"]);
        repo.git(&["push", "-q", "origin", "main"]);
        note(&repo.0, &a, "first side");
        note(&repo.0, "HEAD^", "first side, on the first commit");
        note(&second, "HEAD", "second side, on the first commit");
        assert!(push(&second, "origin"));
        // The remote has notes this side lacks: they are merged, then sent.
        assert!(push(&repo.0, "origin"));
        assert_eq!(
            shown(&repo.0, "HEAD^").as_deref(),
            Some("first side, on the first commit")
        );
        Repo::git_in(&second, &["pull", "-q", "--ff-only"]);
        fetch_all(&second);
        assert_eq!(shown(&second, &a).as_deref(), Some("first side"));
        // The first side settled the note both wrote and sent that: the
        // second side's notes are behind it and take it over.
        assert_eq!(
            shown(&second, "HEAD^").as_deref(),
            Some("first side, on the first commit")
        );
    }
}
