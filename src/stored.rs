//! The app's state files are loaded and saved through core's `stored`, which
//! the server uses too.

pub use arakun_core::stored::*;

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    /// An empty directory of its own, for the stores' tests.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-stored-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What the one copy of `path` set aside holds; `None` without one.
    pub(crate) fn kept(path: &Path) -> Option<String> {
        let name = format!("{}.corrupt-", path.file_name()?.to_string_lossy());
        let copies: Vec<PathBuf> = std::fs::read_dir(path.parent()?)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(&name))
            })
            .collect();
        match copies.as_slice() {
            [one] => std::fs::read_to_string(one).ok(),
            _ => None,
        }
    }

    /// Loads the file called `name` of each release kept in
    /// `core/fixtures/stored`, saves it with `save`, and checks that nothing
    /// of it was lost on the way.
    pub(crate) fn every_release(name: &str, save: impl Fn(&Path)) {
        let releases = Path::new(env!("CARGO_MANIFEST_DIR")).join("core/fixtures/stored");
        let mut found = 0;
        for release in std::fs::read_dir(releases).unwrap().flatten() {
            let Ok(old) = std::fs::read(release.path().join(name)) else {
                continue;
            };
            found += 1;
            let dir = scratch(&format!("release-{name}"));
            let path = dir.join(name);
            std::fs::write(&path, &old).unwrap();
            save(&path);
            crate::durable::flush();
            let now = std::fs::read(&path).unwrap();
            let json = |bytes: &[u8]| serde_json::from_slice(bytes).unwrap();
            assert_holds(
                &json(&now),
                &json(&old),
                &format!("{:?} {name}", release.file_name()),
            );
            assert_eq!(kept(&path), None, "{name} was set aside");
            let _ = std::fs::remove_dir_all(dir);
        }
        assert!(found > 0, "no release has a {name}");
    }

    /// [`every_release`], for a file that is read and written as a `T`.
    pub(crate) fn every_release_as<T>(name: &str)
    where
        T: serde::de::DeserializeOwned + serde::Serialize,
    {
        every_release(name, |path| {
            let file: T = super::read(path).unwrap().unwrap();
            assert!(
                !super::has_unread(path),
                "{name} holds what this build does not know"
            );
            super::write(path, &super::to_bytes(&file).unwrap()).unwrap();
        });
    }

    /// Every value in `old` is in `now`, which may hold more fields.
    fn assert_holds(now: &serde_json::Value, old: &serde_json::Value, at: &str) {
        use serde_json::Value;
        match (now, old) {
            (Value::Object(now), Value::Object(old)) => {
                for (key, value) in old {
                    let at = format!("{at}.{key}");
                    let Some(now) = now.get(key) else {
                        panic!("{at} is gone");
                    };
                    assert_holds(now, value, &at);
                }
            }
            (Value::Array(now), Value::Array(old)) => {
                assert_eq!(now.len(), old.len(), "{at}");
                for (i, (now, old)) in now.iter().zip(old).enumerate() {
                    assert_holds(now, old, &format!("{at}[{i}]"));
                }
            }
            _ => assert_eq!(now, old, "{at}"),
        }
    }
}
