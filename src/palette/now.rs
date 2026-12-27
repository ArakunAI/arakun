//! What the palette's home shows of the window while it is open: the
//! requests agents wait on, the session on screen and the profiles. The
//! shell hands it over (`Now`) and again when it changes.

use std::path::PathBuf;

use gpui::SharedString;

use super::item::Target;
use super::rank;
use crate::t;

/// A project's icon.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub image: Option<PathBuf>,
    pub bits: u64,
    pub color: gpui::Hsla,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub asks: Vec<Ask>,
    pub here: Option<Here>,
    /// `None` while the sidebar doesn't group projects in profiles.
    pub groups: Option<Groups>,
}

/// What a session waits on.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub env: PathBuf,
    pub session: SharedString,
    /// The request's id: an answer is only for the request it was picked on.
    pub call: String,
    /// The session's title.
    pub title: SharedString,
    pub place: SharedString,
    pub badge: Badge,
    pub asks: SharedString,
    /// The command or the files it is about.
    pub code: Vec<String>,
    /// What the agent said before it asked.
    pub why: Option<SharedString>,
    /// Empty when it can only be answered in the session.
    pub choices: Vec<SharedString>,
    pub open: Target,
}

impl Ask {
    fn is(&self, other: &Ask) -> bool {
        self.session == other.session && self.call == other.call
    }
}

/// `new` in the order of `old`, the ones that just came last: the pile keeps
/// its order while the person goes through it.
pub fn keep_order(old: &[Ask], mut new: Vec<Ask>) -> Vec<Ask> {
    new.sort_by_key(|a| old.iter().position(|o| o.is(a)).unwrap_or(old.len()));
    new
}

/// Where the pile stands once `old` became `new`: on the same request, or on
/// the one that took its place. `at` is in `old`.
pub fn follow(old: &[Ask], new: &[Ask], at: usize) -> usize {
    old.get(at)
        .and_then(|o| new.iter().position(|n| n.is(o)))
        .unwrap_or(if at < new.len() { at } else { 0 })
}

/// The session on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Here {
    /// Its row's key.
    // Not a secret: the row's id.
    pub key: String,
    pub title: SharedString,
    pub working: bool,
    /// Done and all, of the task list its agent keeps.
    pub steps: Option<(usize, usize)>,
    pub added: u32,
    pub removed: u32,
}

/// A project as the profiles list it.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub path: PathBuf,
    pub name: SharedString,
    pub badge: Badge,
    pub open: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub id: String,
    pub name: SharedString,
    pub projects: Vec<Member>,
    /// A session in it waits on the person or failed.
    pub needs: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Groups {
    pub tiles: Vec<Tile>,
    /// The projects in no profile.
    pub others: Vec<Member>,
    /// The profile the sidebar shows; `None` for All projects.
    pub shown: Option<String>,
}

/// A profile, or none, on either side of a move.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub id: Option<String>,
    pub name: SharedString,
    pub projects: Vec<Member>,
}

/// "move maps to harbor", understood.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    pub project: Member,
    pub from: Side,
    pub to: Side,
}

/// How well `name` answers to what was typed; 0 is not at all.
fn answers(name: &str, typed: &str) -> i32 {
    let (name_l, typed_l) = (name.to_lowercase(), typed.to_lowercase());
    if name_l == typed_l {
        4
    } else if name_l.starts_with(&typed_l) {
        3
    } else if rank::contains_words(name, typed) {
        2
    } else if rank::score_slips(name, "", typed).is_some() {
        1
    } else {
        0
    }
}

/// The best of `all` for `typed`, the first of equals.
fn best<T>(all: impl Iterator<Item = (i32, T)>) -> Option<T> {
    let mut out: Option<(i32, T)> = None;
    for (score, x) in all.filter(|(s, _)| *s > 0) {
        if out.as_ref().is_none_or(|(s, _)| score > *s) {
            out = Some((score, x));
        }
    }
    out.map(|(_, x)| x)
}

impl Groups {
    fn sides(&self) -> Vec<Side> {
        let mut out: Vec<Side> = self
            .tiles
            .iter()
            .map(|t| Side {
                id: Some(t.id.clone()),
                name: t.name.clone(),
                projects: t.projects.clone(),
            })
            .collect();
        out.push(Side {
            id: None,
            name: t!("profiles-others"),
            projects: self.others.clone(),
        });
        out
    }

    /// The move `what` to `to` names, if both are there and it is one.
    pub fn plan(&self, what: &str, to: &str) -> Option<Move> {
        let sides = self.sides();
        let to = best(sides.iter().map(|s| (answers(&s.name, to), s)))?;
        let (from, project) = best(
            sides
                .iter()
                .flat_map(|s| s.projects.iter().map(move |p| (s, p)))
                .map(|(s, p)| (answers(&p.name, what), (s, p))),
        )?;
        (from.id != to.id).then(|| Move {
            project: project.clone(),
            from: from.clone(),
            to: to.clone(),
        })
    }

    pub fn tile(&self, id: &str) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn badge() -> Badge {
        Badge {
            image: None,
            bits: 0,
            color: gpui::black(),
        }
    }

    fn ask(session: &str, call: &str) -> Ask {
        Ask {
            env: "/p".into(),
            session: session.to_string().into(),
            call: call.into(),
            title: "t".into(),
            place: "p".into(),
            badge: badge(),
            asks: "Run it?".into(),
            code: Vec::new(),
            why: None,
            choices: Vec::new(),
            open: Target::Nothing,
        }
    }

    fn calls(asks: &[Ask]) -> Vec<&str> {
        asks.iter().map(|a| a.call.as_str()).collect()
    }

    #[test]
    fn the_pile_keeps_its_order_and_new_requests_go_last() {
        let old = vec![ask("a", "1"), ask("b", "2"), ask("c", "3")];
        // a was answered and asks again; the shell lists it first.
        let new = keep_order(&old, vec![ask("a", "4"), ask("c", "3"), ask("b", "2")]);
        assert_eq!(calls(&new), ["2", "3", "4"]);
    }

    #[test]
    fn the_pile_stays_on_its_request_or_takes_the_next() {
        let old = vec![ask("a", "1"), ask("b", "2"), ask("c", "3")];
        // One before it left: still on the same one.
        assert_eq!(follow(&old, &[ask("b", "2"), ask("c", "3")], 1), 0);
        // It was answered: the one after it.
        assert_eq!(follow(&old, &[ask("a", "1"), ask("c", "3")], 1), 1);
        // The last was answered: back to the first.
        assert_eq!(follow(&old, &[ask("a", "1"), ask("b", "2")], 2), 0);
        assert_eq!(follow(&old, &[], 2), 0);
    }

    fn member(name: &str) -> Member {
        Member {
            path: format!("/p/{name}").into(),
            name: name.to_string().into(),
            badge: badge(),
            open: Target::Nothing,
        }
    }

    fn groups() -> Groups {
        let tile = |id: &str, name: &str, projects: &[&str]| Tile {
            id: id.into(),
            name: name.to_string().into(),
            projects: projects.iter().map(|p| member(p)).collect(),
            needs: false,
        };
        Groups {
            tiles: vec![
                tile("1", "Harbor", &["harbor-web", "harbor-api"]),
                tile("2", "Studio", &["maps", "tiles"]),
            ],
            others: vec![member("notes")],
            shown: None,
        }
    }

    #[test]
    fn a_move_is_understood_with_its_two_sides() {
        let names = |what: &str, to: &str| {
            groups()
                .plan(what, to)
                .map(|m| (m.project.name.to_string(), m.from.id, m.to.id))
        };
        let id = |s: &str| Some(s.to_string());
        assert_eq!(
            names("maps", "harbor"),
            Some(("maps".into(), id("2"), id("1")))
        );
        assert_eq!(
            names("Notes", "stud"),
            Some(("notes".into(), None, id("2")))
        );
        // A slip, and out of a profile.
        assert_eq!(names("mpas", "other"), Some(("maps".into(), id("2"), None)));
        // It is there already, or there is no such place.
        assert_eq!(names("maps", "studio"), None);
        assert_eq!(names("maps", "moon"), None);
        assert_eq!(names("ghost", "harbor"), None);
    }
}
