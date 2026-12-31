//! What Arakun tells a bot's Home Chat about one of its items: the person's
//! message there, or what they decided. The person said it on the item, so
//! the chat doesn't show it as theirs, and what the bot answers goes back to
//! the item.
//!
//! It is known by its first line and not by a field of the entry, since an
//! agent hands back only the text when a chat is opened again.

use std::sync::Arc;

use super::item::{By, Comment, Item};
use super::session;
use crate::agent::{Entry, limit_wait};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Message,
    Decision,
    /// What the bots of its group did for the item.
    Work,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aside {
    pub item: u32,
    pub kind: Kind,
    pub title: String,
    /// What the person chose, for a decision.
    pub chose: String,
}

const MESSAGE: &str = "(From Arakun: message on item #";
const DECISION: &str = "(From Arakun: decision on item #";
const WORK: &str = "(From Arakun: your group's work on item #";

fn line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The person wrote `text` on `item`.
pub fn message(item: &Item, text: &str) -> String {
    let (n, title) = (item.number, line(&item.title));
    let rule = if let Some(q) = &item.question {
        let question = line(&q.shown());
        let options: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
        let options = match options.as_slice() {
            [] => String::new(),
            all => format!(" [{}]", all.join(" | ")),
        };
        format!(
            "You asked there: {question}{options}\nThe item still waits for their answer, and a message is not one: answer what they say and leave the question there. Only if their words clearly pick an answer, run `arakun bot item decided {n} \"<the option, word for word>\"` and carry on with it. If what they sent changes the options, ask again with `arakun bot item set {n} --ask`."
        )
    } else {
        "Answer what they say, and do what it asks for.".to_string()
    };
    format!(
        "{MESSAGE}{n}) {title}\n{text}\n\n{rule}\nYour reply shows on the item, not here, and so does what you ask or note there: don't say it twice, and write only what the person should read there, short. When nothing needs an answer, say only: {}",
        session::NOTHING_NEW
    )
}

/// The person took back the decision the bot read in their message on `item`.
pub fn undone(item: &Item) -> String {
    let said = "That was not my decision: the question waits for me again. Stop what you started because of it, and say what you had already done.";
    message(item, said)
}

/// The person chose `chose` on item `n`, called `title`; `told` is what the bot has to know.
pub fn decision(n: u32, title: &str, chose: &str, told: &str) -> String {
    let (title, chose) = (line(title), line(chose));
    format!(
        "{DECISION}{n}) {title}\n{chose}\n{told}\nYour reply shows on the item, not here, and so does what you ask or note there: don't say it twice. Say in a line or two what you did, or only: {}",
        session::NOTHING_NEW
    )
}

/// `told` is what the bots of the group did for item `n`, called `title`.
pub fn work(n: u32, title: &str, told: &str) -> String {
    format!(
        "{WORK}{n}) {}\n{told}\nYour reply shows on the item, not here: write only what the person should read there, short. When there is nothing for them yet, say only: {}",
        line(title),
        session::NOTHING_NEW
    )
}

/// What `prompt` is, when Arakun wrote it about an item.
pub fn parse(prompt: &str) -> Option<Aside> {
    let mut lines = prompt.trim_start().lines();
    let first = lines.next()?;
    let (kind, rest) = [
        (Kind::Message, MESSAGE),
        (Kind::Decision, DECISION),
        (Kind::Work, WORK),
    ]
    .into_iter()
    .find_map(|(kind, start)| Some((kind, first.strip_prefix(start)?)))?;
    let (n, title) = rest.split_once(')')?;
    let chose = match kind {
        Kind::Message | Kind::Work => "",
        Kind::Decision => lines.next().unwrap_or_default(),
    };
    Some(Aside {
        item: n.parse().ok()?,
        kind,
        title: title.trim().to_string(),
        chose: chose.trim().to_string(),
    })
}

/// A turn that ended about an item: when it started and what the bot said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub about: Aside,
    pub since: u64,
    pub reply: String,
    /// What it said in the turn before, when that was about the same item: it
    /// may have been put there after this one started.
    pub before: Option<String>,
}

/// Whether `e` starts a turn of its own. The prompt that goes on after a
/// usage limit is still about what the turn before was.
fn opens(e: &Entry) -> bool {
    e.opens_turn() && !matches!(e, Entry::User { text, .. } if text == limit_wait::PROMPT)
}

/// The last turn in `entries` that ended, when it was about an item. The next
/// prompt in the queue starts before anyone hears that a turn ended, so the
/// last one there may still run.
pub fn answered(entries: &[Arc<Entry>]) -> Option<Answered> {
    let ended = |e: &Entry| {
        matches!(
            e,
            Entry::User {
                elapsed_ms: Some(_),
                ..
            } | Entry::AutoTurn {
                elapsed_ms: Some(_),
                ..
            }
        )
    };
    let end = entries.iter().rposition(|e| ended(e))?;
    let start = entries[..=end].iter().rposition(|e| opens(e))?;
    let (about, since, reply) = turn_at(entries, start)?;
    let before = entries[..start]
        .iter()
        .rposition(|e| opens(e))
        .and_then(|at| turn_at(entries, at))
        .filter(|(a, ..)| a.item == about.item)
        .map(|(.., reply)| reply);
    Some(Answered {
        about,
        since,
        reply,
        before,
    })
}

fn turn_at(entries: &[Arc<Entry>], start: usize) -> Option<(Aside, u64, String)> {
    let Entry::User { text, at, .. } = &**entries.get(start)? else {
        return None;
    };
    let turn = entries[start + 1..].iter().take_while(|e| !opens(e));
    let said = turn.filter_map(|e| match &**e {
        Entry::Agent { text } if !text.trim().is_empty() => Some(text.trim()),
        _ => None,
    });
    Some((parse(text)?, *at, said.last()?.to_string()))
}

/// The item the turn that runs now is about.
pub fn running(entries: &[Arc<Entry>]) -> Option<Aside> {
    let last = entries.iter().rev().find(|e| e.opens_turn())?;
    let runs = matches!(
        &**last,
        Entry::User {
            elapsed_ms: None,
            ..
        }
    );
    runs.then(|| last_about(entries)).flatten().map(|(a, _)| a)
}

/// What the last turn is about, running or not.
pub fn last(entries: &[Arc<Entry>]) -> Option<Aside> {
    last_about(entries).map(|(a, _)| a)
}

/// When the last turn about `item` started, while the bot has said nothing
/// there since.
pub fn unanswered_since(entries: &[Arc<Entry>], item: &Item) -> Option<u64> {
    let start = entries.iter().rev().find(|e| opens(e))?;
    let Entry::User { text, at, .. } = &**start else {
        return None;
    };
    let said = |c: &Comment| c.by == By::Bot && c.at >= *at;
    let open = parse(text)?.item == item.number && !item.comments.iter().any(said);
    open.then_some(*at)
}

/// What the last turn is about, and its prompt.
fn last_about(entries: &[Arc<Entry>]) -> Option<(Aside, &str)> {
    match &**entries.iter().rev().find(|e| opens(e))? {
        Entry::User { text, .. } => Some((parse(text)?, text)),
        _ => None,
    }
}

/// How the last turn stands, when it is about an item and brought no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stand {
    /// `acts` once the bot did or wrote something in it.
    Running {
        acts: bool,
    },
    Stopped,
    /// With what went wrong, when the chat says it.
    Failed(Option<String>),
}

/// The last turn in `entries` about item `n`, and its prompt to send it
/// again. `busy`: a turn runs. Nothing once the bot answered.
pub fn stand(entries: &[Arc<Entry>], busy: bool, n: u32) -> Option<(Stand, &str)> {
    let (about, prompt) = last_about(entries).filter(|(a, _)| a.item == n)?;
    let start = entries.iter().rposition(|e| opens(e))?;
    let turn = &entries[start + 1..];
    let acts = |e: &Entry| {
        matches!(
            e,
            Entry::Agent { .. } | Entry::Thought { .. } | Entry::Tool(_)
        )
    };
    if busy {
        let acts = turn.iter().any(|e| acts(e));
        return Some((Stand::Running { acts }, prompt));
    }
    let notice = turn.iter().rev().find_map(|e| match &**e {
        Entry::Notice { text, error, .. } => Some((text, *error)),
        _ => None,
    });
    let stand = match notice {
        Some((text, true)) => Stand::Failed(Some(text.clone())),
        Some((text, false)) if text == "Stopped" => Stand::Stopped,
        // The person waits for an answer that never came.
        _ if about.kind == Kind::Message && turn_at(entries, start).is_none() => {
            Stand::Failed(None)
        }
        _ => return None,
    };
    Some((stand, prompt))
}

/// What a prompt in the queue goes after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// Nothing runs: it starts in a moment.
    Nothing,
    /// Another one on the same item.
    Same,
    /// What was said on another item, by its title.
    Item(String),
    /// Work of the chat about no item.
    Work,
}

/// Where the last prompt about item `n` is in `queue`, if it still waits.
pub fn waits_after(entries: &[Arc<Entry>], queue: &[String], busy: bool, n: u32) -> Option<After> {
    let at = queue
        .iter()
        .rposition(|p| parse(p).is_some_and(|a| a.item == n))?;
    let before = match at.checked_sub(1) {
        Some(b) => parse(&queue[b]),
        None if !busy => return Some(After::Nothing),
        None => running(entries),
    };
    Some(match before {
        Some(a) if a.item == n => After::Same,
        Some(a) => After::Item(a.title),
        None => After::Work,
    })
}

impl Answered {
    /// What goes on `item`: nothing when the bot had nothing to say, or
    /// already said it there.
    pub fn for_item(&self, item: &Item) -> Option<&str> {
        let own = |c: &&Comment| c.by == By::Bot && c.at >= self.since;
        let mut there = item.comments.iter().filter(own).map(|c| c.text.trim());
        let before = self.before.as_deref();
        let said = match there.next() {
            None => false,
            // One is the turn before's; another is this one's.
            Some(first) => Some(first) != before || there.next().is_some(),
        };
        (!session::is_nothing_new(&self.reply) && !said).then_some(self.reply.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::item::Question;

    fn item(asks: bool) -> Item {
        Item {
            number: 12,
            title: "Discounts".into(),
            question: asks.then(|| Question {
                text: "The review or the docs?".into(),
                options: vec!["Review".into(), "Docs".into()],
                ..Question::default()
            }),
            ..Item::default()
        }
    }

    #[test]
    fn what_arakun_says_about_an_item_is_known_again() {
        let m = parse(&message(&item(true), "look @invoice.png")).unwrap();
        assert_eq!((m.item, m.kind), (12, Kind::Message));
        let d = parse(&decision(
            9,
            "Bank (old)",
            "Use a\nfake key",
            "You asked: which?",
        ))
        .unwrap();
        assert_eq!((d.item, d.kind), (9, Kind::Decision));
        assert_eq!(
            (d.title.as_str(), d.chose.as_str()),
            ("Bank (old)", "Use a fake key")
        );
        for typed in ["About #12: why?", "", "(From Arakun: message on item #x)"] {
            assert_eq!(parse(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_message_on_a_question_says_it_still_waits() {
        let asks = message(&item(true), "why?");
        assert!(asks.contains("item decided 12") && asks.contains("the docs? [Review | Docs]"));
        assert!(!message(&item(false), "thanks").contains("decided"));
    }

    /// Prompts with when each started, whether it ended and what was said.
    fn chat(turns: &[(String, u64, bool, &str)]) -> Vec<Arc<Entry>> {
        let mut entries = Vec::new();
        for (text, at, ended, reply) in turns {
            entries.push(Arc::new(Entry::User {
                text: text.clone(),
                at: *at,
                elapsed_ms: ended.then_some(1),
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            }));
            if !reply.is_empty() {
                let text = reply.to_string();
                entries.push(Arc::new(Entry::Agent { text }));
            }
        }
        entries
    }

    #[test]
    fn the_reply_of_a_turn_is_kept_when_the_next_one_started() {
        let m = message(&item(true), "it is in E:");
        let e = chat(&[
            (m.clone(), 10, true, "Thanks, I have it."),
            (m.clone(), 20, false, ""),
        ]);
        let first = answered(&e).unwrap();
        assert_eq!(
            (first.reply.as_str(), first.since),
            ("Thanks, I have it.", 10)
        );
        assert_eq!(running(&e).map(|a| a.item), Some(12));

        // It is put there after the second started, and hides nothing of it.
        let mut items = crate::bots::Items {
            next: 12,
            ..Default::default()
        };
        let n = items.add("Discounts", None, None, By::Bot, 1).unwrap();
        assert!(first.for_item(items.get(n).unwrap()).is_some());
        items.comment(n, &first.reply, By::Bot, 20).unwrap();
        assert_eq!(first.for_item(items.get(n).unwrap()), None);
        let e = chat(&[
            (m.clone(), 10, true, "Thanks, I have it."),
            (m, 20, true, "Yes, on it."),
        ]);
        let second = answered(&e).unwrap();
        assert_eq!(second.for_item(items.get(n).unwrap()), Some("Yes, on it."));
        items.comment(n, &second.reply, By::Bot, 21).unwrap();
        assert_eq!(second.for_item(items.get(n).unwrap()), None);
        assert_eq!(running(&e), None);
    }

    fn notice(text: &str, error: bool) -> Arc<Entry> {
        Arc::new(Entry::Notice {
            text: text.into(),
            error,
            mark: None,
            places: Vec::new(),
        })
    }

    #[test]
    fn how_the_last_message_on_an_item_stands() {
        let m = message(&item(true), "why?");
        let of = |e: &[Arc<Entry>], busy| stand(e, busy, 12).map(|(s, _)| s);
        let mut e = chat(&[(m.clone(), 10, false, "")]);
        assert_eq!(of(&e, true), Some(Stand::Running { acts: false }));
        assert_eq!(stand(&e, true, 9), None);
        e.push(Arc::new(Entry::Agent { text: "One".into() }));
        assert_eq!(of(&e, true), Some(Stand::Running { acts: true }));

        // Answered: what it said is on the item.
        let e = chat(&[(m.clone(), 10, true, "One cent.")]);
        assert_eq!(of(&e, false), None);
        // Nothing came back.
        let mut e = chat(&[(m.clone(), 10, true, "")]);
        assert_eq!(of(&e, false), Some(Stand::Failed(None)));
        e.push(notice("Stopped", false));
        assert_eq!(of(&e, false), Some(Stand::Stopped));
        e.push(notice("API error", true));
        assert_eq!(of(&e, false), Some(Stand::Failed(Some("API error".into()))));
        assert_eq!(stand(&e, false, 12).unwrap().1, m);
        let mut twelve = item(true);
        assert_eq!(unanswered_since(&e, &twelve), Some(10));
        twelve.comments.push(Comment {
            by: By::Bot,
            at: 11,
            text: "One cent.".into(),
        });
        assert_eq!(unanswered_since(&e, &twelve), None);
    }

    #[test]
    fn a_turn_a_usage_limit_cut_is_still_about_its_item() {
        let m = message(&item(true), "why?");
        let on = || limit_wait::PROMPT.to_string();
        let e = chat(&[(m.clone(), 10, true, ""), (on(), 20, false, "")]);
        assert_eq!(running(&e).map(|a| a.item), Some(12));
        let e = chat(&[(m, 10, true, ""), (on(), 20, true, "One cent.")]);
        let a = answered(&e).unwrap();
        assert_eq!((a.about.item, a.reply.as_str()), (12, "One cent."));
    }

    #[test]
    fn a_message_that_waits_says_behind_what() {
        let m = message(&item(true), "why?");
        let other = decision(9, "Bank", "Fake key", "");
        let runs = |p: &str| chat(&[(p.to_string(), 10, false, "")]);
        let after = |e: &[Arc<Entry>], q: &[&String], busy| {
            let q: Vec<String> = q.iter().map(|p| p.to_string()).collect();
            waits_after(e, &q, busy, 12)
        };
        assert_eq!(after(&runs(&other), &[], true), None);
        let bank = Some(After::Item("Bank".into()));
        assert_eq!(after(&runs(&other), &[&m], true), bank);
        assert_eq!(after(&runs("hi"), &[&other, &m], true), bank);
        assert_eq!(after(&runs("hi"), &[&m], true), Some(After::Work));
        assert_eq!(after(&runs(&m), &[&m], true), Some(After::Same));
        assert_eq!(after(&[], &[&m], false), Some(After::Nothing));
    }

    #[test]
    fn a_reply_goes_on_the_item_once() {
        let mut items = crate::bots::Items::default();
        let n = items.add("a", None, None, By::Bot, 1).unwrap();
        let of = |items: &crate::bots::Items, reply: &str| {
            let e = chat(&[(message(&item(false), "?"), 10, true, reply)]);
            let says = answered(&e)?;
            says.for_item(items.get(n).unwrap()).map(str::to_string)
        };
        assert_eq!(of(&items, " One cent. ").as_deref(), Some("One cent."));
        assert_eq!(of(&items, "Nothing new."), None);
        assert_eq!(of(&items, "  "), None);
        // One from before this turn doesn't count.
        items.comment(n, "earlier", By::Bot, 9).unwrap();
        assert!(of(&items, "One cent.").is_some());
        items.comment(n, "One cent.", By::Bot, 11).unwrap();
        assert_eq!(of(&items, "One cent."), None);
    }
}
