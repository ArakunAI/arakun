//! Where an install keeps the browser's runtime (CEF), for the loader and the updater.
//!
//! A binary only works with the CEF build it was made with. A release archive and the
//! install scripts put that build's files in one fixed place ("loose": Linux's `cef`
//! folder, or next to arakun.exe). An update can't replace those, since the Arakun that
//! applies it still has them open, which Windows refuses. It adds the new build in a
//! folder of its own, `cef/<build>/`, and the new binary finds it there by its build.
//!
//! macOS is not here: Arakun.app carries its CEF and is replaced whole.

use std::path::{Path, PathBuf};

/// The library that makes a folder a runtime.
pub const LIBRARY: &str = if cfg!(windows) {
    "libcef.dll"
} else {
    "libcef.so"
};

/// The file that names a runtime's build. The updater writes it last, so a folder
/// without it is an unfinished one.
pub const MARKER: &str = "archive.json";

/// The build an `archive.json` names: `156.0.15+gcf671c0+chromium-156.0.8078.80` of
/// `cef_binary_156.0.15+gcf671c0+chromium-156.0.8078.80_linux64_minimal`, which is also
/// the `CEF_VERSION` the binary is compiled with.
fn build_named(json: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(json).ok()?;
    let build = json["name"]
        .as_str()?
        .strip_prefix("cef_binary_")?
        .split('_')
        .next()?;
    is_build(build).then(|| build.to_string())
}

/// Whether `name` can be a build, and so a folder's name. `cef/sdk` and `cef/locales`,
/// which tools/install-cef.sh makes, are not.
fn is_build(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
}

/// The build of the runtime in `dir`, or `None` if there is no whole one.
pub fn build_in(dir: &Path) -> Option<String> {
    if !dir.join(LIBRARY).is_file() {
        return None;
    }
    build_named(&std::fs::read_to_string(dir.join(MARKER)).ok()?)
}

/// The two folders an install can keep a runtime under.
#[derive(Clone, Debug)]
pub struct Places {
    /// The folder of the binary.
    pub exe_dir: PathBuf,
    /// Arakun's data folder. Not used on Windows.
    pub app_dir: PathBuf,
}

impl Places {
    /// Where the files are that came without a folder of their own.
    pub fn loose(&self) -> PathBuf {
        if cfg!(windows) {
            return self.exe_dir.clone();
        }
        let next = self.exe_dir.join("cef");
        if next.join(LIBRARY).is_file() {
            next
        } else {
            self.app_dir.join("cef")
        }
    }

    /// The folder that holds, or is to hold, a folder for each build.
    pub fn home(&self) -> PathBuf {
        let next = self.exe_dir.join("cef");
        if cfg!(windows) || next.join(LIBRARY).is_file() || !builds_under(&next).is_empty() {
            next
        } else {
            self.app_dir.join("cef")
        }
    }

    /// The folder with exactly `build`, wherever it is.
    pub fn find(&self, build: &str) -> Option<PathBuf> {
        let next = self.exe_dir.join("cef");
        let data = self.app_dir.join("cef");
        let places = if cfg!(windows) {
            vec![next.join(build), self.exe_dir.clone()]
        } else {
            vec![next.join(build), next, data.join(build), data]
        };
        places
            .into_iter()
            .find(|dir| build_in(dir).as_deref() == Some(build))
    }
}

/// The folders under `home` named after a build, whole or not.
pub fn builds_under(home: &Path) -> Vec<(String, PathBuf)> {
    std::fs::read_dir(home)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .filter(|(name, _)| is_build(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime(dir: &Path, build: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(LIBRARY), "lib").unwrap();
        let name = format!("{{\"name\": \"cef_binary_{build}_linux64_minimal\"}}");
        std::fs::write(dir.join(MARKER), name).unwrap();
    }

    fn places(test: &str) -> (PathBuf, Places) {
        let root =
            std::env::temp_dir().join(format!("arakun-builds-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let places = Places {
            exe_dir: root.join("bin"),
            app_dir: root.join("data"),
        };
        std::fs::create_dir_all(&places.exe_dir).unwrap();
        (root, places)
    }

    #[test]
    fn the_build_is_read_from_the_archives_name() {
        let build = "156.0.15+gcf671c0+chromium-156.0.8078.80";
        for name in [
            // tools/install-cef.sh writes the first, tools/fetch-cef.py the second.
            format!("cef_binary_{build}_linuxarm64_minimal"),
            format!("cef_binary_{build}_windows64_minimal.tar.bz2"),
        ] {
            let json = format!("{{\"type\": \"minimal\", \"name\": \"{name}\"}}");
            assert_eq!(build_named(&json).as_deref(), Some(build));
        }
        assert_eq!(build_named("{}"), None);
        assert_eq!(build_named("not json"), None);
        assert_eq!(
            build_named(r#"{"name": "cef_binary_../../x_linux64"}"#),
            None
        );
        assert_eq!(
            build_named(r#"{"name": "cef_binary_1/../x_linux64"}"#),
            None
        );
    }

    #[test]
    fn a_binary_finds_its_own_build_among_others() {
        let (root, places) = places("find");
        let home = places.home();
        runtime(&places.loose(), "1.0");
        runtime(&home.join("2.0"), "2.0");
        assert_eq!(places.find("1.0"), Some(places.loose()));
        assert_eq!(places.find("2.0"), Some(home.join("2.0")));
        assert_eq!(places.find("3.0"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_unfinished_runtime_is_not_found() {
        let (root, places) = places("unfinished");
        let dir = places.home().join("2.0");
        runtime(&dir, "2.0");
        std::fs::remove_file(dir.join(MARKER)).unwrap();
        assert_eq!(places.find("2.0"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The release archive has `cef` next to the binary, and it stays the one in
    /// use when only folders for builds are left in it.
    #[cfg(not(windows))]
    #[test]
    fn a_runtime_next_to_the_binary_stays_there() {
        let (root, places) = places("next");
        assert_eq!(places.home(), places.app_dir.join("cef"));
        let next = places.exe_dir.join("cef");
        runtime(&next, "1.0");
        assert_eq!(
            (places.home(), places.loose()),
            (next.clone(), next.clone())
        );
        std::fs::remove_file(next.join(LIBRARY)).unwrap();
        runtime(&next.join("2.0"), "2.0");
        assert_eq!(places.home(), next);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_build_sdk_is_not_a_runtime() {
        let (root, places) = places("sdk");
        let home = places.home();
        runtime(&home.join("sdk"), "1.0");
        runtime(&home.join("1.0"), "1.0");
        let found: Vec<_> = builds_under(&home).into_iter().map(|(b, _)| b).collect();
        assert_eq!(found, ["1.0"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The updater names a folder after the archive's build and the binary looks for
    /// the one its `cef` crate was made for: a release with two different ones would
    /// update to an Arakun without a browser.
    #[test]
    fn a_release_carries_the_cef_its_binary_is_made_for() {
        let lock = include_str!("../../../Cargo.lock");
        let (_, after) = lock.split_once("name = \"cef-dll-sys\"\n").unwrap();
        let version = after.split('"').nth(1).unwrap();
        let (_, cef) = version.split_once('+').unwrap();
        let workflow = include_str!("../../../.github/workflows/release.yml");
        let builds: Vec<&str> = workflow
            .split("cef_binary_")
            .skip(1)
            .filter_map(|rest| rest.split('_').next())
            .collect();
        assert_eq!(builds.len(), 4, "one archive for each platform: {builds:?}");
        for build in &builds {
            assert_eq!(build, &builds[0]);
            assert!(build.starts_with(&format!("{cef}+")), "{build}, not {cef}");
        }
    }
}
