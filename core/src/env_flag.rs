//! Environment variables that switch something on or off, read the same way
//! everywhere: `1`, `on`, `true` or `yes` mean on, `0`, `off`, `false` or `no`
//! mean off, in any case and with spaces around them. Any other value, an empty
//! one included, says nothing, so the default (or Settings) decides.
//!
//! Every `ARAKUN_*` variable the code names is in the table in
//! `docs/storage-and-env.md`; the test below fails on one that is not.

/// What `value` says: `Some(true)` for on, `Some(false)` for off.
pub fn parse(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// What the variable `name` says, or `None` when it is unset or says nothing.
pub fn read(name: &str) -> Option<bool> {
    parse(&std::env::var(name).ok()?)
}

/// Whether `name` is set to one of the words for on.
pub fn on(name: &str) -> bool {
    read(name) == Some(true)
}

/// Whether `name` is set to one of the words for off.
pub fn off(name: &str) -> bool {
    read(name) == Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    #[test]
    fn every_word_means_the_same() {
        for v in ["1", "on", "true", "yes", "ON", " Yes ", "True"] {
            assert_eq!(parse(v), Some(true), "{v:?}");
        }
        for v in ["0", "off", "false", "no", "OFF", " No\n", "False"] {
            assert_eq!(parse(v), Some(false), "{v:?}");
        }
        for v in ["", " ", "2", "readonly", "enabled", "o"] {
            assert_eq!(parse(v), None, "{v:?}");
        }
    }

    /// Read only by the private builds, whose variables are not documented here.
    const PRIVATE: &[&str] = &["ARAKUN_CLAUDE_SEAT_TOKEN"];

    fn names_in(dir: &Path, names: &mut BTreeSet<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                names_in(&path, names);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                names.extend(quoted_names(&text));
            }
        }
    }

    /// The `"ARAKUN_…"` string literals in `text`. One that ends in `_` is a
    /// prefix, not a variable.
    fn quoted_names(text: &str) -> Vec<String> {
        text.split("\"ARAKUN_")
            .skip(1)
            .filter_map(|rest| {
                let (name, _) = rest.split_once('"')?;
                let plain = !name.is_empty()
                    && !name.ends_with('_')
                    && name
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
                plain.then(|| format!("ARAKUN_{name}"))
            })
            .collect()
    }

    #[test]
    fn every_variable_the_code_reads_is_documented() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut names = BTreeSet::new();
        for dir in ["src", "core/src", "server/src", "examples"] {
            names_in(&root.join(dir), &mut names);
        }
        for file in ["build.rs", "server/build.rs"] {
            if let Ok(text) = std::fs::read_to_string(root.join(file)) {
                names.extend(quoted_names(&text));
            }
        }
        assert!(names.contains("ARAKUN_STATE"), "the scan found nothing");
        let docs = std::fs::read_to_string(root.join("docs/storage-and-env.md")).unwrap();
        let missing: Vec<_> = names
            .iter()
            .filter(|n| !PRIVATE.contains(&n.as_str()))
            .filter(|n| !docs.contains(&format!("`{n}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "add these to the table under \"Environment variables\" in \
             docs/storage-and-env.md: {missing:?}"
        );
    }
}
