//! Teams for paired phones. This computer is the Teams device: it opens what a
//! phone reads and seals what it sends, so a phone holds no Teams keys. A phone
//! asks for the list (`teams_list`) or a channel (`teams_open`) and gets it
//! whole, then again whenever the hub changes, unless it reads the same as
//! what that phone got last.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};

use gpui::{App, Context};
use serde_json::{Value, json};

use super::Shell;
use crate::arakun_teams::hub::{Delivery, DeviceState, Hub, Load, Msg, channel_key};
use crate::arakun_teams::socket::Status;
use crate::phone::{ClientId, ClientMsg, wire};

/// The newest messages of a channel a phone gets. A long channel's older
/// messages stay on the computer.
const MESSAGES: usize = 200;

/// What paired phones watch of Teams.
#[derive(Default)]
pub(super) struct PhoneTeams {
    /// Phones watching the list of teams.
    list: HashSet<ClientId>,
    /// The channel each phone has open, as (team, channel).
    open: HashMap<ClientId, (String, String)>,
    /// A hash of the list each phone got last.
    sent_list: HashMap<ClientId, u64>,
    /// A hash of the channel each phone got last.
    sent_channel: HashMap<ClientId, u64>,
}

impl Shell {
    fn teams_hub(&self, cx: &App) -> gpui::Entity<Hub> {
        self.teams_view.read(cx).hub()
    }

    /// A phone's `teams_*` message.
    pub(super) fn phone_teams(&mut self, client: ClientId, msg: ClientMsg, cx: &mut Context<Self>) {
        let Some(link) = &mut self.phone else {
            return;
        };
        match msg {
            ClientMsg::TeamsList => {
                link.teams.list.insert(client);
                link.teams.sent_list.remove(&client);
            }
            ClientMsg::TeamsOpen { team, channel } => {
                link.teams.open.insert(client, (team, channel));
                link.teams.sent_channel.remove(&client);
                self.phone_teams_hold(cx);
            }
            ClientMsg::TeamsSend {
                team,
                channel,
                text,
                reply_to,
            } => {
                self.phone_teams_send(client, &team, &channel, text, reply_to, cx);
                return;
            }
            ClientMsg::TeamsClose => {
                self.phone_teams_forget(client, cx);
                return;
            }
            _ => return,
        }
        self.phone_teams_changed(cx);
    }

    fn phone_teams_send(
        &mut self,
        client: ClientId,
        team: &str,
        channel: &str,
        text: String,
        reply_to: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if text.trim().is_empty() {
            return;
        }
        if !self.teams.read(cx).enabled() {
            self.phone_send(
                client,
                // l10n: a reply to the phone web app, which stays English
                wire::error("Teams is not on for this computer's account"),
            );
            return;
        }
        let hub = self.teams_hub(cx);
        if let Some(why) = hub.read(cx).seal_blocked(team) {
            self.phone_send(client, wire::error(&why));
            return;
        }
        let sent = hub.update(cx, |h, cx| h.send(team, channel, text, reply_to, cx));
        if !sent {
            self.phone_send(
                client,
                // l10n: a reply to the phone web app, which stays English
                wire::error("That message could not be sent. Open the channel again and retry."),
            );
        }
    }

    /// A phone left or stopped watching Teams.
    pub(super) fn phone_teams_forget(&mut self, client: ClientId, cx: &mut Context<Self>) {
        let Some(link) = &mut self.phone else {
            return;
        };
        link.teams.list.remove(&client);
        link.teams.sent_list.remove(&client);
        link.teams.sent_channel.remove(&client);
        if link.teams.open.remove(&client).is_some() {
            self.phone_teams_hold(cx);
        }
    }

    /// Tells the hub which channels phones have open, so their sockets stay up.
    pub(super) fn phone_teams_hold(&mut self, cx: &mut Context<Self>) {
        let mut open: Vec<(String, String)> = self
            .phone
            .as_ref()
            .map(|link| link.teams.open.values().cloned().collect())
            .unwrap_or_default();
        open.sort();
        open.dedup();
        let hub = self.teams_hub(cx);
        hub.update(cx, |h, cx| h.hold_for_phones(&open, cx));
    }

    /// The hub changed: each watching phone gets its list and channel again,
    /// if they read otherwise than what it got last.
    pub(super) fn phone_teams_changed(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &self.phone else {
            return;
        };
        if link.teams.list.is_empty() && link.teams.open.is_empty() {
            return;
        }
        let enabled = self.teams.read(cx).enabled();
        let hub = self.teams_hub(cx);
        let hub = hub.read(cx);
        let mut out = Vec::new();
        let link = self.phone.as_mut().expect("checked above");
        if !link.teams.list.is_empty() {
            let list = list_frame(enabled, hub).to_string();
            let hash = hash(&list);
            for &client in &link.teams.list {
                if link.teams.sent_list.insert(client, hash) != Some(hash) {
                    out.push((client, list.clone()));
                }
            }
        }
        let mut built: HashMap<&(String, String), (String, u64)> = HashMap::new();
        for (&client, open) in &link.teams.open {
            let (frame, hash) = built.entry(open).or_insert_with(|| {
                let frame = channel_frame(enabled, hub, &open.0, &open.1).to_string();
                let hash = hash(&frame);
                (frame, hash)
            });
            if link.teams.sent_channel.insert(client, *hash) != Some(*hash) {
                out.push((client, frame.clone()));
            }
        }
        // A channel a phone opened before this device was set up, or before
        // its team was read, could not be dialed then: it is now.
        let undialed = link.teams.open.values().any(|(team, channel)| {
            hub.team.contains_key(team) && !hub.channels.contains_key(&channel_key(team, channel))
        });
        for (client, frame) in out {
            self.phone_send(client, frame);
        }
        if undialed {
            self.phone_teams_hold(cx);
        }
    }
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Where this computer's Teams stands, for a phone: a word, and what went
/// wrong when something did.
fn state(enabled: bool, device: &DeviceState, load: &Load) -> (&'static str, Option<String>) {
    if !enabled {
        return ("off", None);
    }
    match device {
        DeviceState::Starting => ("starting", None),
        DeviceState::Unendorsed { .. } => (
            "unendorsed",
            Some(
                // l10n: a reply to the phone web app, which stays English
                "Approve this computer from another of your devices in Arakun's Teams tab.".into(),
            ),
        ),
        DeviceState::Failed(e) => ("failed", Some(e.to_string())),
        DeviceState::Registered => match load {
            Load::Loading => ("loading", None),
            Load::Ready => ("ready", None),
            Load::Unreachable(e) => ("unreachable", Some(e.clone())),
        },
    }
}

/// `teams`: the account's teams and their channels, with unread counts.
fn list_frame(enabled: bool, hub: &Hub) -> Value {
    let (state, problem) = state(enabled, &hub.device, &hub.load);
    let teams: Vec<Value> = if enabled {
        hub.teams
            .iter()
            .map(|row| {
                let team = hub.team.get(&row.team_id);
                let channels: Vec<Value> = team
                    .map(|t| {
                        t.channels
                            .iter()
                            .map(|c| {
                                json!({
                                    "id": c.id,
                                    "name": c.name,
                                    "unread": hub.unread(&row.team_id, &c.id),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                json!({
                    "id": row.team_id,
                    "name": row.name,
                    "role": row.role,
                    "rotation_pending": row.rotation_pending,
                    "loading": team.is_none(),
                    "keyless": team.is_some_and(|t| t.keyless),
                    "channels": channels,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut frame = json!({ "type": "teams", "state": state, "teams": teams });
    if let Some(problem) = problem {
        frame["error"] = problem.into();
    }
    frame
}

/// `team_channel`: one channel's newest messages, as this computer opened them.
fn channel_frame(enabled: bool, hub: &Hub, team_id: &str, channel_id: &str) -> Value {
    let mut frame = json!({ "type": "team_channel", "team": team_id, "channel": channel_id });
    if !enabled {
        // l10n: a reply to the phone web app, which stays English
        frame["error"] = "Teams is not on for this computer's account".into();
        return frame;
    }
    let me = hub.me().map_or(0, |m| m.github_id);
    let name = hub
        .team
        .get(team_id)
        .and_then(|t| t.channels.iter().find(|c| c.id == channel_id))
        .and_then(|c| c.name.clone());
    frame["name"] = name.into();
    match hub.channels.get(&channel_key(team_id, channel_id)) {
        Some(c) => {
            let (status, why) = status(&c.status);
            frame["status"] = status.into();
            if let Some(why) = why {
                frame["status_error"] = why.into();
            }
            frame["loading"] = c.loading.into();
            frame["hidden"] = c.hidden.into();
            frame["locked"] = c.locked().into();
            frame["messages"] = messages(&c.messages, me).into();
        }
        // Not open yet: the team may still be loading.
        None if hub.teams.iter().any(|t| t.team_id == team_id) || hub.load == Load::Loading => {
            frame["status"] = "connecting".into();
            frame["loading"] = true.into();
            frame["messages"] = json!([]);
        }
        // l10n: a reply to the phone web app, which stays English
        None => frame["error"] = "That channel is not in your teams".into(),
    }
    frame
}

fn status(s: &Status) -> (&'static str, Option<&str>) {
    match s {
        Status::Connecting => ("connecting", None),
        Status::Connected => ("live", None),
        Status::Waiting(why) => ("waiting", Some(why)),
        Status::Refused(why) => ("refused", Some(why)),
    }
}

/// The newest [`MESSAGES`] a phone shows, oldest first. An edit has no row
/// of its own: the message it edits already reads as edited.
fn messages(all: &[Msg], me: u64) -> Vec<Value> {
    let shown: Vec<&Msg> = all.iter().filter(|m| shows(m)).collect();
    let from = shown.len().saturating_sub(MESSAGES);
    shown[from..].iter().map(|m| message(m, me)).collect()
}

fn shows(m: &Msg) -> bool {
    match m.body.kind.as_str() {
        "edit" => false,
        "decision_reverse" => matches!(m.delivery, Delivery::Failed(_)),
        _ => true,
    }
}

fn message(m: &Msg, me: u64) -> Value {
    let mut v = json!({
        "id": m.id,
        "seq": m.seq,
        "at": m.at,
        "from": m.login,
        "mine": m.github_id == me,
        "kind": m.body.kind,
        "text": m.body.text,
        "reply_to": m.body.reply_to,
        "edited": m.edited.is_some(),
    });
    match &m.delivery {
        Delivery::Sent => v["delivery"] = "sent".into(),
        Delivery::Sending => v["delivery"] = "sending".into(),
        Delivery::Failed(why) => {
            v["delivery"] = "failed".into();
            v["error"] = why.clone().into();
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arakun_teams::crypto::Body;
    use crate::arakun_teams::hub::Edited;

    fn msg(id: &str, kind: &str, github_id: u64, delivery: Delivery) -> Msg {
        let mut body = Body::text(format!("text of {id}"), None);
        body.kind = kind.into();
        Msg {
            id: id.into(),
            seq: Some(1),
            at: 10,
            github_id,
            login: format!("user{github_id}"),
            body,
            delivery,
            edited: None,
        }
    }

    #[test]
    fn a_phone_gets_no_row_for_an_edit_or_a_reversal() {
        let all = [
            msg("a", "text", 1, Delivery::Sent),
            msg("e", "edit", 1, Delivery::Sent),
            msg("r", "decision_reverse", 1, Delivery::Sent),
            msg("rf", "decision_reverse", 1, Delivery::Failed("no".into())),
            msg("b", "bot", 2, Delivery::Sent),
        ];
        let ids: Vec<_> = messages(&all, 1).iter().map(|m| m["id"].clone()).collect();
        assert_eq!(ids, ["a", "rf", "b"]);
    }

    #[test]
    fn a_phone_gets_the_newest_messages_oldest_first() {
        let all: Vec<Msg> = (0..MESSAGES + 5)
            .map(|i| msg(&i.to_string(), "text", 1, Delivery::Sent))
            .collect();
        let got = messages(&all, 1);
        assert_eq!(got.len(), MESSAGES);
        assert_eq!(got[0]["id"], "5");
        assert_eq!(got[MESSAGES - 1]["id"], (MESSAGES + 4).to_string());
    }

    #[test]
    fn a_message_says_who_wrote_it_and_how_it_went() {
        let mut m = msg("a", "text", 7, Delivery::Failed("offline".into()));
        m.edited = Some(Edited {
            id: "e".into(),
            seq: None,
            at: 11,
            original: "first".into(),
        });
        let v = message(&m, 7);
        assert_eq!(v["from"], "user7");
        assert_eq!(v["mine"], true);
        assert_eq!(v["text"], "text of a");
        assert_eq!(v["edited"], true);
        assert_eq!(v["delivery"], "failed");
        assert_eq!(v["error"], "offline");
        assert_eq!(message(&m, 8)["mine"], false);
        let sending = message(&msg("b", "text", 7, Delivery::Sending), 7);
        assert_eq!(sending["delivery"], "sending");
        assert!(sending.get("error").is_none());
    }

    #[test]
    fn the_state_says_why_a_phone_sees_no_teams() {
        assert_eq!(
            state(false, &DeviceState::Registered, &Load::Ready).0,
            "off"
        );
        assert_eq!(
            state(true, &DeviceState::Starting, &Load::Ready).0,
            "starting"
        );
        let unendorsed = DeviceState::Unendorsed {
            code: "c".into(),
            id: "d".into(),
        };
        assert_eq!(state(true, &unendorsed, &Load::Ready).0, "unendorsed");
        assert_eq!(
            state(true, &DeviceState::Registered, &Load::Loading).0,
            "loading"
        );
        assert_eq!(
            state(true, &DeviceState::Registered, &Load::Ready),
            ("ready", None)
        );
        assert_eq!(
            state(
                true,
                &DeviceState::Registered,
                &Load::Unreachable("down".into())
            ),
            ("unreachable", Some("down".into()))
        );
    }
}
