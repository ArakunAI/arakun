//! The agents' own files: their sign-ins, settings, plugins and skills, in
//! the home folder the agents run with. That is this user's home, but on a
//! cloud machine the agents run as another user (cloud/machine/as-agent):
//! there `ARAKUN_AGENT_HOME` names their home, and what the server may not
//! open itself it reaches through the program its terminals start through
//! (`ARAKUN_SERVER_TERMINAL`), which runs a command as the agents' user.
//! Claude Code and Codex keep their sign-ins readable by their user alone,
//! and rewrite them so on every refresh, so no group or ACL would last.

use std::io::{self, ErrorKind};
use std::path::Path;
use std::time::Duration;

pub use crate::platform::agent_home as home;

/// A read or a write through the other user takes a moment; a hung `sudo`
/// must not hold the server.
const LIMIT: Duration = Duration::from_secs(15);

/// The program that runs a command as the agents' user, when they are
/// another user than this one.
fn runner() -> Option<String> {
    std::env::var_os(crate::platform::AGENT_HOME_VAR).filter(|v| Path::new(v).is_absolute())?;
    std::env::var(crate::server::TERMINAL_VAR)
        .ok()
        .filter(|r| !r.trim().is_empty())
}

/// What `path` holds, read as the agents' user when this one may not.
/// `None` when it is not there or cannot be read.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    try_read(path).ok().flatten()
}

/// [`read`] parsed as JSON.
pub fn load_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&read(path)?).ok()
}

/// [`read`] that tells a file not there (`Ok(None)`) from one it could not
/// read: a caller about to rewrite the file must not take one for the other,
/// or it would write over the agents' sign-in.
pub fn try_read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    read_with(path, runner().as_deref())
}

fn read_with(path: &Path, runner: Option<&str>) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => match runner {
            Some(r) => read_through(r, path),
            None => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// The exit code `READ` gives for a file not there, apart from cat's 1.
const NOT_THERE: i32 = 3;
// l10n: a shell script.
const READ: &str = r#"[ -e "$1" ] || exit 3; exec cat -- "$1""#;

fn read_through(runner: &str, path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut cmd = crate::platform::command(runner);
    cmd.args(["sh", "-c", READ, "sh"]).arg(path);
    let out = crate::platform::output_within(&mut cmd, None, LIMIT)?;
    match out.status.code() {
        Some(0) => Ok(Some(out.stdout)),
        Some(NOT_THERE) => Ok(None),
        _ => Err(io::Error::other(format!(
            // l10n: before the shell's own words, which stay English.
            "cannot read {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

/// Writes `bytes` to `path` for its owner alone, in one rename. In the
/// agents' home of another user it writes as that user: a file this one
/// wrote there would be one the agents could not read.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match runner() {
        Some(r) if path.starts_with(home()) => write_through(&r, path, bytes),
        _ => crate::durable::write_private(path, bytes),
    }
}

// l10n: a shell script.
const WRITE: &str = r#"mkdir -p -- "${1%/*}" && umask 077 && cat >"$1.arakun-new" && mv -f -- "$1.arakun-new" "$1" || { rm -f -- "$1.arakun-new"; exit 1; }"#;

fn write_through(runner: &str, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut cmd = crate::platform::command(runner);
    cmd.args(["sh", "-c", WRITE, "sh"]).arg(path);
    let out = crate::platform::output_within(&mut cmd, Some(bytes), LIMIT)?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            // l10n: before the shell's own words, which stay English.
            "cannot write {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// The runner when a folder in `root` must be written as the agents' user.
pub(crate) fn writer_for(root: &Path) -> Option<String> {
    runner().filter(|_| root.starts_with(home()))
}

/// Copies the folder `src` to `dest` as the agents' user, through `stage`
/// beside it, so a half-copied folder is never at `dest`. Fails when `dest`
/// is there. `src` must be readable by that user.
pub(crate) fn copy_dir_in(runner: &str, src: &Path, dest: &Path, stage: &Path) -> io::Result<()> {
    // l10n: a shell script.
    const COPY: &str = r#"mkdir -p -- "${2%/*}" && rm -rf -- "$3" && cp -R -- "$1" "$3" || { rm -rf -- "$3"; exit 1; }
mkdir -- "$2" || { rm -rf -- "$3"; exit 1; }
mv -T -- "$3" "$2" || { rmdir -- "$2"; rm -rf -- "$3"; exit 1; }"#;
    let mut cmd = crate::platform::command(runner);
    cmd.args(["sh", "-c", COPY, "sh"])
        .arg(src)
        .arg(dest)
        .arg(stage);
    let out = crate::platform::output_within(&mut cmd, None, LIMIT)?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            // l10n: before the shell's own words, which stay English.
            "cannot copy it to {}: {}",
            dest.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_not_read_through_the_runner() {
        let dir = crate::stored::tests::scratch("agent-files-missing");
        // A runner that would fail the read if it ran.
        assert_eq!(
            read_with(&dir.join("none"), Some("/no/such/runner")).unwrap(),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_file_no_one_may_open_is_an_error_not_a_missing_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::stored::tests::scratch("agent-files-denied");
        let path = dir.join("secret");
        std::fs::write(&path, "x").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root opens it anyway, and then there is nothing to test. `env` runs
        // as this user, so the runner is refused too.
        if std::fs::read(&path).is_err() {
            assert!(read_with(&path, None).is_err());
            assert!(read_with(&path, Some("env")).is_err());
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    // `env` stands in for the program that runs a command as another user.
    #[cfg(unix)]
    #[test]
    fn reads_and_writes_through_the_runner() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::stored::tests::scratch("agent-files-through");
        let path = dir.join(".claude").join(".credentials.json");
        write_through("env", &path, b"{\"a\":1}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\":1}");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!dir.join(".claude/.credentials.json.arakun-new").exists());
        assert_eq!(
            read_through("env", &path).unwrap().as_deref(),
            Some(&b"{\"a\":1}"[..])
        );
        assert_eq!(read_through("env", &dir.join("none")).unwrap(), None);
        assert!(read_through("env", &dir).is_err());
    }

    // `mv -T` is GNU's, as on a cloud machine.
    #[cfg(target_os = "linux")]
    #[test]
    fn copies_a_folder_in_once() {
        let dir = crate::stored::tests::scratch("agent-files-copy");
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("SKILL.md"), "x").unwrap();
        std::fs::write(src.join("sub/a"), "y").unwrap();
        let dest = dir.join("skills").join("one");
        let stage = dir.join(".stage");
        copy_dir_in("env", &src, &dest, &stage).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("SKILL.md")).unwrap(), "x");
        assert_eq!(std::fs::read_to_string(dest.join("sub/a")).unwrap(), "y");
        assert!(!stage.exists());
        // A folder already there stays as it is.
        assert!(copy_dir_in("env", &src, &dest, &stage).is_err());
        assert!(!dest.join("src").exists());
        assert!(!stage.exists());
    }
}
