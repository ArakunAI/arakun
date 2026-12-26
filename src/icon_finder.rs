//! Finds the icons and logos a project already has in its files, for the
//! Project icon dialog to offer. It looks at every file, so it runs aside and
//! only for that dialog; what a project shows on its own is the cheaper
//! `model::find_favicon`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::model;

/// How many the dialog offers.
const MOST: usize = 8;

/// How many files are read to find them: repeats are told by their bytes.
const READ: usize = 40;

/// A larger file is an illustration, not an icon.
const LARGEST: u64 = 1 << 20;

/// Folders of files that were made from others, or that only tests use.
const SKIPPED: &[&str] = &[
    "node_modules",
    "vendor",
    "dist",
    "build",
    "out",
    "target",
    "test",
    "tests",
    "__tests__",
    "fixtures",
    "testdata",
    "screenshots",
];

/// Folders where any drawing is likely the project's own mark. Not `logos`:
/// that one holds those of other companies.
const BRAND: &[&str] = &["brand", "branding", "logo"];

/// What a file named "logo-…" may add and still be the project's own logo;
/// any other word is the name of whose logo it is.
const VARIANTS: &[&str] = &[
    "beige",
    "black",
    "blue",
    "color",
    "dark",
    "favicon",
    "full",
    "green",
    "icon",
    "ink",
    "large",
    "light",
    "main",
    "mark",
    "mono",
    "paper",
    "red",
    "small",
    "square",
    "symbol",
    "transparent",
    "white",
];

/// Kinds of picture, sharpest first.
const KINDS: &[&str] = &["svg", "png", "webp", "ico", "jpg", "jpeg", "gif"];

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    /// Its path in the project, to say which one it is.
    pub name: String,
    /// The name its copy has once it is picked (`model::icon_image_name`).
    pub copy: String,
}

/// The icons in the project at `dir`, called `project`, best first.
pub fn find(dir: &Path, project: &str) -> Vec<Found> {
    let files = crate::git::ls_all_files(dir).unwrap_or_else(|_| near(dir));
    let mut seen = HashSet::new();
    candidates(&files, project)
        .into_iter()
        .take(READ)
        .filter_map(|name| {
            let path = dir.join(&name);
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() == 0 || meta.len() > LARGEST {
                return None;
            }
            let copy = model::icon_image_name(&std::fs::read(&path).ok()?, &extension(&name)?);
            seen.insert(copy.clone())
                .then_some(Found { path, name, copy })
        })
        .take(MOST)
        .collect()
}

/// Without git, the pictures in the folders a favicon is usually in.
fn near(dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for sub in model::FAVICON_DIRS {
        let Ok(entries) = std::fs::read_dir(dir.join(sub)) else {
            continue;
        };
        files.extend(entries.flatten().filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Some(if sub.is_empty() {
                name
            } else {
                format!("{sub}/{name}")
            })
        }));
    }
    files
}

fn extension(file: &str) -> Option<String> {
    let ext = file.rsplit_once('.')?.1.to_ascii_lowercase();
    KINDS.contains(&ext.as_str()).then_some(ext)
}

/// The files that are likely icons of `project`, best first, one for each set
/// of sizes of the same icon.
fn candidates(files: &[String], project: &str) -> Vec<String> {
    let project = letters(project);
    let mut all: Vec<_> = files
        .iter()
        .filter_map(|file| Some((rank(file, &project)?, file)))
        .collect();
    all.sort();
    let mut sets = HashSet::new();
    all.into_iter()
        .filter(|(r, file)| {
            let folder = file.rsplit_once('/').map_or("", |(d, _)| d);
            sets.insert((folder, r.set.clone()))
        })
        .map(|(_, file)| file.clone())
        .collect()
}

/// Compared field by field, the lowest first.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Rank {
    /// An app icon or favicon, then a logo, then any picture of the brand.
    tier: u8,
    kind: usize,
    depth: usize,
    /// The largest of a set of sizes.
    size: std::cmp::Reverse<u32>,
    /// What the sizes of one icon share.
    set: String,
}

fn rank(file: &str, project: &str) -> Option<Rank> {
    let ext = extension(file)?;
    let mut parts: Vec<String> = file.split('/').map(str::to_ascii_lowercase).collect();
    let name = parts.pop()?;
    if parts.iter().any(|p| SKIPPED.contains(&p.as_str())) {
        return None;
    }
    let stem = &name[..name.len() - ext.len() - 1];
    let words: Vec<&str> = stem
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |word: &str| words.contains(&word);
    // "512", "512x512" or "2x".
    let size = |w: &str| {
        let n = w.split('x').next()?;
        n.parse::<u32>().ok()
    };
    let icon = stem.starts_with("favicon")
        || stem.starts_with("apple-touch-icon")
        || stem.starts_with("android-chrome")
        || has("appicon")
        || (has("app") && has("icon"))
        || (words.first() == Some(&"icon") && words[1..].iter().all(|w| size(w).is_some()));
    let base = letters(stem);
    // The name written out is unreadable at the size of an icon, and a layer
    // of one is not all of it.
    let unfit = [
        "wordmark",
        "horizontal",
        "banner",
        "lockup",
        "email",
        "og",
        "background",
        "foreground",
        "monochrome",
    ]
    .iter()
    .any(|w| has(w));
    let named = base.len() > 3 && project.starts_with(&base);
    let own = has("logo")
        && words.iter().all(|w| {
            *w == "logo"
                || w.starts_with(|c: char| c.is_ascii_digit())
                || VARIANTS.contains(w)
                || project.contains(&letters(w))
        });
    // A photo there is of the brand, not its mark.
    let drawn = matches!(ext.as_str(), "svg" | "png" | "ico");
    let brand = drawn && parts.iter().any(|p| BRAND.contains(&p.as_str()));
    let tier = if icon {
        0
    } else if unfit {
        return None;
    } else if own || named {
        1
    } else if brand {
        2
    } else {
        return None;
    };
    let set = if icon { "icon".into() } else { base };
    Some(Rank {
        tier,
        kind: KINDS.iter().position(|k| *k == ext)?,
        depth: parts.len(),
        size: std::cmp::Reverse(words.iter().filter_map(|w| size(w)).max().unwrap_or(0)),
        set,
    })
}

fn letters(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphabetic)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(files: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        candidates(&files, "northwind-app")
    }

    #[test]
    fn icons_are_found_in_any_folder_best_first() {
        assert_eq!(
            of(&[
                "README.md",
                "assets/brand/mark.png",
                "assets/icons/arrow.svg",
                "apps/portal/public/favicon.ico",
                "assets/northwind.svg",
                "mobile/public/icon.svg",
                "src/photo.png",
            ]),
            [
                "mobile/public/icon.svg",
                "apps/portal/public/favicon.ico",
                "assets/northwind.svg",
                "assets/brand/mark.png",
            ]
        );
    }

    #[test]
    fn the_sizes_of_one_icon_are_offered_once() {
        assert_eq!(
            of(&[
                "public/icon-192.png",
                "public/icon-512x512.png",
                "public/apple-touch-icon.png",
                "public/favicon.ico",
            ]),
            ["public/icon-512x512.png"]
        );
    }

    #[test]
    fn built_files_tests_and_wide_logos_are_left_out() {
        assert_eq!(
            of(&[
                "dist/favicon.svg",
                "web/node_modules/x/icon.svg",
                "tests/logo.png",
                "brand/logo-horizontal.svg",
                "brand/installer-background.png",
                "src/icon-button.svg",
            ]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_logos_of_others_are_left_out() {
        assert_eq!(
            of(&[
                "assets/logos/acme.svg",
                "public/clients/logo-acme.png",
                "public/logo-dark.svg",
                "public/logo-northwind@2x.png",
                "public/brand/team.webp",
            ]),
            ["public/logo-dark.svg", "public/logo-northwind@2x.png"]
        );
    }

    #[test]
    fn the_same_picture_twice_is_one() {
        let dir = std::env::temp_dir().join(format!("arakun-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (file, bytes) in [
            ("public/icon.svg", "<svg/>"),
            ("web/icon.svg", "<svg/>"),
            ("app/icon.png", "png"),
            ("docs/favicon.png", ""),
        ] {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        // Not a repository: the usual folders are looked in.
        let names: Vec<String> = find(&dir, "x").into_iter().map(|f| f.name).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names, ["public/icon.svg", "app/icon.png"]);
    }
}
