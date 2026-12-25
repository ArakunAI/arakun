//! Sessions and projects the island shows no cards for, muted from its list on
//! Windows. The island and the app read the same ones from the settings.

use serde::{Deserialize, Serialize};

use super::AlertKind;

/// The most that are kept: a session muted for good stays after it is gone.
const MOST: usize = 200;

/// One of the two is muted: a session by its id, or a project by its name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Muted {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project: String,
    /// Until then, in Unix seconds; `None` for good.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// Until the session finishes or fails, which it does tell.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub finish: bool,
}

/// How long a session is muted, from its row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MuteFor {
    Hour,
    Finish,
    Always,
    /// Its whole project, for good.
    Project,
}

impl Muted {
    fn is_about(&self, session: &str, project: &str) -> bool {
        if self.session.is_empty() {
            !self.project.is_empty() && self.project == project
        } else {
            self.session == session
        }
    }

    fn holds(&self, now: u64) -> bool {
        self.until.is_none_or(|until| until > now)
    }
}

/// Whether a session is muted, by itself or with its project.
pub fn is_muted(all: &[Muted], session: &str, project: &str, now: u64) -> bool {
    all.iter()
        .any(|m| m.holds(now) && m.is_about(session, project))
}

/// Whether a card of this kind about the session stays away. One muted until
/// it finishes does say that it finished.
pub fn silences(all: &[Muted], session: &str, project: &str, kind: AlertKind, now: u64) -> bool {
    // An agent without a window has only its card to ask with.
    kind != AlertKind::Confirm
        && all
            .iter()
            .any(|m| m.holds(now) && m.is_about(session, project) && !(m.finish && finished(kind)))
}

fn finished(kind: AlertKind) -> bool {
    matches!(kind, AlertKind::Finished | AlertKind::Error)
}

/// Mutes a session, or its project; what had passed goes.
pub fn mute(all: &mut Vec<Muted>, session: &str, project: &str, how: MuteFor, now: u64) {
    let whole = how == MuteFor::Project;
    all.retain(|m| m.holds(now) && (whole || m.session != session));
    all.push(Muted {
        session: if whole { "" } else { session }.to_string(),
        project: if whole { project } else { "" }.to_string(),
        until: (how == MuteFor::Hour).then_some(now + 3600),
        finish: how == MuteFor::Finish,
    });
    let over = all.len().saturating_sub(MOST);
    all.drain(..over);
}

/// Hears from the session again: its project too, when that was muted.
pub fn unmute(all: &mut Vec<Muted>, session: &str, project: &str) {
    all.retain(|m| !m.is_about(session, project));
}

/// A session finished: one muted until then is heard again. Whether it was.
pub fn finish(all: &mut Vec<Muted>, session: &str, kind: AlertKind) -> bool {
    let before = all.len();
    all.retain(|m| !(m.finish && m.session == session && finished(kind)));
    all.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn an_hour_ends_and_always_does_not() {
        let mut all = Vec::new();
        mute(&mut all, "a", "shop", MuteFor::Hour, NOW);
        assert!(is_muted(&all, "a", "shop", NOW + 3599));
        assert!(!is_muted(&all, "a", "shop", NOW + 3600));
        assert!(!is_muted(&all, "b", "shop", NOW), "only that one");
        mute(&mut all, "a", "shop", MuteFor::Always, NOW);
        assert_eq!(all.len(), 1, "the new choice takes the old one's place");
        assert!(is_muted(&all, "a", "shop", NOW + 9_999_999));
        unmute(&mut all, "a", "shop");
        assert!(all.is_empty());
    }

    #[test]
    fn a_project_mutes_its_sessions() {
        let mut all = Vec::new();
        mute(&mut all, "a", "shop", MuteFor::Project, NOW);
        assert!(is_muted(&all, "b", "shop", NOW));
        assert!(!is_muted(&all, "b", "arakun", NOW));
        assert!(
            !is_muted(&all, "b", "", NOW),
            "without a project it is in none"
        );
        unmute(&mut all, "b", "shop");
        assert!(!is_muted(&all, "a", "shop", NOW));
    }

    #[test]
    fn one_muted_until_it_finishes_tells_when_it_does() {
        let mut all = Vec::new();
        mute(&mut all, "a", "shop", MuteFor::Finish, NOW);
        assert!(silences(&all, "a", "shop", AlertKind::Input, NOW));
        assert!(!silences(&all, "a", "shop", AlertKind::Finished, NOW));
        assert!(!finish(&mut all, "a", AlertKind::Input));
        assert!(finish(&mut all, "a", AlertKind::Error));
        assert!(!is_muted(&all, "a", "shop", NOW));
        // In a muted project it stays quiet even then.
        mute(&mut all, "a", "shop", MuteFor::Project, NOW);
        assert!(silences(&all, "a", "shop", AlertKind::Finished, NOW));
        assert!(!silences(&all, "a", "shop", AlertKind::Confirm, NOW));
    }

    #[test]
    fn it_never_grows_past_its_most() {
        let mut all = Vec::new();
        for i in 0..MOST + 5 {
            mute(&mut all, &i.to_string(), "", MuteFor::Always, NOW);
        }
        assert_eq!(all.len(), MOST);
        assert!(!is_muted(&all, "0", "", NOW), "the oldest go");
    }
}
