//! Templates the person saved from their bots. One is what New bot fills its
//! form with: the bot without what is only its own, its memory, queue, chats
//! and repositories.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::automation::Automation;
use super::autonomy::Autonomy;
use super::record::{Agent, Picture};
use crate::stored::{self, Keep};

const FILE: &str = "templates.json";
/// The longest name and line a template takes: they fit its row.
pub const TITLE_MAX: usize = 40;
pub const LINE_MAX: usize = 120;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub title: String,
    #[serde(default)]
    pub line: String,
    /// The name its bots start with.
    pub name: String,
    #[serde(default)]
    pub identity: String,
    #[serde(default)]
    pub picture: Picture,
    #[serde(default)]
    pub autonomy: Autonomy,
    #[serde(default)]
    pub agent: Agent,
    #[serde(default)]
    pub automations: Vec<Automation>,
}

impl Template {
    /// The template without what belongs to one bot: the repositories its
    /// automations name, their runs, and what waits for one pull request.
    fn cleaned(mut self) -> Template {
        self.automations.retain_mut(|a| {
            let had_events = !a.on.is_empty();
            a.on.retain(|t| t.subject.is_none());
            for t in &mut a.on {
                t.repos.clear();
            }
            let left = a.schedule.is_some() || !had_events || !a.on.is_empty();
            let mut new = Automation::new(&a.name, &a.prompt, 0);
            new.schedule = a.schedule.take();
            new.on = std::mem::take(&mut a.on);
            new.runs_in = a.runs_in;
            new.precheck = a.precheck.take();
            new.enabled = a.enabled;
            let keep = left && !a.once;
            *a = new;
            keep
        });
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Templates {
    pub list: Vec<Template>,
}

fn file(root: &Path) -> stored::File<Templates> {
    stored::File::at(root.join(FILE), Keep::Yes, false)
}

pub fn list(root: &Path) -> Vec<Template> {
    file(root).load().list
}

/// Saves `new`, in place of the one with its title when there is one.
pub fn save(root: &Path, new: Template) -> Result<(), String> {
    let (title, line) = check(&new.title, &new.line)?;
    let new = Template {
        title,
        line,
        ..new.cleaned()
    };
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    file(root)
        .edit(|all| {
            match all
                .list
                .iter_mut()
                .find(|t| t.title.eq_ignore_ascii_case(&new.title))
            {
                Some(old) => *old = new,
                None => all.list.push(new),
            }
            (true, ())
        })
        .map_err(|e| e.to_string())
}

/// `title` and `line` as they are kept: one line each, not too long.
fn check(title: &str, line: &str) -> Result<(String, String), String> {
    let (title, line) = (title.trim(), line.trim());
    if title.is_empty() {
        return Err("a template needs a name".into());
    }
    for (what, max) in [(title, TITLE_MAX), (line, LINE_MAX)] {
        if what.chars().count() > max || what.chars().any(char::is_control) {
            return Err(format!("one line of at most {max} characters"));
        }
    }
    Ok((title.to_string(), line.to_string()))
}

/// Gives the template titled `from` the name `to`, which no other may have.
pub fn rename(root: &Path, from: &str, to: &str) -> Result<(), String> {
    let (to, _) = check(to, "")?;
    file(root)
        .edit(|all| {
            let taken = all
                .list
                .iter()
                .any(|t| t.title != from && t.title.eq_ignore_ascii_case(&to));
            if taken {
                return (
                    false,
                    Err(format!("there is a template called {to} already")),
                );
            }
            for t in all.list.iter_mut().filter(|t| t.title == from) {
                t.title.clone_from(&to);
            }
            (true, Ok(()))
        })
        .map_err(|e| e.to_string())?
}

/// Takes out the template titled `title`. The bots made from it stay.
pub fn remove(root: &Path, title: &str) -> Result<(), String> {
    file(root)
        .edit(|all| {
            let before = all.list.len();
            all.list.retain(|t| t.title != title);
            (all.list.len() != before, ())
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::event::Trigger;

    fn template(title: &str) -> Template {
        let mut mine = Automation::new("Checks", "fix it", 7);
        mine.on = vec![Trigger::parse("ci_failed in=a/b author=me").unwrap()];
        mine.enabled = false;
        mine.checked = 9;
        let mut one = Automation::new("That one", "watch it", 7);
        let mut t = Trigger::parse("ci_failed").unwrap();
        t.subject = Some("a/b#4".into());
        one.on = vec![t];
        let mut wait = Automation::new("Later", "ask again", 7);
        wait.once = true;
        Template {
            title: title.into(),
            line: " Mine ".into(),
            name: "Pip".into(),
            identity: "Looks after PRs".into(),
            picture: Picture::default(),
            autonomy: Autonomy::default(),
            agent: Agent::default(),
            automations: vec![mine, one, wait],
        }
    }

    #[test]
    fn a_saved_template_leaves_out_what_is_one_bots_own() {
        let t = crate::stored::tests::scratch("bots-templates");
        assert!(list(t.as_path()).is_empty());
        save(t.as_path(), template(" Caretaker ")).unwrap();
        let all = list(t.as_path());
        assert_eq!(
            (all[0].title.as_str(), all[0].line.as_str()),
            ("Caretaker", "Mine")
        );
        let [a] = all[0].automations.as_slice() else {
            panic!("{:?}", all[0].automations);
        };
        assert_eq!(
            (a.name.as_str(), a.enabled, a.checked),
            ("Checks", false, 0)
        );
        assert!(a.on[0].repos.is_empty() && a.on[0].only_mine());
    }

    #[test]
    fn the_same_name_saves_over_and_removing_leaves_the_rest() {
        let t = crate::stored::tests::scratch("bots-templates-same");
        save(t.as_path(), template("Caretaker")).unwrap();
        save(t.as_path(), template("Notes")).unwrap();
        let mut again = template("caretaker");
        again.name = "Nora".into();
        save(t.as_path(), again).unwrap();
        let names: Vec<_> = list(t.as_path()).into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["Nora", "Pip"]);
        assert!(rename(t.as_path(), "Notes", "caretaker").is_err(), "taken");
        rename(t.as_path(), "Notes", "Weekly notes").unwrap();
        remove(t.as_path(), "Weekly notes").unwrap();
        assert_eq!(list(t.as_path()).len(), 1);
        assert!(save(t.as_path(), template(" ")).is_err());
        assert!(save(t.as_path(), template(&"x".repeat(TITLE_MAX + 1))).is_err());
    }
}
