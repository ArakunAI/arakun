//! The browser's runtime (CEF) of an update. It is put in the folder of its build
//! ([`crate::browser::builds`]) while the old version runs, and the swap of the binary at
//! quit is what selects it, so a binary and a runtime that don't match never meet. The
//! old runtime stays until the new version has run for a while ([`tidy`]).

use std::io::ErrorKind;
use std::path::Path;

use super::remove_any;
use crate::browser::builds::{self, LIBRARY, MARKER, Places};

/// What a Windows archive has next to the runtime that is not part of it. The binary
/// and its .pdb are swapped at quit; arakun-helper.exe is made for the build and goes along.
const NOT_RUNTIME: [&str; 5] = ["arakun.exe", "arakun.pdb", "LICENSE", "NOTICE", "README.md"];

/// Makes sure the runtime of the release unpacked in `root` is in this install, and
/// returns its build. `None` for a release without a browser.
pub(super) fn stage(root: &Path, places: &Places) -> Result<Option<String>, String> {
    let from = if cfg!(windows) {
        root.to_path_buf()
    } else {
        root.join("cef")
    };
    if !from.join(LIBRARY).is_file() {
        return Ok(None);
    }
    let build = builds::build_in(&from)
        // l10n: an error or `arakun update` output, for the CLI and the log
        .ok_or("the download does not say which version of the browser it has")?;
    if places.find(&build).is_none() {
        let to = places.home().join(&build);
        put(&from, &to).map_err(|e| {
            let _ = remove_any(&to);
            format!(
                // l10n: an error or `arakun update` output, for the CLI and the log
                "could not put the new browser in {}: {e}",
                to.display()
            )
        })?;
    }
    Ok(Some(build))
}

/// Moves the runtime in `from` to `to`, the marker last: until it is there, `to` is not
/// taken for a runtime.
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    remove_any(to)?;
    let mut skip = NOT_RUNTIME.to_vec();
    skip.push(MARKER);
    move_files(from, to, &skip)?;
    move_file(&from.join(MARKER), &to.join(MARKER))
}

fn move_files(from: &Path, to: &Path, skip: &[&str]) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            move_files(&entry.path(), &to.join(name), &[])?;
        } else {
            move_file(&entry.path(), &to.join(name))?;
        }
    }
    Ok(())
}

/// A rename, or a copy to another disk, and on disk when it returns: a computer that
/// loses power later must not find the marker beside half a library.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_err() {
        std::fs::copy(from, to)?;
    }
    // Windows only syncs a file opened for writing.
    std::fs::OpenOptions::new().write(true).open(to)?.sync_all()
}

/// Removes the runtimes that neither this version (`own`) nor the staged update (`staged`)
/// uses. Nothing goes while this version's own is not there: it may be running on another.
pub(super) fn tidy(places: &Places, own: &str, staged: Option<&str>) {
    let Some(used) = places.find(own) else {
        return;
    };
    let home = places.home();
    for (build, dir) in builds::builds_under(&home) {
        if build != own && Some(build.as_str()) != staged && remove_library(&dir) {
            let _ = remove_any(&dir);
        }
    }
    let loose = places.loose();
    // `sdk` means that tools/install-cef.sh made it, for builds from source.
    let ours = (cfg!(windows) || loose == home) && !home.join("sdk").exists();
    let wanted = staged.is_some() && builds::build_in(&loose).as_deref() == staged;
    if used != loose && ours && !wanted && remove_library(&loose) {
        remove_like(&used, &loose);
    }
}

/// Removes the library of the runtime in `dir` first. Windows refuses while a process
/// still uses it, and then the rest has to stay too.
fn remove_library(dir: &Path) -> bool {
    match std::fs::remove_file(dir.join(LIBRARY)) {
        Err(e) => e.kind() == ErrorKind::NotFound,
        Ok(()) => true,
    }
}

/// Removes from `at` the files that `like` has too. On Windows `at` is the folder of
/// arakun.exe, which can hold files that are not Arakun's.
fn remove_like(like: &Path, at: &Path) {
    for entry in std::fs::read_dir(like).into_iter().flatten().flatten() {
        let there = at.join(entry.file_name());
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            remove_like(&entry.path(), &there);
            // Fails, as it should, when something else is in it.
            let _ = std::fs::remove_dir(&there);
        } else {
            let _ = std::fs::remove_file(&there);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const OLD: &str = "156.0.15+gcf671c0+chromium-156.0.8078.80";
    const NEW: &str = "157.0.3+g1234567+chromium-157.0.8100.12";

    struct Fixture {
        root: PathBuf,
        places: Places,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn fixture(test: &str) -> Fixture {
        let root =
            std::env::temp_dir().join(format!("arakun-update-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let places = Places {
            exe_dir: root.join("bin"),
            app_dir: root.join("data"),
        };
        std::fs::create_dir_all(&places.exe_dir).unwrap();
        Fixture { root, places }
    }

    fn runtime(dir: &Path, build: &str) {
        std::fs::create_dir_all(dir.join("locales")).unwrap();
        std::fs::write(dir.join(LIBRARY), build).unwrap();
        std::fs::write(dir.join("locales").join("en-US.pak"), build).unwrap();
        let name = format!("{{\"name\": \"cef_binary_{build}_linux64_minimal\"}}");
        std::fs::write(dir.join(MARKER), name).unwrap();
    }

    /// An unpacked release with the runtime `build`.
    fn release(f: &Fixture, build: &str) -> PathBuf {
        let root = f.root.join("x");
        let _ = std::fs::remove_dir_all(&root);
        if cfg!(windows) {
            runtime(&root, build);
        } else {
            runtime(&root.join("cef"), build);
        }
        std::fs::write(root.join("README.md"), "readme").unwrap();
        root
    }

    #[test]
    fn a_new_runtime_waits_beside_the_one_in_use() {
        let f = fixture("beside");
        let loose = f.places.loose();
        runtime(&loose, OLD);
        let staged = stage(&release(&f, NEW), &f.places).unwrap();
        assert_eq!(staged.as_deref(), Some(NEW));
        let new = f.places.find(NEW).unwrap();
        assert_ne!(new, loose);
        assert!(new.join("locales").join("en-US.pak").is_file());
        assert!(!new.join("README.md").exists());
        // The version that still runs keeps finding all of its own.
        assert_eq!(f.places.find(OLD), Some(loose.clone()));
        assert_eq!(std::fs::read_to_string(loose.join(LIBRARY)).unwrap(), OLD);
    }

    #[test]
    fn the_same_runtime_is_left_alone() {
        let f = fixture("same");
        runtime(&f.places.loose(), OLD);
        let staged = stage(&release(&f, OLD), &f.places).unwrap();
        assert_eq!(staged.as_deref(), Some(OLD));
        assert!(builds::builds_under(&f.places.home()).is_empty());
    }

    /// From a release from before the browser, or with its runtime deleted.
    #[test]
    fn a_first_runtime_goes_where_the_loader_looks() {
        let f = fixture("first");
        stage(&release(&f, OLD), &f.places).unwrap();
        assert_eq!(f.places.find(OLD), Some(f.places.home().join(OLD)));
    }

    #[test]
    fn a_release_without_a_browser_has_no_runtime_to_stage() {
        let f = fixture("none");
        let root = f.root.join("x");
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(stage(&root, &f.places), Ok(None));
    }

    #[test]
    fn a_runtime_that_does_not_say_its_build_is_refused() {
        let f = fixture("nameless");
        let root = release(&f, NEW);
        let from = if cfg!(windows) {
            root.clone()
        } else {
            root.join("cef")
        };
        std::fs::write(from.join(MARKER), "{}").unwrap();
        assert!(stage(&root, &f.places).is_err());
        assert!(builds::builds_under(&f.places.home()).is_empty());
    }

    #[test]
    fn a_download_cut_short_is_put_there_again() {
        let f = fixture("again");
        let half = f.places.home().join(NEW);
        std::fs::create_dir_all(&half).unwrap();
        std::fs::write(half.join(LIBRARY), "half").unwrap();
        stage(&release(&f, NEW), &f.places).unwrap();
        assert_eq!(std::fs::read_to_string(half.join(LIBRARY)).unwrap(), NEW);
    }

    #[test]
    fn the_old_runtime_goes_once_the_new_version_runs() {
        let f = fixture("tidy");
        let loose = f.places.loose();
        runtime(&loose, OLD);
        // Not Arakun's: on Windows this is the folder of arakun.exe.
        std::fs::write(loose.join("notes.txt"), "mine").unwrap();
        stage(&release(&f, NEW), &f.places).unwrap();

        // The old version still runs, and the new one is staged.
        tidy(&f.places, OLD, Some(NEW));
        assert_eq!(f.places.find(OLD), Some(loose.clone()));
        assert!(f.places.find(NEW).is_some());

        tidy(&f.places, NEW, None);
        assert_eq!(f.places.find(OLD), None);
        assert_eq!(f.places.find(NEW), Some(f.places.home().join(NEW)));
        assert!(!loose.join("locales").exists());
        assert!(loose.join("notes.txt").is_file());
    }

    #[test]
    fn a_runtime_from_an_update_makes_way_for_the_next() {
        let f = fixture("next");
        stage(&release(&f, OLD), &f.places).unwrap();
        stage(&release(&f, NEW), &f.places).unwrap();
        tidy(&f.places, NEW, None);
        assert_eq!(f.places.find(OLD), None);
        assert!(f.places.find(NEW).is_some());
    }

    #[test]
    fn nothing_goes_while_this_versions_runtime_is_missing() {
        let f = fixture("missing");
        runtime(&f.places.loose(), OLD);
        tidy(&f.places, NEW, None);
        assert!(f.places.find(OLD).is_some());
    }

    #[test]
    fn the_runtime_of_a_build_from_source_stays() {
        let f = fixture("source");
        runtime(&f.places.loose(), OLD);
        std::fs::create_dir_all(f.places.home().join("sdk")).unwrap();
        stage(&release(&f, NEW), &f.places).unwrap();
        tidy(&f.places, NEW, None);
        assert_eq!(f.places.find(OLD), Some(f.places.loose()));
    }
}
