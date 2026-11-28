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
    // Scenes drawn with the kit: one to turn around, one that tells a story.
    Starter {
        file: "orrery.html",
        source: include_str!("../../artifacts-kit/examples/orrery.html"),
    },
    Starter {
        file: "billing.html",
        source: include_str!("../../artifacts-kit/examples/billing.html"),
    },
    // Diagrams laid out by the kit: one told in steps, one map with frames.
    Starter {
        file: "pipeline.html",
        source: include_str!("../../artifacts-kit/examples/pipeline.html"),
    },
    Starter {
        file: "architecture.html",
        source: include_str!("../../artifacts-kit/examples/architecture.html"),
    },
    // Pages made of numbers and words: stats and charts, a report, a deck.
    Starter {
        file: "dashboard.html",
        source: include_str!("../../artifacts-kit/examples/dashboard.html"),
    },
    Starter {
        file: "report.html",
        source: include_str!("../../artifacts-kit/examples/report.html"),
    },
    Starter {
        file: "deck.html",
        source: include_str!("../../artifacts-kit/examples/deck.html"),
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

    #[test]
    fn diagrams_keep_their_text_out_of_the_markup() {
        // The Mermaid text sits in a script the browser does not run, where
        // "-->" and "<br/>" are plain text; the page then asks the kit for it.
        for name in ["pipeline", "architecture"] {
            let source = find(name).unwrap().source;
            assert!(
                source.contains(r#"<script type="text/plain" id="graph">"#),
                "{name}"
            );
            assert!(source.contains(r##"arakun.diagram("#graph""##), "{name}");
        }
    }
}
