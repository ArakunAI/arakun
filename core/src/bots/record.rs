//! A bot's record, `bot.json`: who it is and every setting its page has.
//! Settings that later slices build (Who can ask) are here already, so adding
//! their screens never changes the file's shape.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::autonomy::Autonomy;
pub use super::look::Picture;
use super::service::Connection;

/// The longest name the New bot dialog takes.
pub const NAME_MAX: usize = 40;
/// The longest "what it's for" line.
pub const IDENTITY_MAX: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bot {
    /// Its folder's name under `bots/`, made from the first name and kept when
    /// it is renamed.
    pub id: String,
    pub name: String,
    /// What it's for, in the person's words. Every chat is told it, so a
    /// change counts from the next one; `SOUL.md` is what the bot adds.
    pub identity: String,
    pub created: u64,
    pub picture: Picture,
    pub agent: Agent,
    /// What it may do alone. An agent's own permission mode follows from it,
    /// so there is one setting.
    pub autonomy: Autonomy,
    pub computer: Computer,
    /// Off, it keeps everything and runs nothing.
    pub active: bool,
    /// The repositories it looks after. Its automations listen in them unless
    /// they name their own.
    pub repos: Vec<Repo>,
    /// Further projects whose skills load in its chats.
    pub skill_projects: Vec<PathBuf>,
    pub look_around: LookAround,
    pub tidy_memory: TidyMemory,
    /// Days an open item may sit untouched before it shows as gone quiet;
    /// None: never.
    pub stale_after: Option<u8>,
    /// The services besides GitHub the person lets it use.
    pub connections: Vec<Connection>,
    /// People besides the owner it answers. Empty until sharing exists.
    pub who_can_ask: Vec<String>,
    pub notifications: Notifications,
    /// Runs its automations may start in a day on their own; None: as many as
    /// come. Then it stops until tomorrow and says so.
    pub max_runs_a_day: Option<u16>,
    /// The session id of its Home Chat, once it has one.
    pub home_chat: Option<String>,
    /// Its model or reasoning changed while its Home Chat was not running:
    /// the chat takes them when it runs again.
    pub home_is_behind: bool,
    /// The Home Chats `/new` replaced, the last one first.
    pub past_home_chats: Vec<String>,
    /// The person's first message in its Home Chat was answered: its chats
    /// no longer get the first-run rules.
    pub greeted: bool,
}

impl Default for Bot {
    fn default() -> Self {
        Bot {
            id: String::new(),
            name: String::new(),
            identity: String::new(),
            created: 0,
            picture: Picture::default(),
            agent: Agent::default(),
            autonomy: Autonomy::default(),
            computer: Computer::default(),
            active: true,
            repos: Vec::new(),
            skill_projects: Vec::new(),
            look_around: LookAround::default(),
            tidy_memory: TidyMemory::default(),
            stale_after: Some(5),
            connections: Vec::new(),
            who_can_ask: Vec::new(),
            notifications: Notifications::default(),
            max_runs_a_day: Some(20),
            home_chat: None,
            home_is_behind: false,
            past_home_chats: Vec::new(),
            greeted: false,
        }
    }
}

/// The days Stale after offers; anything else read from a file is kept.
pub const STALE_CHOICES: [u8; 4] = [3, 5, 7, 14];

impl Bot {
    /// A new bot named `name`, its picture picked from the name.
    pub fn new(id: &str, name: &str, identity: &str, now: u64) -> Self {
        Bot {
            id: id.to_string(),
            name: name.to_string(),
            identity: identity.to_string(),
            created: now,
            picture: Picture::for_name(name, &[]),
            ..Bot::default()
        }
    }

    /// Leaves the Home Chat among the past ones. False when it had none.
    pub fn retire_home_chat(&mut self) -> bool {
        let Some(old) = self.home_chat.take() else {
            return false;
        };
        self.home_is_behind = false;
        self.past_home_chats.insert(0, old);
        true
    }

    /// Makes `id` the Home Chat; a new one starts on the bot's settings.
    /// False when it already was.
    pub fn set_home_chat(&mut self, id: Option<String>) -> bool {
        let changed = self.home_chat != id;
        self.home_is_behind &= !changed;
        self.home_chat = id;
        changed
    }

    /// The names of its repositories.
    pub fn repo_names(&self) -> Vec<String> {
        self.repos.iter().map(|r| r.name.clone()).collect()
    }

    /// How far it may go in Linear; None when it is not connected.
    pub fn linear(&self) -> Option<super::service::Access> {
        let linear = |c: &&Connection| c.service == super::service::LINEAR;
        self.connections.iter().find(linear).map(|c| c.access)
    }

    /// The folders on this computer with its repositories.
    pub fn projects(&self) -> impl Iterator<Item = &PathBuf> {
        self.repos.iter().filter_map(|r| r.path.as_ref())
    }
}

/// Checks a name the person typed: what is wrong with it, in plain words.
pub fn check_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a bot needs a name".into());
    }
    if name.chars().count() > NAME_MAX {
        return Err(format!("a name has at most {NAME_MAX} characters"));
    }
    if name.chars().any(char::is_control) {
        return Err("a name is one line of text".into());
    }
    Ok(name)
}

/// The agent its chats start on. A chat keeps the agent it started on when
/// this changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    /// The agent's id as `AgentKind::id` writes it (`claude`, `codex`, …).
    pub kind: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub fast: bool,
}

impl Default for Agent {
    fn default() -> Self {
        Agent {
            kind: "claude".into(),
            model: None,
            effort: None,
            fast: false,
        }
    }
}

/// A GitHub repository a bot looks after.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repo {
    /// `owner/name`.
    pub name: String,
    /// The copy on this computer. None: the bot reads it on GitHub and tells,
    /// but has nowhere to fix it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}

/// Where it runs. Only this computer for now; a paired server and a Cloud
/// environment come later, as other variants.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Computer {
    #[default]
    This,
}

/// Read-only runs on a schedule that leave ideas for the person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookAround {
    pub on: bool,
    pub every_hours: u8,
    /// The hours it may run in, local time: `from` inclusive, `to` exclusive.
    pub from_hour: u8,
    pub to_hour: u8,
    pub weekdays_only: bool,
    /// What to look at, in the person's words.
    pub focus: String,
}

impl Default for LookAround {
    fn default() -> Self {
        LookAround {
            on: false,
            every_hours: 4,
            from_hour: 8,
            to_hour: 20,
            weekdays_only: true,
            focus: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TidyMemory {
    pub on: bool,
    pub every: Every,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    #[default]
    Day,
    Week,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub mute: bool,
    pub waiting_on_you: bool,
    /// Named anew in the file: the first ones were saved on, when nobody
    /// could choose it.
    #[serde(rename = "item_finished")]
    pub finished: bool,
    pub could_not_finish: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications {
            mute: false,
            waiting_on_you: true,
            finished: false,
            could_not_finish: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_home_chat_is_kept() {
        let mut b = Bot::new("pip", "Pip", "", 1);
        assert!(!b.retire_home_chat());
        for id in ["a", "b"] {
            b.home_chat = Some(id.into());
            assert!(b.retire_home_chat());
        }
        assert_eq!(
            (b.home_chat, b.past_home_chats),
            (None, vec!["b".into(), "a".into()])
        );
    }

    #[test]
    fn only_the_same_home_chat_still_has_settings_to_take() {
        let mut b = Bot::new("pip", "Pip", "", 1);
        assert!(b.set_home_chat(Some("a".into())));
        b.home_is_behind = true;
        assert!(!b.set_home_chat(Some("a".into())));
        assert!(b.home_is_behind);
        assert!(b.set_home_chat(Some("b".into())));
        assert!(!b.home_is_behind);
    }

    #[test]
    fn a_new_bot_is_on_and_asks_only_what_matters() {
        let b = Bot::new("pip", "Pip", "Looks after my pull requests", 7);
        assert!(b.active);
        assert_eq!(b.autonomy, Autonomy::default());
        assert_eq!(b.stale_after, Some(5));
        assert!(!b.look_around.on);
        assert_eq!(b.computer, Computer::This);
    }

    #[test]
    fn a_file_from_before_a_setting_existed_still_reads() {
        let old = r#"{"id":"pip","name":"Pip","permissions":"approve_for_me","project":null}"#;
        let b: Bot = serde_json::from_str(old).unwrap();
        assert_eq!(b.name, "Pip");
        assert!(b.active);
        assert!(b.notifications.waiting_on_you);
    }

    #[test]
    fn a_record_survives_a_round_trip() {
        let mut b = Bot::new("pip", "Pip", "x", 1);
        b.repos.push(Repo {
            name: "ArakunAI/arakun".into(),
            path: Some(PathBuf::from("/code/arakun")),
        });
        b.stale_after = None;
        let back: Bot = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
    }

    #[test]
    fn names_are_checked_in_plain_words() {
        assert_eq!(check_name("  Pip "), Ok("Pip"));
        assert!(check_name("   ").is_err());
        assert!(check_name(&"x".repeat(NAME_MAX + 1)).is_err());
        assert!(check_name("a\nb").is_err());
    }
}
