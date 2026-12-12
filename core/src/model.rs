//! The parts of the app's model the phone and the server speak in.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Working,
    NeedsInput,
    Error,
}

impl Status {
    /// What the session list shows for a session in `self`: work the agent
    /// left running in the background (subagents, the prompt held for them, a
    /// turn of its own) is still work, so the session waits on nobody until it
    /// ends. Only the list: the chat lets the user prompt again meanwhile.
    pub fn listed(self, in_background: bool) -> Status {
        match self {
            Status::Idle if in_background => Status::Working,
            status => status,
        }
    }
}

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Names another folder for the worktrees, as an absolute path.
pub const WORKSPACES_VAR: &str = "ARAKUN_WORKSPACES";

/// Worktrees arakun creates live in `~/arakun-workspaces/<project>/<branch>`: visible to
/// editors and file managers, and outside every repository. `ARAKUN_WORKSPACES` names
/// another folder: a cloud machine's agents run as a user who cannot enter the server's home.
pub fn workspaces_root() -> std::path::PathBuf {
    workspaces_root_from(std::env::var_os(WORKSPACES_VAR), &crate::platform::home())
}

fn workspaces_root_from(
    var: Option<std::ffi::OsString>,
    home: &std::path::Path,
) -> std::path::PathBuf {
    var.map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join("arakun-workspaces"))
}

pub fn worktree_path(project: &str, branch: &str) -> std::path::PathBuf {
    let slug: String = branch
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-');
    let base = workspaces_root().join(project);
    let mut path = base.join(slug);
    let mut n = 2;
    while path.exists() {
        path = base.join(format!("{slug}-{n}"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_work_keeps_a_session_working() {
        assert_eq!(Status::Idle.listed(true), Status::Working);
        assert_eq!(Status::Idle.listed(false), Status::Idle);
        // A question or a failure still reaches the user while subagents run.
        assert_eq!(Status::NeedsInput.listed(true), Status::NeedsInput);
        assert_eq!(Status::Error.listed(true), Status::Error);
        assert_eq!(Status::Working.listed(false), Status::Working);
    }

    #[test]
    fn the_workspaces_folder_can_be_named() {
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let home = std::path::Path::new(root).join("home").join("arakun");
        let work = std::path::Path::new(root)
            .join("work")
            .join("arakun-workspaces");
        let from = |v: Option<&std::path::Path>| workspaces_root_from(v.map(Into::into), &home);
        assert_eq!(from(None), home.join("arakun-workspaces"));
        assert_eq!(from(Some(&work)), work);
        // A relative path would depend on where the server was started.
        assert_eq!(
            from(Some(std::path::Path::new("ws"))),
            home.join("arakun-workspaces")
        );
    }
}
