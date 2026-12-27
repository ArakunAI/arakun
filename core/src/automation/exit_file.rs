//! How the exit code of a command step gets out of its terminal. The terminal
//! goes on with a shell after the command, so its own end says nothing, and
//! what it printed can't be trusted: a command can print anything. Its shell
//! writes the code to a file only this user can reach instead.

use std::path::PathBuf;

/// A folder of its own for one command, gone when this is dropped.
#[derive(Debug)]
pub struct ExitFile {
    dir: PathBuf,
}

impl ExitFile {
    pub fn new() -> std::io::Result<Self> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
        // A name nobody can make first: the temporary folder is shared.
        let name = format!("arakun-exit-{:032x}", u128::from_ne_bytes(bytes));
        let dir = std::env::temp_dir().join(name);
        // Only Unix sets a mode on it.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_command_leaves_its_exit_code() {
        let code_of = |command: &str| {
            let file = ExitFile::new().unwrap();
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
        let file = ExitFile::new().unwrap();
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
}
