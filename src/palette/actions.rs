//! What → offers on a row: the actions of its kind, each with a letter.

use super::item::{Item, Kind, Preview, Target};
use crate::l10n::Text;

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Go(Target),
    Pin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub label: Text,
    pub icon: &'static str,
    /// The letter that picks it while the menu is open.
    pub key: char,
    pub what: Do,
}

fn a(label: Text, icon: &'static str, key: char, what: Do) -> Action {
    Action {
        label,
        icon,
        key,
        what,
    }
}

/// The actions for `item`, the default (what Enter does) first. `pinned`
/// says whether it is pinned now; `read_only` hides GitHub writes.
pub fn for_item(item: &Item, pinned: bool, read_only: bool) -> Vec<Action> {
    let open = |label, icon| a(label, icon, 'o', Do::Go(item.target.clone()));
    let mut out = Vec::new();
    match (&item.kind, &item.target) {
        (Kind::Run, Target::Run { root, id }) => {
            out.push(a(
                Text::Key("palette-action-fix-with-agent"),
                "sparkles",
                'f',
                Do::Go(Target::FixRun {
                    root: root.clone(),
                    id: *id,
                }),
            ));
            out.push(open(Text::Key("palette-action-open-in-runs"), "activity01"));
            if !read_only {
                out.push(a(
                    Text::Key("palette-action-rerun"),
                    "play",
                    'r',
                    Do::Go(Target::Rerun {
                        root: root.clone(),
                        id: *id,
                    }),
                ));
            }
            if let Preview::Run { log, .. } = &item.preview
                && !log.is_empty()
            {
                out.push(a(
                    Text::Key("palette-action-copy-log"),
                    "copy01",
                    'c',
                    Do::Go(Target::Copy(log.join("\n"))),
                ));
            }
        }
        (Kind::Pull, Target::Pull(r)) => {
            out.push(open(
                Text::Key("palette-action-open-in-github-tab"),
                "github",
            ));
            out.push(a(
                Text::Key("palette-action-open-on-github"),
                "globe",
                'w',
                Do::Go(Target::Url(r.url())),
            ));
            out.push(a(
                Text::Key("palette-action-copy-link"),
                "link01",
                'c',
                Do::Go(Target::Copy(r.url())),
            ));
            out.push(a(
                Text::Key("palette-action-ask-review"),
                "sparkles",
                'a',
                Do::Go(Target::Ask {
                    prompt: format!(
                        // l10n: a prompt to the agent
                        "Review {} {} ({}) and tell me what to change.",
                        match r.kind {
                            // l10n: a prompt to the agent
                            crate::github::pr::ItemKind::Pull => "pull request",
                            crate::github::pr::ItemKind::Issue => "issue",
                        },
                        r.label(),
                        item.title
                    ),
                    model: None,
                    branch: None,
                }),
            ));
            // Shown read-only too: picking it says why nothing is sent.
            if r.kind == crate::github::pr::ItemKind::Pull {
                out.push(a(
                    if read_only {
                        Text::Key("palette-action-merge-read-only")
                    } else {
                        Text::Key("palette-action-merge")
                    },
                    "git-merge",
                    'm',
                    Do::Go(Target::Merge(r.clone())),
                ));
            }
        }
        (Kind::File | Kind::Symbol, Target::File { path, line }) => {
            out.push(open(
                if line.is_some() {
                    Text::Key("palette-action-open-at-line")
                } else {
                    Text::Key("palette-action-open")
                },
                "file01",
            ));
            out.push(a(
                Text::Key("palette-action-ask-about"),
                "sparkles",
                'a',
                Do::Go(Target::Ask {
                    prompt: match line {
                        // l10n: a prompt to the agent
                        Some(l) => format!("Explain {}:{l} and how it is used.", path.display()),
                        // l10n: a prompt to the agent
                        None => format!("Explain what {} does.", path.display()),
                    },
                    model: None,
                    branch: None,
                }),
            ));
            out.push(a(
                Text::Key("palette-action-copy-path"),
                "copy01",
                'c',
                Do::Go(Target::Copy(path.display().to_string())),
            ));
        }
        (Kind::Session, _) => {
            out.push(open(Text::Key("palette-action-open"), "message01"));
            out.push(a(
                Text::Key("palette-action-copy-title"),
                "copy01",
                'c',
                Do::Go(Target::Copy(item.title.to_string())),
            ));
        }
        (Kind::Memory, _) => {
            out.push(open(Text::Key("palette-action-open-memory"), "bot"));
            if let Preview::Memory { body, id, .. } = &item.preview {
                out.push(a(
                    Text::Key("palette-action-copy"),
                    "copy01",
                    'c',
                    Do::Go(Target::Copy(body.clone())),
                ));
                out.push(a(
                    Text::Key("palette-action-ask-with"),
                    "sparkles",
                    'a',
                    Do::Go(Target::Ask {
                        // l10n: a prompt to the agent
                        prompt: format!("Using memory {id} ({}), ", item.title),
                        model: None,
                        branch: None,
                    }),
                ));
            }
        }
        (Kind::Branch, Target::Branch(name)) => {
            out.push(open(
                Text::Key("palette-action-open-in-branches"),
                "git-branch",
            ));
            out.push(a(
                Text::Key("palette-action-new-session-branch"),
                "comment-add01",
                'n',
                Do::Go(Target::Ask {
                    prompt: String::new(),
                    model: None,
                    branch: Some(name.clone()),
                }),
            ));
            out.push(a(
                Text::Key("palette-action-copy-name"),
                "copy01",
                'c',
                Do::Go(Target::Copy(name.clone())),
            ));
        }
        (Kind::Setting, _) if matches!(item.target, Target::OpenSetting(_)) => out.push(open(
            Text::Key("palette-action-open-in-settings"),
            "settings01",
        )),
        (Kind::Setting, _) => out.push(a(
            Text::Key("palette-action-toggle"),
            "preference-horizontal",
            't',
            Do::Go(item.target.clone()),
        )),
        (Kind::Card | Kind::Rule, _) => {
            out.push(open(Text::Key("palette-action-run"), "arrow-turn-forward"))
        }
        _ => out.push(open(Text::Key("palette-action-open"), "arrow-turn-forward")),
    }
    if item.kind != Kind::Card && item.kind != Kind::Rule {
        out.push(a(
            if pinned {
                Text::Key("palette-action-unpin")
            } else {
                Text::Key("palette-action-pin")
            },
            if pinned { "pin-off" } else { "pin" },
            'p',
            Do::Pin,
        ));
    }
    out
}

/// Whether → goes into a page of its own for this row rather than opening actions.
pub fn drills(item: &Item) -> bool {
    matches!(item.kind, Kind::Project | Kind::Person) || matches!(item.target, Target::Branches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::pr::{ItemKind, ItemRef};

    fn pull() -> Item {
        Item::new(
            "pull:o/r#64",
            Kind::Pull,
            "fix(tools): format only arakun",
            Target::Pull(ItemRef {
                repo: "o/r".into(),
                number: 64,
                kind: ItemKind::Pull,
            }),
        )
    }

    #[test]
    fn pulls_offer_merge_and_say_when_read_only() {
        let w = for_item(&pull(), false, false);
        assert!(w.iter().any(|a| a.label.english() == "Merge…"));
        let r = for_item(&pull(), false, true);
        assert!(r.iter().any(|a| a.label.english() == "Merge… (read-only)"));
        assert_eq!(w[0].label.english(), "Open in GitHub tab");
        assert_eq!(w.last().unwrap().what, Do::Pin);
    }

    fn review_prompt(item: &Item) -> String {
        let acts = for_item(item, false, false);
        let ask = acts
            .iter()
            .find(|a| a.label.english() == "Ask an agent to review");
        match ask.map(|a| &a.what) {
            Some(Do::Go(Target::Ask { prompt, .. })) => prompt.clone(),
            _ => panic!("no review action"),
        }
    }

    #[test]
    fn review_prompt_names_the_item_kind() {
        assert!(review_prompt(&pull()).starts_with("Review pull request o/r#64 "));
        let issue = Item::new(
            "issue:o/r#9",
            Kind::Pull,
            "crash on start",
            Target::Pull(ItemRef {
                repo: "o/r".into(),
                number: 9,
                kind: ItemKind::Issue,
            }),
        );
        assert!(review_prompt(&issue).starts_with("Review issue o/r#9 "));
        assert!(
            !for_item(&issue, false, false)
                .iter()
                .any(|a| a.label.english().starts_with("Merge"))
        );
    }

    #[test]
    fn letters_are_unique_per_menu() {
        let acts = for_item(&pull(), true, false);
        let mut keys: Vec<char> = acts.iter().map(|a| a.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), acts.len());
        assert_eq!(acts.last().unwrap().label.english(), "Unpin");
    }

    #[test]
    fn runs_lead_with_fix() {
        let item = Item::new(
            "run:1",
            Kind::Run,
            "relay · CI #4812",
            Target::Run {
                root: "/r".into(),
                id: 1,
            },
        );
        let acts = for_item(&item, false, false);
        assert_eq!(acts[0].label.english(), "Fix with agent");
        assert!(acts.iter().any(|a| a.label.english() == "Re-run"));
        assert!(
            !for_item(&item, false, true)
                .iter()
                .any(|a| a.label.english() == "Re-run")
        );
    }

    #[test]
    fn projects_and_people_drill_in() {
        let p = Item::new("project:0", Kind::Project, "app", Target::Project(0));
        assert!(drills(&p));
        assert!(!drills(&pull()));
    }
}
