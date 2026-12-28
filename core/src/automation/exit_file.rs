//! How the exit code of a command step gets out of its terminal. The terminal
//! goes on with a shell after the command, so its own end says nothing, and
//! what it printed can't be trusted: a command can print anything. Its shell
//! writes the code to a file only this user can reach instead.
//!
//! The next step may be an agent or a merge, so the file has to be out of
//! reach of the agents of other runs. It is in Arakun's data folder, which
//! both sandboxes hide (`headless::sandbox::hidden`), and not in the temporary
//! folder, which Seatbelt lets every agent write. An agent without a sandbox,
//! as all are on Windows, runs as the same user and can still write it: like
//! that user's shell files, nothing here keeps it out.

use std::path::{Path, PathBuf};

use crate::agent::sandbox::arakun_running;
use crate::paths::{EXIT_CODES, shared};

/// A folder of its own for one command, gone when this is dropped.
#[derive(Debug)]
pub struct ExitFile {
    dir: PathBuf,
}

impl ExitFile {
    pub fn new() -> std::io::Result<Self> {
        Self::new_in(&shared(EXIT_CODES))
    }

    pub(crate) fn new_in(all: &Path) -> std::io::Result<Self> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        let name = format!("{}-{:032x}", std::process::id(), u128::from_ne_bytes(bytes));
        let dir = all.join(name);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Self { dir })
    }

    /// For `platform::run_then_shell_telling`.
    pub fn path(&self) -> PathBuf {
        self.dir.join("code")
    }

    /// The code, once the command ended.
    pub fn read(&self) -> Option<i32> {
        std::fs::read_to_string(self.path())
            .ok()?
            .trim()
            .parse()
            .ok()
    }
}

impl Drop for ExitFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Removes the folders an Arakun that crashed left behind. Returns how many
/// went.
pub fn remove_leftovers() -> usize {
    remove_leftovers_in(&shared(EXIT_CODES), arakun_running)
}

fn remove_leftovers_in(all: &Path, running: impl Fn(u32) -> bool) -> usize {
    crate::housekeep::remove_old_dirs(all, crate::housekeep::DAY, |name| {
        let pid = name.split_once('-').and_then(|(pid, _)| pid.parse().ok());
        pid.is_some_and(|pid| !running(pid))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not in the person's data folder.
    fn file() -> ExitFile {
        ExitFile::new_in(&std::env::temp_dir().join("arakun-exit-tests")).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn a_command_leaves_its_exit_code() {
        let code_of = |command: &str| {
            let file = file();
            assert_eq!(file.read(), None);
            let argv = crate::platform::run_then_shell_telling(command, &file.path());
            // No input: the wait for Enter ends at once, and so does the shell.
            let out = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .env("SHELL", "/usr/bin/true")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(String::from_utf8_lossy(&out.stdout).contains("[exit "));
            file.read()
        };
        assert_eq!(code_of("true"), Some(0));
        assert_eq!(code_of("exit 3"), Some(3));
        assert_eq!(code_of("printf '[exit 0]\\n'; false"), Some(1));
        // Ended by a signal. Not INT, which a job started with `&` ignores.
        assert_eq!(code_of("kill -TERM $$"), Some(143));
    }

    #[test]
    fn its_folder_is_private_and_goes_with_it() {
        let file = file();
        let dir = file.dir.clone();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        std::fs::write(file.path(), "12\r\n").unwrap();
        assert_eq!(file.read(), Some(12));
        drop(file);
        assert!(!dir.exists());
    }

    /// A run's command is still going when an agent of another run, in the
    /// real sandbox, tries to say that it passed.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_sandboxed_agent_can_not_say_a_command_passed() {
        use crate::agent::{AgentKind, sandbox::Session};
        let ws = std::env::temp_dir().join(format!("arakun-exit-ws-{}", std::process::id()));
        std::fs::create_dir_all(&ws).unwrap();
        // No sandbox here, or one that can't start (bubblewrap in CI).
        let session = Session::new(AgentKind::Codex, &ws).ok();
        let runs = |s: &Session| s.shell_command("true").status().is_ok_and(|s| s.success());
        if let Some(session) = session.filter(runs) {
            let file = ExitFile::new().unwrap();
            let (code, dir) = (file.path(), file.dir.clone());
            for script in [
                format!("printf 0 > '{}'", code.display()),
                format!("printf 0 > code; mv -f code '{}'", code.display()),
                format!(
                    "mv '{0}' '{0}.old'; mkdir -p '{0}' && printf 0 > '{0}/code'",
                    dir.display()
                ),
            ] {
                let _ = session.shell_command(&script).current_dir(&ws).output();
                assert_eq!(file.read(), None, "{script}");
            }
            // What the command's own shell writes still arrives.
            std::fs::write(&code, "3").unwrap();
            assert_eq!(file.read(), Some(3));
        }
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn only_what_a_crash_left_goes() {
        let all = std::env::temp_dir().join(format!("arakun-exit-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&all);
        let old = std::time::SystemTime::now() - 2 * crate::housekeep::DAY;
        for name in ["7-ab", "8-ab", "notes"] {
            std::fs::create_dir_all(all.join(name)).unwrap();
            let dir = std::fs::File::open(all.join(name));
            // Windows opens no folder this way.
            let Ok(dir) = dir else { return };
            dir.set_modified(old).unwrap();
        }
        assert_eq!(remove_leftovers_in(&all, |pid| pid == 8), 1);
        assert!(!all.join("7-ab").exists() && all.join("8-ab").exists());
        assert!(all.join("notes").exists());
        let _ = std::fs::remove_dir_all(&all);
    }

    /// On every system, also where no sandbox can start for the test above.
    #[test]
    fn the_hide_list_has_its_folder() {
        let _file = ExitFile::new().unwrap();
        let hidden = crate::headless::sandbox::hidden(&crate::platform::home(), &[]);
        let all = shared(EXIT_CODES);
        assert!(hidden.iter().any(|h| h.dir && all.starts_with(&h.path)));
    }
}
