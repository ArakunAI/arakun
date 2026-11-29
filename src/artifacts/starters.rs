//! Artifacts that ship with Arakun, so every project has one to look at and
//! Change has a page to copy into the project.

pub struct Starter {
    /// The file name it gets when copied into a project's `artifacts/`.
    pub file: &'static str,
    pub source: &'static str,
}

pub const ALL: &[Starter] = &[
    Starter {
        file: "hello.html",
        source: include_str!("../../artifacts/hello.html"),
    },
    // Scenes drawn with the kit: one to turn around, a loop, a paper look, a
    // guided one with labels and a camera, and soft organic bodies.
    Starter {
        file: "orrery.html",
        source: include_str!("../../artifacts/orrery.html"),
    },
    Starter {
        file: "billing.html",
        source: include_str!("../../artifacts/billing.html"),
    },
    Starter {
        file: "cpu.html",
        source: include_str!("../../artifacts/cpu.html"),
    },
    Starter {
        file: "ec2.html",
        source: include_str!("../../artifacts/ec2.html"),
    },
    Starter {
        file: "raccoon.html",
        source: include_str!("../../artifacts/raccoon.html"),
    },
    // Pages made of numbers and words: stats and charts, a report, a deck.
    Starter {
        file: "dashboard.html",
        source: include_str!("../../artifacts/dashboard.html"),
    },
    Starter {
        file: "report.html",
        source: include_str!("../../artifacts/report.html"),
    },
    Starter {
        file: "deck.html",
        source: include_str!("../../artifacts/deck.html"),
    },
];

/// A starter by its file name, with or without `.html`.
pub fn find(file: &str) -> Option<&'static Starter> {
    let stem = |f: &str| f.strip_suffix(".html").unwrap_or(f).to_string();
    ALL.iter().find(|s| stem(s.file) == stem(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::{export, list};

    #[test]
    fn starters_name_themselves_and_stand_alone() {
        assert!(!ALL.is_empty());
        for s in ALL {
            let (title, about) = list::meta(s.source);
            assert!(title.is_some() && about.is_some(), "{}", s.file);
            // Nothing beside them is served, so they may load nothing.
            let problems = export::check(s.source, std::path::Path::new("."));
            assert!(problems.is_empty(), "{}: {problems:?}", s.file);
        }
    }

    #[test]
    fn find_takes_either_spelling() {
        assert!(find("hello").is_some());
        assert!(find("hello.html").is_some());
        assert!(find("nope").is_none());
    }
}
