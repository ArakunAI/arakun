//! Turns what Linear says into events, as `watch.rs` does for GitHub: one
//! read of the workspace's last changed issues, with their comments and their
//! history, whose entries carry their own time, author and id.
//!
//! The window asks Linear with the key the person saved in Arakun
//! (`src/linear/bot_events.rs`); this makes the query, reads the answer and
//! keeps `bots/linear.json`. Each issue has its last entries only, so an
//! issue with more than [`ENTRIES`] of a kind since the last look, or a busy
//! workspace after days away, loses the oldest.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::automation::Automation;
use super::event::{Event, Kind, TEXT_MAX};
use super::record::Bot;

/// Linear may show an entry some time after its date, and this computer's
/// clock may be ahead: entries this much older than the last look still
/// count, once each.
const OVERLAP_SECS: u64 = 10 * 60;
/// How long ids are remembered.
const KEEP_SECS: u64 = 14 * 24 * 60 * 60;
/// Seconds between two looks. An API key has 2500 requests an hour, which the
/// person's Linear tab and agents use too.
pub const INTERVAL: u64 = 60;
/// Seconds to the next look after one that failed.
pub const RETRY: u64 = 3 * 60;
/// Comments and history entries read of each issue.
pub const ENTRIES: usize = 15;

const QUERY: &str = "query BotEvents($since: DateTimeOrDuration!, $n: Int!) {
 viewer { id displayName }
 issues(first: 50, orderBy: updatedAt, filter: {updatedAt: {gte: $since}}) { nodes {
  number title url createdAt description
  creator { id displayName } assignee { id } team { key }
  labels(first: 20) { nodes { name } }
  comments(first: $n) { nodes { id body createdAt url user { id displayName } } }
  history(first: $n) { nodes { id createdAt actor { id displayName }
   toAssignee { id } fromState { name } toState { name } addedLabels { name } } } } } }";

/// `bots/linear.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Linear {
    /// When it was last read.
    read: Option<u64>,
    /// Entries already looked at, with their dates.
    ids: BTreeMap<String, u64>,
    /// Why the last look failed.
    pub problem: Option<String>,
}

/// Whether an automation of `bot` that is on listens for Linear.
pub fn wanted<'a>(bot: &Bot, list: impl IntoIterator<Item = &'a Automation>) -> bool {
    let listens = |a: &Automation| a.enabled && a.on.iter().any(|t| t.event.is_linear());
    bot.active && bot.linear().is_some() && list.into_iter().any(listens)
}

fn text<'a>(v: &'a Value, path: &str) -> Option<&'a str> {
    v.pointer(path)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn nodes<'a>(v: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Whether `body` mentions the person called `name`, as Linear writes it in
/// Markdown: `@ana`, or a link to their profile.
fn mentions(body: &str, name: &str) -> bool {
    let (body, name) = (body.to_lowercase(), name.to_lowercase());
    let word = |c: char| c.is_alphanumeric() || "-_.".contains(c);
    let starts = |at: &str| {
        body.match_indices(at).any(|(i, _)| {
            let before = body[..i].chars().next_back();
            let after = body[i + at.len()..].trim_start_matches('.');
            !before.is_some_and(word) && !after.starts_with(word)
        })
    };
    starts(&format!("@{name}")) || body.contains(&format!("/profiles/{name})"))
}

impl Linear {
    /// Forgets when it last looked: nobody listens. One that listens later,
    /// as after a pause, starts from then.
    pub fn stop(&mut self) {
        self.read = None;
        self.problem = None;
    }

    /// The query and its variables for a look at `now`.
    pub fn query(&self, now: u64) -> (&'static str, Value) {
        let from = self.read.unwrap_or(now).saturating_sub(OVERLAP_SECS);
        // Issues that changed since then, but never a whole history.
        let from = from.max(now.saturating_sub(KEEP_SECS));
        (QUERY, json!({"since": iso(from), "n": ENTRIES}))
    }

    /// Reads Linear's answer: what happened since the last look. The first
    /// one only remembers.
    pub fn take(&mut self, data: &Value, now: u64) -> Result<Vec<Event>, String> {
        let me = text(data, "/viewer/id").ok_or("Linear did not say who you are")?;
        let name = text(data, "/viewer/displayName").unwrap_or_default();
        let since = self.read;
        let mut out = Vec::new();
        for issue in nodes(data, "/issues/nodes") {
            self.issue(issue, (me, name), since, now, &mut out);
        }
        self.read = Some(now);
        self.problem = None;
        let old = now.saturating_sub(KEEP_SECS);
        self.ids.retain(|_, at| *at >= old);
        out.sort_by_key(|e| e.at);
        Ok(out)
    }

    fn issue(
        &mut self,
        issue: &Value,
        (me, name): (&str, &str),
        since: Option<u64>,
        now: u64,
        out: &mut Vec<Event>,
    ) {
        let date = |v: &Value| text(v, "/createdAt").and_then(crate::when::parse_iso);
        let (Some(team), Some(number), Some(url), Some(created)) = (
            text(issue, "/team/key"),
            // GraphQL has it as a Float.
            issue["number"].as_f64().map(|n| n as u64),
            text(issue, "/url"),
            date(issue),
        ) else {
            return;
        };
        let is_me = |v: &Value, path: &str| text(v, path) == Some(me);
        let base = Event {
            kind: Kind::LinearComment,
            key: String::new(),
            repo: team.to_string(),
            number,
            title: text(issue, "/title").unwrap_or_default().to_string(),
            url: url.to_string(),
            author: text(issue, "/creator/displayName").map(String::from),
            mine: is_me(issue, "/creator/id") || is_me(issue, "/assignee/id"),
            actor: None,
            own: false,
            text: None,
            labels: nodes(issue, "/labels/nodes")
                .filter_map(|l| text(l, "/name"))
                .map(String::from)
                .collect(),
            strangers_fork: false,
            at: now,
        };
        // Who did it is in `by` of the entry: the person, or their bot as them.
        let make = |kind: Kind, id: &str, at: u64, v: &Value, by: &str| Event {
            kind,
            key: format!("linear.{}:{id}", kind.word()),
            actor: text(v, &format!("/{by}/displayName")).map(String::from),
            own: is_me(v, &format!("/{by}/id")),
            at,
            ..base.clone()
        };
        // Something written, and the mention in it if it has one.
        let write = |out: &mut Vec<Event>, e: Event, id: &str, said: Option<&str>| {
            let e = Event {
                // Only what a run is told is kept until then.
                text: said.map(|s| s.chars().take(TEXT_MAX + 1).collect()),
                ..e
            };
            if !name.is_empty() && said.is_some_and(|s| mentions(s, name)) {
                out.push(Event {
                    kind: Kind::LinearMentioned,
                    key: format!("linear.mentioned:{id}"),
                    ..e.clone()
                });
            }
            out.push(e);
        };
        // An entry counts once, and only when it is newer than the last look.
        let ids = &mut self.ids;
        let mut fresh = |id: &str, at: u64| {
            let new = at + KEEP_SECS >= now && ids.insert(id.to_string(), at).is_none();
            new && since.is_some_and(|s| at + OVERLAP_SECS >= s)
        };

        let opened = format!("opened:{team}-{number}");
        let is_new = fresh(&opened, created);
        if is_new {
            let e = make(Kind::LinearOpened, &opened, created, issue, "creator");
            write(out, e, &opened, text(issue, "/description"));
            // One opened with an assignee may have no entry that says so.
            if is_me(issue, "/assignee/id") {
                out.push(make(
                    Kind::LinearAssigned,
                    &opened,
                    created,
                    issue,
                    "creator",
                ));
            }
        }
        for c in nodes(issue, "/comments/nodes") {
            let (Some(id), Some(at)) = (text(c, "/id"), date(c)) else {
                continue;
            };
            if fresh(id, at) {
                let e = Event {
                    url: text(c, "/url").unwrap_or(url).to_string(),
                    ..make(Kind::LinearComment, id, at, c, "user")
                };
                write(out, e, id, text(c, "/body"));
            }
        }
        for h in nodes(issue, "/history/nodes") {
            let (Some(id), Some(at)) = (text(h, "/id"), date(h)) else {
                continue;
            };
            if !fresh(id, at) {
                continue;
            }
            if is_me(h, "/toAssignee/id") && !is_new {
                out.push(make(Kind::LinearAssigned, id, at, h, "actor"));
            }
            if let Some(to) = text(h, "/toState/name") {
                let from = text(h, "/fromState/name").map(|f| format!("{f} → "));
                out.push(Event {
                    text: Some(format!("{}{to}", from.unwrap_or_default())),
                    ..make(Kind::LinearMoved, id, at, h, "actor")
                });
            }
            for label in nodes(h, "/addedLabels").filter_map(|l| text(l, "/name")) {
                out.push(Event {
                    // A filter by label is about the one just added.
                    labels: vec![label.to_string()],
                    text: Some(label.to_string()),
                    ..make(
                        Kind::LinearLabeled,
                        &format!("{id}:{label}"),
                        at,
                        h,
                        "actor",
                    )
                });
            }
        }
    }
}

/// `at` as Linear takes a date.
fn iso(at: u64) -> String {
    let (y, m, d) = crate::platform::civil_from_days((at / 86_400) as i64);
    let s = at % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::event::Trigger;

    const NOW: u64 = 1_800_000_000;

    fn who(id: &str) -> Value {
        json!({"id": id, "displayName": id})
    }

    fn issue(number: u64, created: u64) -> Value {
        json!({
            "number": number as f64, "title": "Wrong total", "createdAt": iso(created),
            "url": format!("https://linear.app/x/issue/ARK-{number}"),
            "creator": who("ana"), "assignee": null, "team": {"key": "ARK"},
            "labels": {"nodes": [{"name": "Bug"}]},
            "comments": {"nodes": []}, "history": {"nodes": []},
        })
    }

    fn answer(issues: Vec<Value>) -> Value {
        json!({"viewer": who("dani"), "issues": {"nodes": issues}})
    }

    fn looked() -> Linear {
        let mut seen = Linear::default();
        seen.take(&answer(vec![]), NOW).unwrap();
        seen
    }

    fn kinds(all: &[Event]) -> Vec<&'static str> {
        all.iter().map(|e| e.kind.word()).collect()
    }

    #[test]
    fn the_first_look_only_remembers() {
        let mut seen = Linear::default();
        let mut one = issue(1, NOW - 60);
        one["comments"]["nodes"] = json!([{
            "id": "c1", "body": "Hi", "createdAt": iso(NOW - 30), "user": who("ana"),
        }]);
        assert!(
            seen.take(&answer(vec![one.clone()]), NOW)
                .unwrap()
                .is_empty()
        );
        assert!(seen.take(&answer(vec![one]), NOW + 60).unwrap().is_empty());
    }

    #[test]
    fn what_happens_to_an_issue_is_told_once() {
        let mut seen = looked();
        let mut one = issue(7, NOW - KEEP_SECS * 3);
        one["assignee"] = who("dani");
        one["comments"]["nodes"] = json!([{
            "id": "c1", "body": "Can you look, @dani?", "createdAt": iso(NOW + 10),
            "url": "https://linear.app/x/issue/ARK-7#comment-c1", "user": who("ana"),
        }]);
        one["history"]["nodes"] = json!([
            {"id": "h2", "createdAt": iso(NOW + 30), "actor": who("ana"),
             "fromState": {"name": "Todo"}, "toState": {"name": "In Progress"}},
            {"id": "h1", "createdAt": iso(NOW + 20), "actor": who("ana"),
             "toAssignee": who("dani"), "addedLabels": [{"name": "Urgent"}]},
        ]);
        let got = seen.take(&answer(vec![one.clone()]), NOW + 60).unwrap();
        assert_eq!(
            kinds(&got),
            ["mentioned", "comment", "assigned", "labeled", "moved"]
        );
        assert!(
            got.iter()
                .all(|e| e.subject() == "ARK-7" && e.mine && !e.own)
        );
        assert_eq!(got[4].text.as_deref(), Some("Todo → In Progress"));
        assert!(got[1].url.ends_with("#comment-c1"));
        assert!(seen.take(&answer(vec![one]), NOW + 120).unwrap().is_empty());
    }

    #[test]
    fn a_new_issue_for_the_person_is_opened_and_assigned() {
        let mut one = issue(8, NOW + 5);
        one["assignee"] = who("dani");
        one["history"]["nodes"] = json!([{
            "id": "h1", "createdAt": iso(NOW + 5), "actor": who("ana"), "toAssignee": who("dani"),
        }]);
        let got = looked().take(&answer(vec![one]), NOW + 60).unwrap();
        assert_eq!(kinds(&got), ["opened", "assigned"]);
        let on = |rule: &str| {
            let t = Trigger::parse(rule).unwrap();
            got.iter().filter(|e| t.matches(e)).count()
        };
        assert_eq!(on("linear.assigned"), 1);
        assert_eq!(on("linear.assigned in=ark"), 1);
        assert_eq!(on("linear.assigned in=WEB"), 0);
        assert_eq!(on("linear.opened from=ana label=bug"), 1);
        assert_eq!(on("linear.opened subject=ARK-8"), 1);
        assert_eq!(on("github.assigned"), 0);
    }

    #[test]
    fn what_the_bot_does_as_the_person_starts_nothing() {
        let mut one = issue(9, NOW - KEEP_SECS * 3);
        one["comments"]["nodes"] = json!([{
            "id": "c1", "body": "Done", "createdAt": iso(NOW + 10), "user": who("dani"),
        }]);
        let got = looked().take(&answer(vec![one]), NOW + 60).unwrap();
        assert!(got[0].own);
        assert!(!Trigger::parse("linear.comment").unwrap().matches(&got[0]));
    }

    #[test]
    fn a_mention_is_the_whole_name() {
        assert!(mentions("cc @Dani.", "dani"));
        assert!(mentions(
            "[Dani](https://linear.app/x/profiles/dani) look",
            "dani"
        ));
        assert!(!mentions("@daniela look", "dani"));
        assert!(!mentions("a@dani", "dani"));
        assert!(!mentions("@dani.t look", "dani"));
    }

    #[test]
    fn dates_go_out_as_linear_takes_them() {
        assert_eq!(iso(1_766_999_045), "2025-12-29T09:04:05Z");
        assert_eq!(crate::when::parse_iso(&iso(NOW)), Some(NOW));
        let (_, vars) = looked().query(NOW + 60);
        assert_eq!(vars["since"], iso(NOW - OVERLAP_SECS));
    }
}
