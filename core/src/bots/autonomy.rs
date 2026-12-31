//! What a bot may do alone. The person picks it for each bot; Arakun holds
//! the bot and its workers to it (`gate.rs`), so it is one setting and not a
//! line in a prompt.

use serde::{Deserialize, Serialize};

/// From the strictest, so the least of several is the one that counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Never,
    Ask,
    Alone,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Never, Level::Ask, Level::Alone];

    /// Its word in the CLI.
    pub fn word(self) -> &'static str {
        match self {
            Level::Never => "never",
            Level::Ask => "ask",
            Level::Alone => "alone",
        }
    }

    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.word() == s)
    }
}

/// What a bot can do that the person may want to decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Change code on this computer.
    Code,
    Push,
    /// Comment, and answer reviews.
    Comment,
    /// Open pull requests and issues, or change them.
    Open,
    /// Merge or approve, push to the default branch, and whatever has no
    /// name here: the choice most people keep to themselves.
    Merge,
    /// Delete branches on GitHub.
    Delete,
}

impl Act {
    pub const ALL: [Act; 6] = [
        Act::Code,
        Act::Push,
        Act::Comment,
        Act::Open,
        Act::Merge,
        Act::Delete,
    ];

    /// Its word in the CLI.
    pub fn word(self) -> &'static str {
        match self {
            Act::Code => "code",
            Act::Push => "push",
            Act::Comment => "comment",
            Act::Open => "open",
            Act::Merge => "merge",
            Act::Delete => "delete",
        }
    }

    pub fn parse(s: &str) -> Option<Act> {
        Act::ALL.into_iter().find(|a| a.word() == s)
    }

    /// What it is, as the bot is told.
    pub fn says(self) -> &'static str {
        match self {
            Act::Code => "change code on this computer",
            Act::Push => "push code",
            Act::Comment => "comment and answer reviews",
            Act::Open => "open or edit pull requests and issues",
            Act::Merge => "merge, approve or push to the default branch",
            Act::Delete => "delete branches on GitHub",
        }
    }
}

/// The three choices the form offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    OnlyTell,
    AskFirst,
    OnItsOwn,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::OnlyTell, Preset::AskFirst, Preset::OnItsOwn];

    /// Its word in the CLI.
    pub fn word(self) -> &'static str {
        match self {
            Preset::OnlyTell => "tell",
            Preset::AskFirst => "ask",
            Preset::OnItsOwn => "own",
        }
    }

    pub fn parse(s: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.word() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Autonomy {
    pub code: Level,
    pub push: Level,
    pub comment: Level,
    pub open: Level,
    pub merge: Level,
    pub delete: Level,
}

impl Default for Autonomy {
    fn default() -> Self {
        Autonomy::of(Preset::AskFirst)
    }
}

impl Autonomy {
    pub fn of(p: Preset) -> Autonomy {
        let (code, out, last) = match p {
            Preset::OnlyTell => (Level::Never, Level::Never, Level::Never),
            Preset::AskFirst => (Level::Alone, Level::Ask, Level::Ask),
            Preset::OnItsOwn => (Level::Alone, Level::Alone, Level::Ask),
        };
        Autonomy {
            code,
            push: out,
            comment: out,
            open: out,
            merge: last,
            delete: last,
        }
    }

    /// The choice it is; None once the person changed one by one.
    pub fn preset(&self) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| Autonomy::of(*p) == *self)
    }

    pub fn get(&self, a: Act) -> Level {
        match a {
            Act::Code => self.code,
            Act::Push => self.push,
            Act::Comment => self.comment,
            Act::Open => self.open,
            Act::Merge => self.merge,
            Act::Delete => self.delete,
        }
    }

    pub fn set(&mut self, a: Act, l: Level) {
        match a {
            Act::Code => self.code = l,
            Act::Push => self.push = l,
            Act::Comment => self.comment = l,
            Act::Open => self.open = l,
            Act::Merge => self.merge = l,
            Act::Delete => self.delete = l,
        }
    }

    /// How far something that is all of `acts` may go: as far as the
    /// strictest of them.
    pub fn allows(&self, acts: &[Act]) -> Level {
        acts.iter()
            .map(|a| self.get(*a))
            .min()
            .unwrap_or(Level::Alone)
    }

    /// Reads the CLI's form: `tell`, `ask` or `own`, or single ones over what
    /// there is: `push=alone,merge=never`.
    pub fn parse(self, s: &str) -> Result<Autonomy, String> {
        if let Some(p) = Preset::parse(s.trim()) {
            return Ok(Autonomy::of(p));
        }
        let mut out = self;
        for part in s.split(',') {
            let (a, l) = part
                .split_once('=')
                .and_then(|(a, l)| Some((Act::parse(a.trim())?, Level::parse(l.trim())?)))
                .ok_or_else(|| {
                    format!(
                        "{} is not one of tell, ask, own, or <code|push|comment|open|merge|delete>=<never|ask|alone>",
                        part.trim()
                    )
                })?;
            out.set(a, l);
        }
        Ok(out)
    }

    /// The CLI's form again.
    pub fn describe(&self) -> String {
        match self.preset() {
            Some(p) => p.word().to_string(),
            None => Act::ALL
                .iter()
                .map(|a| format!("{}={}", a.word(), self.get(*a).word()))
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    /// What the bot and its workers are told about it.
    pub fn told(&self) -> String {
        let of = |l: Level| {
            Act::ALL
                .into_iter()
                .filter(|a| self.get(*a) == l)
                .map(Act::says)
                .collect::<Vec<_>>()
                .join("; ")
        };
        let mut s =
            "What the person lets you do. Arakun enforces it on `git push` and `gh`:".to_string();
        for (l, says) in [
            (Level::Alone, "On your own"),
            (Level::Ask, "Only after their yes"),
            (Level::Never, "Never"),
        ] {
            let acts = of(l);
            if !acts.is_empty() {
                s.push_str(&format!("\n- {says}: {acts}."));
            }
        }
        if Act::ALL.iter().any(|a| self.get(*a) == Level::Ask) {
            s.push_str(
                "\nFor what needs their yes, run the real command once, complete and final. Arakun holds it, asks them in your tasks, does exactly that when they say yes, and tells the Home Chat how it went. So don't ask them yourself, not even \"shall I push it?\", don't run it again and don't look for another way.",
            );
        }
        if self.code == Level::Never {
            s.push_str(
                "\nYou change no code: start no workers and edit nothing outside your folder. Read, and tell them what you would do.",
            );
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_bot_asks_before_anything_leaves_the_computer() {
        let a = Autonomy::default();
        assert_eq!(a.preset(), Some(Preset::AskFirst));
        assert_eq!(a.code, Level::Alone);
        for act in &Act::ALL[1..] {
            assert_eq!(a.get(*act), Level::Ask, "{act:?}");
        }
    }

    #[test]
    fn on_its_own_still_asks_before_it_merges_or_deletes() {
        let a = Autonomy::of(Preset::OnItsOwn);
        assert_eq!(a.push, Level::Alone);
        assert_eq!((a.merge, a.delete), (Level::Ask, Level::Ask));
    }

    #[test]
    fn the_strictest_of_several_counts() {
        let mut a = Autonomy::of(Preset::OnItsOwn);
        assert_eq!(a.allows(&[Act::Push]), Level::Alone);
        assert_eq!(a.allows(&[Act::Push, Act::Delete]), Level::Ask);
        a.delete = Level::Never;
        assert_eq!(a.allows(&[Act::Merge, Act::Delete]), Level::Never);
    }

    #[test]
    fn it_reads_back_as_it_was_written() {
        let base = Autonomy::default();
        for s in ["tell", "ask", "own"] {
            assert_eq!(base.parse(s).unwrap().describe(), s);
        }
        let custom = base.parse("push=alone, merge=never").unwrap();
        assert_eq!(custom.preset(), None);
        assert_eq!(custom.push, Level::Alone);
        assert_eq!(base.parse(&custom.describe()).unwrap(), custom);
        assert!(base.parse("push=maybe").is_err());
        assert!(base.parse("fly=alone").is_err());
    }

    #[test]
    fn a_bot_hears_each_thing_once() {
        for p in Preset::ALL {
            let told = Autonomy::of(p).told();
            for a in Act::ALL {
                assert_eq!(told.matches(a.says()).count(), 1, "{p:?} {a:?}");
            }
        }
        assert!(!Autonomy::of(Preset::OnlyTell).told().contains("their yes"));
        assert!(Autonomy::of(Preset::OnlyTell).told().contains("no workers"));
    }
}
