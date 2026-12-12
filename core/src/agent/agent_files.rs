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

/// Makes `path` as the agents' user when nothing is there, not even a link:
/// a file holding `bytes`, or a folder when `None`. The check is theirs too,
/// since this user may not see into the agent's folders and would take a file
/// it can't see for one that isn't there. One another session made between
/// the check and the write counts as made.
pub(crate) fn create_new(path: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
    as_agent(CREATE, &create_args(path, bytes), bytes.unwrap_or_default())
}

// l10n: a shell script.
const CREATE: &str = r#"[ -e "$1" ] || [ -L "$1" ] || { mkdir -p -- "${1%/*}" && if [ "$2" = dir ]; then mkdir -p -- "$1"; else (set -C && cat >"$1") || [ -e "$1" ] || [ -L "$1" ]; fi; }"#;

fn create_args<'a>(path: &'a Path, bytes: Option<&[u8]>) -> [&'a Path; 2] {
    [
        path,
        Path::new(if bytes.is_some() { "file" } else { "dir" }),
    ]
}

/// Copies `from` to `to` as the agents' user, for them alone, only when
/// nothing is at `to`, not even a dangling link, and `from` is a file. A copy
/// another session made in the meantime counts as made.
pub(crate) fn seed(from: &Path, to: &Path) -> io::Result<()> {
    as_agent(SEED, &[from, to], b"")
}

// l10n: a shell script.
const SEED: &str = r#"[ -e "$2" ] || [ -L "$2" ] || [ ! -f "$1" ] || { umask 077 && { (set -C && cat -- "$1" >"$2") || [ -e "$2" ] || [ -L "$2" ]; }; }"#;

/// Empties the folder `dir` as the agents' user, when they are another user:
/// what they made there may be theirs alone (`mktemp -d` makes 0700), and this
/// user could not remove it. Nothing to do when they are this user.
pub(crate) fn clear(dir: &Path) -> io::Result<()> {
    match runner() {
        Some(r) => as_agent_with(&r, CLEAR, &[dir], b""),
        None => Ok(()),
    }
}

// l10n: a shell script.
const CLEAR: &str = r#"[ -d "$1" ] && [ ! -L "$1" ] || exit 0; find "$1" -mindepth 1 -delete"#;

fn as_agent(script: &str, args: &[&Path], input: &[u8]) -> io::Result<()> {
    let runner = runner().ok_or_else(|| {
        io::Error::other(format!(
            // l10n: names the variables, which stay English.
            "no program to run it as the agents' user: set {}",
            crate::server::TERMINAL_VAR
        ))
    })?;
    as_agent_with(&runner, script, args, input)
}

fn as_agent_with(runner: &str, script: &str, args: &[&Path], input: &[u8]) -> io::Result<()> {
    let mut cmd = crate::platform::command(runner);
    cmd.args(["sh", "-c", script, "sh"]).args(args);
    let out = crate::platform::output_within(&mut cmd, Some(input), LIMIT)?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ));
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

/// Removes `path` as the agents' user: a link goes, not what it points to;
/// a folder goes with all it holds. Nothing there is not an error.
pub(crate) fn remove_in(runner: &str, path: &Path) -> io::Result<()> {
    // l10n: a shell script.
    const REMOVE: &str = r#"if [ -L "$1" ]; then rm -f -- "$1"; else rm -rf -- "$1"; fi"#;
    as_agent_with(runner, REMOVE, &[path], b"").map_err(|e| {
        io::Error::other(format!(
            // l10n: before the shell's own words, which stay English.
            "cannot remove {}: {e}",
            path.display()
        ))
    })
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

    #[cfg(unix)]
    #[test]
    fn removes_a_link_not_what_it_points_to() {
        let dir = crate::stored::tests::scratch("agent-files-remove");
        let real = dir.join("real");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        remove_in("env", &link).unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert!(real.join("sub").is_dir());
        remove_in("env", &real).unwrap();
        assert!(!real.exists());
        remove_in("env", &real).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn creates_only_what_is_not_there() {
        let dir = crate::stored::tests::scratch("agent-files-create");
        let create = |path: &Path, bytes: Option<&[u8]>| {
            as_agent_with(
                "env",
                CREATE,
                &create_args(path, bytes),
                bytes.unwrap_or_default(),
            )
        };
        let settings = dir.join(".claude").join("settings.json");
        create(&settings, Some(b"{}\n")).unwrap();
        assert_eq!(std::fs::read(&settings).unwrap(), b"{}\n");
        // The agent's own settings stay as they are.
        std::fs::write(&settings, "{\"model\":\"x\"}").unwrap();
        create(&settings, Some(b"{}\n")).unwrap();
        assert_eq!(std::fs::read(&settings).unwrap(), b"{\"model\":\"x\"}");
        let hooks = dir.join(".claude").join("hooks");
        create(&hooks, None).unwrap();
        assert!(hooks.is_dir());
        // A link the agent left, even one leading nowhere, is not followed.
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(dir.join("elsewhere"), &link).unwrap();
        create(&link, Some(b"")).unwrap();
        assert!(!dir.join("elsewhere").exists());
    }

    #[cfg(unix)]
    #[test]
    fn clears_a_folder_with_private_folders_in_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::stored::tests::scratch("agent-files-clear");
        let tmp = dir.join("tmp");
        let private = tmp.join("tmp.Xa1b2");
        std::fs::create_dir_all(&private).unwrap();
        std::fs::write(private.join("f"), "x").unwrap();
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
        as_agent_with("env", CLEAR, &[&tmp], b"").unwrap();
        assert!(tmp.is_dir());
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
        // A link in its place is not followed, and a folder not there is no error.
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("keep"), "x").unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        as_agent_with("env", CLEAR, &[&link], b"").unwrap();
        assert!(outside.join("keep").exists());
        as_agent_with("env", CLEAR, &[&dir.join("none")], b"").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn seeds_a_copy_for_the_agent_alone_once() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::stored::tests::scratch("agent-files-seed");
        let seed = |from: &Path, to: &Path| as_agent_with("env", SEED, &[from, to], b"");
        let from = dir.join(".claude.json");
        let to = dir.join("inside.json");
        // Nothing to copy yet: nothing made.
        seed(&from, &to).unwrap();
        assert!(!to.exists());
        std::fs::write(&from, "{\"a\":1}").unwrap();
        seed(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"{\"a\":1}");
        assert_eq!(
            std::fs::metadata(&to).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::write(&from, "{\"a\":2}").unwrap();
        seed(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"{\"a\":1}");
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(dir.join("nowhere"), &link).unwrap();
        seed(&from, &link).unwrap();
        assert!(!dir.join("nowhere").exists());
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
