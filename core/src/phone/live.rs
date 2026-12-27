//! What a phone's Live Activity shows, and when it hears of it. One activity
//! stands for every session at work: it names the one that waits on the
//! person, else one that failed, else the one that has worked longest. Apple
//! draws an update with none of our code in between, so the phone's widget
//! opens it (mobile/modules/push/ios/Shared/LiveUpdate.swift);
//! mobile/test/live/updates.json has the format.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::model::Status;
use crate::phone::{Device, Door, push};

/// The format's version. The app shows nothing of another one.
const VERSION: u32 = 1;
/// The least time between two updates. The last change always goes.
const GAP: Duration = Duration::from_secs(5);
/// How long after one that did not get through the next is tried.
const RETRY: Duration = Duration::from_secs(60);
/// How often an unchanged state is sent again. The activity says it has no
/// news after 30 minutes (`STALE_SECS` in cloud/src/push.ts).
const REPEAT: Duration = Duration::from_secs(25 * 60);
const TITLE_CHARS: usize = 120;
const ASKS_CHARS: usize = 200;

/// One of the computer's sessions, as it is now.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub status: Status,
    /// What it asks, as the phone's list says it.
    pub asks: String,
    /// Unix seconds when its turn started, while one runs.
    pub since: Option<u64>,
    /// Unix seconds when it last changed.
    pub updated: u64,
}

/// What a waiting session asks, in one line, from `wire::asks`. The app's
/// `asksLine` (mobile/src/lib/sessions.ts) says the same.
pub fn asks_line(asks: &Value) -> String {
    let text = asks["text"].as_str().unwrap_or_default();
    match asks["kind"].as_str() {
        // l10n: read by the app, whose own words these are.
        Some("permission") => format!("Run: {text}"),
        // l10n: as above.
        Some("secret") => format!("Asks for: {text}"),
        _ => text.to_string(),
    }
}

/// An update to push to one phone now.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub device: String,
    pub door: Door,
    pub sub: push::Subscription,
    pub payload: String,
    pub event: push::LiveEvent,
    /// Worth waking the phone for: it needs the person, it no longer does,
    /// or it is over. iOS may hold back any other.
    pub urgent: bool,
}

/// What became of an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Failed,
}

/// What one phone's activity was told.
struct Phone {
    sub: push::Subscription,
    /// The sessions that worked or waited since the activity started, and
    /// when each one's turn did. A session that failed last week is not news.
    seen: BTreeMap<String, Option<u64>>,
    /// The last state sent, without its time.
    last: Option<Value>,
    /// The phone may still say that a session needs the person.
    waits: bool,
    /// When the last one went, and how long after it the next may.
    sent: Option<(Instant, Duration)>,
    /// One is on its way: the next waits, so they can't arrive swapped.
    flying: bool,
}

/// Decides what each phone's activity is told and when. Pure: the caller
/// brings the sessions and the time.
#[derive(Default)]
pub struct Sender {
    phones: BTreeMap<(String, Door), Phone>,
}

impl Sender {
    /// The updates to send now. Call it about once a second.
    pub fn tick(
        &mut self,
        devices: &[Device],
        rows: &[Row],
        unix: u64,
        now: Instant,
    ) -> Vec<Update> {
        self.phones.retain(|(id, door), p| {
            devices
                .iter()
                .any(|d| d.id == *id && door.admits(d) && d.live.as_ref() == Some(&p.sub))
        });
        let mut out = Vec::new();
        for d in devices {
            let Some(sub) = &d.live else { continue };
            let door = Door::of(d);
            let phone = self
                .phones
                .entry((d.id.clone(), door))
                .or_insert_with(|| Phone {
                    sub: sub.clone(),
                    seen: BTreeMap::new(),
                    last: None,
                    waits: false,
                    sent: None,
                    flying: false,
                });
            let rows: Vec<&Row> = rows.iter().filter(|r| !d.muted.contains(&r.id)).collect();
            let Some((state, event)) = phone.state(&rows) else {
                continue;
            };
            if phone.flying || !phone.due(&state, now) {
                continue;
            }
            let waits = state["waiting"] != json!(0);
            let urgent = event == push::LiveEvent::End
                || (phone.last.as_ref() != Some(&state) && (waits || phone.waits));
            let mut payload = state.clone();
            payload["at"] = unix.into();
            phone.last = Some(state);
            phone.waits = waits;
            phone.sent = Some((now, GAP));
            phone.flying = true;
            out.push(Update {
                device: d.id.clone(),
                door,
                sub: sub.clone(),
                payload: payload.to_string(),
                event,
                urgent,
            });
        }
        out
    }

    /// What became of `update`. One that failed goes again, as things are then.
    pub fn told(&mut self, update: &Update, outcome: Outcome, now: Instant) {
        let key = (update.device.clone(), update.door);
        let Some(p) = self.phones.get_mut(&key).filter(|p| p.sub == update.sub) else {
            return;
        };
        p.flying = false;
        if outcome == Outcome::Failed {
            p.last = None;
            p.waits |= update.urgent;
            p.sent = Some((now, RETRY));
        }
    }
}

impl Phone {
    /// What the activity should show, without the time it is written, and
    /// whether that ends it. None when no session is left to name.
    fn state(&mut self, rows: &[&Row]) -> Option<(Value, push::LiveEvent)> {
        let active = |r: &Row| matches!(r.status, Status::Working | Status::NeedsInput);
        for r in rows.iter().filter(|r| active(r)) {
            let since = self.seen.entry(r.id.clone()).or_default();
            // Worked out from a clock that runs on its own, a start wobbles by a second.
            if let Some(new) = r.since
                && since.is_none_or(|old| old.abs_diff(new) > 2)
            {
                *since = Some(new);
            }
        }
        let seen: Vec<&Row> = rows
            .iter()
            .copied()
            .filter(|r| self.seen.contains_key(&r.id))
            .collect();
        let since = |r: &Row| self.seen.get(&r.id).copied().flatten();
        let of = |s: Status| seen.iter().copied().filter(move |r| r.status == s);
        let over = !seen.iter().any(|r| active(r));
        let named = if over {
            // Nothing ran since it started: the newest stands for what it missed.
            seen.iter()
                .copied()
                .max_by_key(|r| r.updated)
                .or_else(|| rows.iter().copied().max_by_key(|r| r.updated))
        } else {
            of(Status::NeedsInput)
                .min_by_key(|r| r.updated)
                .or_else(|| of(Status::Error).min_by_key(|r| r.updated))
                .or_else(|| of(Status::Working).min_by_key(|r| since(r).unwrap_or(u64::MAX)))
        }?;
        let status = match named.status {
            Status::Working => "working",
            Status::NeedsInput => "needs_input",
            Status::Error => "error",
            _ => "idle",
        };
        let text = |t: &str, chars| push::shorten(&crate::secrets::scrub(t), chars);
        let state = json!({
            "v": VERSION,
            "id": named.id,
            "title": text(&named.title, TITLE_CHARS),
            "status": status,
            "since": since(named),
            "asks": if named.status == Status::NeedsInput { text(&named.asks, ASKS_CHARS) } else { String::new() },
            "working": of(Status::Working).count(),
            "waiting": of(Status::NeedsInput).count() + of(Status::Error).count(),
        });
        let event = if over {
            push::LiveEvent::End
        } else {
            push::LiveEvent::Update
        };
        Some((state, event))
    }

    fn due(&self, state: &Value, now: Instant) -> bool {
        let Some((sent, wait)) = self.sent else {
            return true;
        };
        let passed = now.saturating_duration_since(sent);
        if self.last.as_ref() == Some(state) {
            return passed >= REPEAT;
        }
        passed >= wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(n: &str) -> push::Subscription {
        push::Subscription {
            endpoint: format!("https://push.example/{n}"),
            p256dh: "k".into(),
            auth: "a".into(),
        }
    }

    fn phone(live: Option<&str>) -> Device {
        Device {
            id: "d".into(),
            name: "iPhone".into(),
            token_hash: String::new(),
            ticket_hash: String::new(),
            paired_at: 0,
            last_seen: 0,
            push: None,
            live: live.map(sub),
            notices: Default::default(),
            muted: Vec::new(),
        }
    }

    fn row(id: &str, status: Status, since: u64) -> Row {
        Row {
            id: id.into(),
            title: format!("Title {id}"),
            status,
            asks: String::new(),
            since: Some(since),
            updated: since,
        }
    }

    /// A sender with one phone, whose updates always get through.
    struct Desk {
        sender: Sender,
        devices: Vec<Device>,
        start: Instant,
    }

    impl Desk {
        fn new() -> Desk {
            Desk {
                sender: Sender::default(),
                devices: vec![phone(Some("a"))],
                start: Instant::now(),
            }
        }

        /// What goes out `secs` in: the update, and what it says.
        fn at(&mut self, secs: u64, rows: &[Row]) -> Option<(Update, Value)> {
            let now = self.start + Duration::from_secs(secs);
            let mut out = self.sender.tick(&self.devices, rows, 1000 + secs, now);
            assert!(out.len() <= 1);
            let u = out.pop()?;
            self.sender.told(&u, Outcome::Sent, now);
            let says = serde_json::from_str(&u.payload).unwrap();
            Some((u, says))
        }
    }

    #[test]
    fn an_update_has_the_fields_the_app_reads() {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mobile/test/live/updates.json"
        );
        let cases: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let (_, says) = Desk::new()
            .at(0, &[row("s1", Status::Working, 900)])
            .unwrap();
        let fields = |v: &Value| {
            let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };
        for c in &cases {
            assert_eq!(fields(&says), fields(&c["update"]), "{}", c["name"]);
        }
        assert_eq!(says["v"], cases[0]["update"]["v"]);
        assert_eq!((&says["at"], &says["since"]), (&json!(1000), &json!(900)));
    }

    #[test]
    fn it_names_what_waits_then_what_failed_then_what_has_worked_longest() {
        let mut desk = Desk::new();
        let (a, b) = (
            row("a", Status::Working, 900),
            row("b", Status::Working, 800),
        );
        let (_, says) = desk.at(0, &[a.clone(), b.clone()]).unwrap();
        assert_eq!((&says["id"], &says["working"]), (&json!("b"), &json!(2)));

        let failed = row("a", Status::Error, 900);
        let (u, says) = desk.at(10, &[failed.clone(), b]).unwrap();
        assert_eq!(
            (&says["id"], &says["status"]),
            (&json!("a"), &json!("error"))
        );
        assert!(u.urgent);

        let mut asks = row("b", Status::NeedsInput, 800);
        asks.asks = "Run: npm test".into();
        let (u, says) = desk.at(20, &[failed, asks]).unwrap();
        assert_eq!(
            (&says["id"], &says["asks"]),
            (&json!("b"), &json!("Run: npm test"))
        );
        assert_eq!((&says["working"], &says["waiting"]), (&json!(0), &json!(2)));
        assert_eq!((u.event, u.urgent), (push::LiveEvent::Update, true));
    }

    #[test]
    fn a_failure_from_before_it_started_is_not_news() {
        let old = row("old", Status::Error, 1);
        let mut desk = Desk::new();
        let (u, says) = desk
            .at(0, &[old.clone(), row("a", Status::Working, 900)])
            .unwrap();
        assert_eq!((&says["id"], &says["waiting"]), (&json!("a"), &json!(0)));
        assert!(!u.urgent);
        let (u, says) = desk.at(10, &[old, row("a", Status::Idle, 0)]).unwrap();
        assert_eq!(
            (&says["id"], &says["status"]),
            (&json!("a"), &json!("idle"))
        );
        assert_eq!(says["since"], 900, "the turn's start outlives the turn");
        assert_eq!((u.event, u.urgent), (push::LiveEvent::End, true));
    }

    #[test]
    fn it_waits_between_updates_and_sends_the_last_change() {
        let mut desk = Desk::new();
        assert!(desk.at(0, &[row("a", Status::Working, 900)]).is_some());
        let asks = [row("a", Status::NeedsInput, 900)];
        assert!(desk.at(2, &asks).is_none());
        assert_eq!(desk.at(5, &asks).unwrap().1["status"], "needs_input");
        // A start that wobbles by a second is no change.
        assert!(desk.at(60, &[row("a", Status::NeedsInput, 901)]).is_none());
    }

    #[test]
    fn an_unchanged_state_goes_again_before_it_is_out_of_date_and_quietly() {
        let asks = [row("a", Status::NeedsInput, 900)];
        let mut desk = Desk::new();
        assert!(desk.at(0, &asks).unwrap().0.urgent);
        assert!(desk.at(24 * 60, &asks).is_none());
        let (u, says) = desk.at(25 * 60, &asks).unwrap();
        assert!(!u.urgent);
        assert_eq!(says["at"], 1000 + 25 * 60);
    }

    #[test]
    fn taking_needs_you_away_is_as_urgent_as_showing_it() {
        let working = [row("a", Status::Working, 900)];
        for waits in [Status::NeedsInput, Status::Error] {
            let mut desk = Desk::new();
            let other = row("b", Status::Working, 950);
            assert!(!desk.at(0, &working).unwrap().0.urgent);
            let asks = [row("a", waits, 900), other.clone()];
            assert!(desk.at(10, &asks).unwrap().0.urgent);
            let (u, says) = desk.at(20, &working).unwrap();
            assert_eq!((&says["status"], u.urgent), (&json!("working"), true));
            // Work that only changes is quiet again.
            let both = [working[0].clone(), other];
            assert!(!desk.at(30, &both).unwrap().0.urgent);
        }
    }

    #[test]
    fn taking_needs_you_away_stays_urgent_when_it_has_to_go_again() {
        let (mut sender, devices, start) = (Sender::default(), [phone(Some("a"))], Instant::now());
        let at = |s| start + Duration::from_secs(s);
        let asks = [row("a", Status::NeedsInput, 900)];
        let first = sender.tick(&devices, &asks, 1000, at(0)).pop().unwrap();
        sender.told(&first, Outcome::Sent, at(0));
        let working = [row("a", Status::Working, 900)];
        let lost = sender.tick(&devices, &working, 1010, at(10)).pop().unwrap();
        sender.told(&lost, Outcome::Failed, at(10));
        let again = sender.tick(&devices, &working, 1070, at(70)).pop().unwrap();
        assert!(again.urgent);
    }

    #[test]
    fn one_goes_at_a_time_and_a_failed_one_goes_again_later() {
        let (mut sender, devices, start) = (Sender::default(), [phone(Some("a"))], Instant::now());
        let at = |s| start + Duration::from_secs(s);
        let working = [row("a", Status::Working, 900)];
        let first = sender.tick(&devices, &working, 1000, at(0)).pop().unwrap();
        let asks = [row("a", Status::NeedsInput, 900)];
        assert!(sender.tick(&devices, &asks, 1010, at(10)).is_empty());
        sender.told(&first, Outcome::Failed, at(10));
        assert!(sender.tick(&devices, &asks, 1060, at(60)).is_empty());
        assert_eq!(sender.tick(&devices, &asks, 1070, at(70)).len(), 1);
    }

    #[test]
    fn a_new_activity_starts_afresh_and_a_phone_without_one_hears_nothing() {
        let mut desk = Desk::new();
        let rows = [row("a", Status::Working, 900)];
        assert!(desk.at(0, &rows).is_some());
        desk.devices = vec![phone(Some("b"))];
        assert_eq!(desk.at(1, &rows).unwrap().0.sub, sub("b"));
        desk.devices = vec![phone(None)];
        assert!(desk.at(100, &rows).is_none());
        assert!(desk.sender.phones.is_empty());
    }

    #[test]
    fn a_muted_session_is_left_out_and_a_secret_is_scrubbed() {
        let mut desk = Desk::new();
        desk.devices[0].muted = vec!["quiet".into()];
        let mut asks = row("a", Status::NeedsInput, 900);
        asks.asks = "Run: curl -H ghp_abcdefghijklmnopqrstuvwxyz0123456789".into();
        let (u, says) = desk
            .at(0, &[row("quiet", Status::Working, 1), asks])
            .unwrap();
        assert_eq!((&says["id"], &says["working"]), (&json!("a"), &json!(0)));
        assert!(u.payload.contains("[secret]") && !u.payload.contains("ghp_"));
    }

    #[test]
    fn it_ends_when_all_was_over_before_the_first_update() {
        let mut desk = Desk::new();
        let (u, says) = desk
            .at(0, &[row("a", Status::Idle, 5), row("b", Status::Idle, 9)])
            .unwrap();
        assert_eq!((u.event, &says["id"]), (push::LiveEvent::End, &json!("b")));
        assert!(Desk::new().at(0, &[]).is_none());
    }

    #[test]
    fn what_a_session_asks_reads_as_in_the_list() {
        let line = |kind: &str| asks_line(&json!({ "kind": kind, "text": "x" }));
        assert_eq!(line("permission"), "Run: x");
        assert_eq!(line("secret"), "Asks for: x");
        assert_eq!(line("question"), "x");
    }
}
