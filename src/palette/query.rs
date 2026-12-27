//! What was typed into the palette: a scope prefix (`>` commands, `/` files,
//! `:` settings, `@` people, `#` pull requests), tokens that became chips
//! (`@opus`, a branch name), and the words left to search for.

use crate::t;

/// What the list is limited to, from the first character typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Commands,
    Files,
    Settings,
    People,
    Pulls,
}

impl Scope {
    pub fn from_char(c: char) -> Option<Self> {
        Some(match c {
            '>' => Scope::Commands,
            '/' => Scope::Files,
            ':' => Scope::Settings,
            '@' => Scope::People,
            '#' => Scope::Pulls,
            _ => return None,
        })
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Scope::Commands => ">",
            Scope::Files => "/",
            Scope::Settings => ":",
            Scope::People => "@",
            Scope::Pulls => "#",
        }
    }

    pub fn placeholder(self) -> gpui::SharedString {
        match self {
            Scope::Commands => t!("palette-scope-commands"),
            Scope::Files => t!("palette-scope-files"),
            Scope::Settings => t!("palette-scope-settings"),
            Scope::People => t!("palette-scope-people"),
            Scope::Pulls => t!("palette-scope-pulls"),
        }
    }
}

/// A word that turned into a chip before the query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chip {
    /// A model to ask, by its id (`claude-opus-5-6`) and how it reads.
    Model { id: String, label: String },
    /// A branch or worktree to work in.
    Branch(String),
}

/// Models one can name with `@`: the word typed, the id, the label.
pub const MODELS: &[(&str, &str, &str)] = &[
    // l10n: product names
    ("opus", "claude-opus-5-6", "Opus 5.6"),
    // l10n: product names
    ("sonnet", "claude-sonnet-5-6", "Sonnet 5.6"),
    // l10n: product names
    ("haiku", "claude-haiku-5-5", "Haiku 5.5"),
    // l10n: product names
    ("fable", "claude-fable-5-2", "Fable 5.2"),
];

/// The model a `@word` names, if any: a prefix of three letters or more.
pub fn model_of(word: &str) -> Option<Chip> {
    let w = word.to_lowercase();
    if w.chars().count() < 3 {
        return None;
    }
    MODELS
        .iter()
        .find(|(name, _, _)| name.starts_with(&w))
        .map(|(_, id, label)| Chip::Model {
            id: id.to_string(),
            label: label.to_string(),
        })
}

/// What `take` found at the start of the input.
#[derive(Debug, PartialEq, Eq)]
pub enum Lead {
    Scope(Scope),
    Chip(Chip),
}

/// Takes what should leave the input from its start: a scope character typed
/// first, or a finished word (one followed by a space) that names a model or
/// a known branch. Returns it and the text left.
pub fn take(text: &str, has_scope: bool, branches: &[String]) -> Option<(Lead, String)> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if !has_scope && let Some(scope) = Scope::from_char(first) {
        // `@opus ` is a model, not a person.
        if first == '@'
            && let Some((word, rest)) = text[1..].split_once(' ')
            && let Some(chip) = model_of(word)
        {
            return Some((Lead::Chip(chip), rest.trim_start().to_string()));
        }
        // `/` followed by a path-like word is still a file search, so keep it.
        return Some((Lead::Scope(scope), chars.as_str().trim_start().to_string()));
    }
    let (word, rest) = text.split_once(' ')?;
    if let Some(name) = word.strip_prefix('@')
        && let Some(chip) = model_of(name)
    {
        return Some((Lead::Chip(chip), rest.trim_start().to_string()));
    }
    if is_branch_word(word, branches) {
        return Some((
            Lead::Chip(Chip::Branch(word.to_string())),
            rest.trim_start().to_string(),
        ));
    }
    None
}

/// A finished model word typed in the People scope. Typing `@opus ` a key at
/// a time sets that scope at the `@`, before the word exists, so the word is
/// read here, the same way `take` reads a pasted `@opus `. A bare `@` still
/// opens People right away.
pub fn model_in_people(text: &str) -> Option<(Chip, String)> {
    let (word, rest) = text.split_once(' ')?;
    let chip = model_of(word)?;
    Some((chip, rest.trim_start().to_string()))
}

/// A branch worth a chip: one the repository has, not the default one (which
/// is where work goes anyway), and long enough not to be an everyday word.
fn is_branch_word(word: &str, branches: &[String]) -> bool {
    word.chars().count() >= 4
        && !matches!(word, "main" | "master")
        && (word.contains('-') || word.contains('/'))
        && branches.iter().any(|b| b == word)
}

/// Whether the words read as a question to answer rather than a search.
pub fn is_question(text: &str) -> bool {
    let t = text.trim();
    if t.ends_with('?') && t.split_whitespace().count() >= 2 {
        return true;
    }
    let first = t.split_whitespace().next().unwrap_or("").to_lowercase();
    const ASK: &[&str] = &[
        "why", "how", "what", "when", "where", "which", "who", "explain",
    ];
    t.split_whitespace().count() >= 3 && ASK.contains(&first.as_str())
}

/// Whether the words read as something to ask an agent rather than a search.
pub fn is_sentence(text: &str) -> bool {
    is_question(text) || text.split_whitespace().count() > 3
}

/// "move maps to harbor": the project's name and the profile's. English and
/// Spanish verbs, as those are typed.
pub fn move_words(text: &str) -> Option<(String, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let is = |w: &str, any: &[&str]| any.contains(&w.to_lowercase().as_str());
    // l10n: matches what is typed
    if !is(words.first()?, &["move", "put", "mueve", "mover", "pon"]) {
        return None;
    }
    // The last one, so a project named "back to school" keeps its name.
    // l10n: matches what is typed
    let at = words
        .iter()
        .rposition(|w| is(w, &["to", "in", "into", "a", "en"]))?;
    let (what, to) = (words[1..at.max(1)].join(" "), words[at + 1..].join(" "));
    (!what.is_empty() && !to.is_empty()).then_some((what, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_names_a_project_and_a_profile() {
        let m = |t: &str| move_words(t);
        assert_eq!(
            m("move maps to harbor"),
            Some(("maps".into(), "harbor".into()))
        );
        assert_eq!(
            m("mueve maps a Side projects"),
            Some(("maps".into(), "Side projects".into()))
        );
        assert_eq!(
            m("put back to school in Studio"),
            Some(("back to school".into(), "Studio".into()))
        );
        for t in ["move", "move to harbor", "move maps to", "remove maps to x"] {
            assert_eq!(m(t), None, "{t}");
        }
    }

    #[test]
    fn four_words_or_a_question_is_for_an_agent() {
        assert!(is_sentence("why is it slow?"));
        assert!(is_sentence("fix the login redirect"));
        assert!(!is_sentence("toggle side bar"));
        assert!(!is_sentence("harbor"));
    }

    fn branches() -> Vec<String> {
        vec!["main".into(), "phone-local".into(), "lab-knobs".into()]
    }

    #[test]
    fn a_first_character_sets_the_scope() {
        assert_eq!(
            take("> re", false, &[]),
            Some((Lead::Scope(Scope::Commands), "re".into()))
        );
        assert_eq!(
            take("/island card", false, &[]),
            Some((Lead::Scope(Scope::Files), "island card".into()))
        );
        assert_eq!(
            take(":", false, &[]),
            Some((Lead::Scope(Scope::Settings), String::new()))
        );
        assert_eq!(
            take("@ rik", false, &[]),
            Some((Lead::Scope(Scope::People), "rik".into()))
        );
        assert_eq!(
            take("#64", false, &[]),
            Some((Lead::Scope(Scope::Pulls), "64".into()))
        );
        // Only once.
        assert_eq!(take("> re", true, &[]), None);
    }

    #[test]
    fn a_model_word_becomes_a_chip() {
        assert_eq!(
            take("@opus fix it", false, &[]),
            Some((
                Lead::Chip(Chip::Model {
                    id: "claude-opus-5-6".into(),
                    label: "Opus 5.6".into()
                }),
                "fix it".into()
            ))
        );
        // Not until the word is finished.
        assert_eq!(
            take("@opus", false, &[]),
            Some((Lead::Scope(Scope::People), "opus".into()))
        );
        assert!(matches!(
            take("@hai x", true, &[]),
            Some((Lead::Chip(Chip::Model { .. }), _))
        ));
        assert_eq!(model_of("op"), None);
    }

    /// Replays typing one key at a time the way the palette does: `take`
    /// first, then `model_in_people` while the scope is People.
    fn type_keys(keys: &str) -> (Option<Scope>, Vec<Chip>, String) {
        let (mut scope, mut chips, mut text) = (None, Vec::new(), String::new());
        for c in keys.chars() {
            text.push(c);
            if scope == Some(Scope::People)
                && let Some((chip, rest)) = model_in_people(&text)
            {
                scope = None;
                chips.push(chip);
                text = rest;
            }
            while let Some((lead, rest)) = take(&text, scope.is_some(), &[]) {
                match lead {
                    Lead::Scope(s) => scope = Some(s),
                    Lead::Chip(c) => chips.push(c),
                }
                text = rest;
            }
        }
        (scope, chips, text)
    }

    #[test]
    fn a_model_word_typed_key_by_key_becomes_a_chip() {
        let opus = Chip::Model {
            id: "claude-opus-5-6".into(),
            label: "Opus 5.6".into(),
        };
        // A bare `@` opens People at once.
        assert_eq!(type_keys("@"), (Some(Scope::People), vec![], String::new()));
        // The word stays a person search until it is finished.
        assert_eq!(
            type_keys("@opus"),
            (Some(Scope::People), vec![], "opus".into())
        );
        assert_eq!(
            type_keys("@opus "),
            (None, vec![opus.clone()], String::new())
        );
        assert_eq!(
            type_keys("@opus fix the build"),
            (None, vec![opus], "fix the build".into())
        );
        // A person stays a person.
        assert_eq!(
            type_keys("@rik "),
            (Some(Scope::People), vec![], "rik ".into())
        );
        assert_eq!(
            type_keys("@rik van"),
            (Some(Scope::People), vec![], "rik van".into())
        );
        assert_eq!(model_in_people("op x"), None);
    }

    #[test]
    fn a_known_branch_becomes_a_chip() {
        assert_eq!(
            take("phone-local fix the build", false, &branches()),
            Some((
                Lead::Chip(Chip::Branch("phone-local".into())),
                "fix the build".into()
            ))
        );
        assert_eq!(take("main fix", false, &branches()), None);
        assert_eq!(take("phone-local", false, &branches()), None);
        assert_eq!(take("unknown-branch x", false, &branches()), None);
    }

    #[test]
    fn questions_are_told_from_searches() {
        assert!(is_question("why did CI fail on phone-local?"));
        assert!(is_question("why did the relay build fail"));
        assert!(is_question("is the relay down?"));
        assert!(!is_question("sidebar"));
        assert!(!is_question("island card"));
        assert!(!is_question("how"));
    }
}
