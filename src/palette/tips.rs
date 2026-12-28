//! What an empty palette teaches: the scope characters, the sentences it
//! reads, and the keys that do more than open a row. Without these, nothing
//! on screen says that `>` lists commands or that "remind me…" sets a reminder.

use crate::l10n::Text;

/// One line of the tips under an empty palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    /// What to type first, shown as a key.
    pub lead: &'static str,
    pub label: Text,
    /// What to type, so it stays English: the palette reads English sentences.
    pub example: &'static str,
    /// What a click types into the palette. None when an example alone
    /// would make a draft for something that does not exist.
    pub fill: Option<&'static str>,
}

const fn tip(
    lead: &'static str,
    label: Text,
    example: &'static str,
    fill: Option<&'static str>,
) -> Tip {
    Tip {
        lead,
        label,
        example,
        fill,
    }
}

/// The tips, in the order shown. `cloud` is whether `cloud:` can send work,
/// which needs arakun-pilot set up.
pub fn tips(cloud: bool) -> Vec<Tip> {
    let mut t = vec![
        tip(
            ">",
            Text::Key("palette-tip-commands"),
            // l10n: what is typed
            "> new terminal",
            Some(">"),
        ),
        tip("/", Text::Key("palette-tip-files"), "/ main.rs", Some("/")),
        tip(":", Text::Key("palette-tip-settings"), ": glass", Some(":")),
        tip("@", Text::Key("palette-tip-people"), "@ dani", Some("@")),
        tip("#", Text::Key("palette-tip-pulls"), "#86", Some("#")),
        tip(
            "@opus",
            Text::Key("palette-tip-ask-model"),
            // l10n: what is typed
            "@opus fix the build",
            Some("@opus "),
        ),
    ];
    if cloud {
        t.push(tip(
            "cloud:",
            Text::Key("palette-tip-cloud"),
            // l10n: what is typed
            "cloud: fix the flaky test",
            Some("cloud: "),
        ));
    }
    t.extend([
        tip(
            "when",
            Text::Key("palette-tip-automations"),
            // l10n: what is typed
            "merge #64 when the checks pass",
            None,
        ),
        tip(
            "remind",
            Text::Key("palette-tip-reminders"),
            // l10n: what is typed
            "remind me in 20 min to stretch",
            // l10n: what is typed
            Some("remind me in 20 min to stretch"),
        ),
        tip(
            "to-do:",
            Text::Key("palette-tip-todos"),
            // l10n: what is typed
            "to-do: call Dani",
            Some("to-do: "),
        ),
    ]);
    t
}

/// Keys that act on what is typed or on a row, beyond Enter. Key names stay
/// as they are on the keyboard.
pub const KEYS: &[(&[&str], Text)] = &[
    (&["Ctrl", "↵"], Text::Key("palette-tip-key-ask")),
    (&["→"], Text::Key("palette-tip-key-actions")),
    (&["Space"], Text::Key("palette-tip-key-select")),
];

#[cfg(test)]
mod tests {
    use super::super::query::{self, Lead, Scope};
    use super::*;

    #[test]
    fn every_scope_has_a_tip_that_types_it() {
        let t = tips(false);
        for c in ['>', '/', ':', '@', '#'] {
            let scope = Scope::from_char(c).unwrap();
            let tip = t
                .iter()
                .find(|t| t.lead == scope.glyph())
                .unwrap_or_else(|| panic!("no tip for {c}"));
            let fill = tip.fill.unwrap();
            assert!(
                matches!(query::take(fill, false, &[]), Some((Lead::Scope(s), _)) if s == scope),
                "{fill} does not open {scope:?}"
            );
        }
    }

    #[test]
    fn the_examples_read_as_what_they_show() {
        let t = tips(true);
        let find = |label: Text| t.iter().find(|t| t.label == label).unwrap();
        assert!(matches!(
            query::take(
                find(Text::Key("palette-tip-ask-model")).fill.unwrap(),
                false,
                &[]
            ),
            Some((Lead::Chip(query::Chip::Model { .. }), _))
        ));
        assert_eq!(
            super::super::cloud::parse(find(Text::Key("palette-tip-cloud")).example),
            Some("fix the flaky test")
        );
        assert_eq!(
            super::super::todos::parse(find(Text::Key("palette-tip-todos")).example).as_deref(),
            Some("call Dani")
        );
        assert!(
            crate::automation::sentence::parse(
                find(Text::Key("palette-tip-automations")).example,
                Some("o/r"),
                &[]
            )
            .is_some()
        );
        let clock = crate::automation::sentence::Clock::system(1_800_000_000);
        assert!(
            crate::automation::sentence::parse_reminder(
                find(Text::Key("palette-tip-reminders")).example,
                &clock
            )
            .is_some()
        );
    }

    #[test]
    fn cloud_shows_only_when_it_can_send() {
        assert!(!tips(false).iter().any(|t| t.lead == "cloud:"));
        assert!(tips(true).iter().any(|t| t.lead == "cloud:"));
    }
}
