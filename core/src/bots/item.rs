//! A bot's items, `items.json`: one per deliverable or decision it tracks,
//! with its status, what "done" means, the question it waits on the person
//! for, its links, comments and history. Work state lives here, never in the
//! bot's memory, which only keeps what stays true.
//!
//! Snoozed and stale are not statuses: snoozed is a date, and an item goes
//! quiet when nobody touched it for the bot's Stale after, so both are read
//! from the item at the moment they are shown.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::held::Held;

const DAY: u64 = 24 * 60 * 60;
/// The longest title; a longer one is cut by the person or the bot, not here.
pub const TITLE_MAX: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Planned,
    Working,
    /// On something outside: checks running, a reviewer, a date.
    Waiting,
    /// On the person: a question with its options.
    WaitingOnYou,
    Done,
    Canceled,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::Planned,
        Status::Working,
        Status::Waiting,
        Status::WaitingOnYou,
        Status::Done,
        Status::Canceled,
    ];

    /// The word the command line takes and prints.
    pub fn word(self) -> &'static str {
        match self {
            Status::Planned => "planned",
            Status::Working => "working",
            Status::Waiting => "waiting",
            Status::WaitingOnYou => "waiting-on-you",
            Status::Done => "done",
            Status::Canceled => "canceled",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        Status::ALL.into_iter().find(|st| st.word() == s)
    }

    pub fn is_closed(self) -> bool {
        matches!(self, Status::Done | Status::Canceled)
    }
}

/// Who did something to an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Bot,
    Person,
    /// Arakun itself: how something the person said yes to went.
    Arakun,
}

/// An answer the bot offers, and what it does when the person picks it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ChoiceFile", into = "ChoiceFile")]
pub struct Choice {
    pub label: String,
    pub does: Option<String>,
    /// The bot added it to a question that was already waiting.
    pub new: bool,
}

/// A choice in the file: plain words when nothing says what it does.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ChoiceFile {
    Label(String),
    Full {
        label: String,
        does: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new: bool,
    },
}

impl From<ChoiceFile> for Choice {
    fn from(c: ChoiceFile) -> Choice {
        match c {
            ChoiceFile::Label(label) => label.as_str().into(),
            ChoiceFile::Full { label, does, new } => Choice { label, does, new },
        }
    }
}

impl From<Choice> for ChoiceFile {
    fn from(c: Choice) -> ChoiceFile {
        match c {
            Choice {
                label,
                does: None,
                new: false,
            } => ChoiceFile::Label(label),
            Choice { label, does, new } => ChoiceFile::Full { label, does, new },
        }
    }
}

impl From<&str> for Choice {
    fn from(label: &str) -> Choice {
        Choice {
            label: label.to_string(),
            does: None,
            new: false,
        }
    }
}

impl Choice {
    /// `<label> => <what it does>`, as the command line takes it.
    pub fn parse(s: &str) -> Choice {
        let (label, does) = named(s);
        Choice {
            label: label.to_string(),
            does: nonempty(does),
            new: false,
        }
    }
}

/// Something the person reads to decide: a review's words, a line of the
/// docs, a few lines of a diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    /// Where it is from: a file, "The review".
    pub from: String,
    pub text: String,
}

impl Quote {
    /// `<from> => <text>`, as the command line takes it.
    pub fn parse(s: &str) -> Option<Quote> {
        let (from, text) = named(s);
        Some(Quote {
            from: from.to_string(),
            text: nonempty(text)?,
        })
    }
}

fn named(s: &str) -> (&str, Option<&str>) {
    match s.split_once("=>") {
        Some((name, rest)) => (name.trim(), Some(rest)),
        None => (s.trim(), None),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<Quote>,
    /// What Arakun does on a yes, when the question is one the gate made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Box<Held>>,
}

impl Question {
    /// The question in the language on screen: the process that held
    /// something may have written it in another.
    pub fn shown(&self) -> String {
        match &self.held {
            Some(h) => h.text(),
            None => self.text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub reason: String,
    /// When the wait gives up, if it has a deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    PullRequest,
    Issue,
    Url,
    File,
    Session,
    Automation,
}

impl LinkKind {
    pub const ALL: [LinkKind; 6] = [
        LinkKind::PullRequest,
        LinkKind::Issue,
        LinkKind::Url,
        LinkKind::File,
        LinkKind::Session,
        LinkKind::Automation,
    ];

    pub fn word(self) -> &'static str {
        match self {
            LinkKind::PullRequest => "pr",
            LinkKind::Issue => "issue",
            LinkKind::Url => "url",
            LinkKind::File => "file",
            LinkKind::Session => "session",
            LinkKind::Automation => "automation",
        }
    }

    pub fn parse(s: &str) -> Option<LinkKind> {
        LinkKind::ALL.into_iter().find(|k| k.word() == s)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub kind: LinkKind,
    /// A URL, an `owner/repo#n`, a path or an id, as the kind takes it.
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub by: By,
    pub at: u64,
    /// With `@path` for each image, as a prompt mentions one.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    Created,
    Edited,
    Status {
        from: Status,
        to: Status,
    },
    Commented,
    Linked,
    Snoozed {
        until: u64,
    },
    Unsnoozed,
    /// Kept here because the item drops its question once it is answered.
    Asked {
        text: String,
        /// The same question again, with other options.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        again: bool,
    },
    Answered,
    /// The person took back a decision the bot read in their message.
    Undone,
}

/// What the item's thread shows, one after the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Added,
    Asked(String),
    /// Changed the options of the question that waits.
    Changed,
    Said(String),
    Decided(String),
    Undone,
    Moved(Status),
    Snoozed(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub at: u64,
    pub by: By,
    pub step: Step,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    pub by: By,
    #[serde(flatten)]
    pub change: Change,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// Its number in this bot, never reused: `#12`.
    pub number: u32,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What has to be true for it to be done, so the bot and the person agree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_means: Option<String>,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    /// Arakun made it only to ask about something it holds, so the answer
    /// ends it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub only_asks: bool,
    /// The question the bot took as answered from the person's message, to
    /// ask again if it read them wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken: Option<Question>,
    /// What the person decided last, until it asks again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chose: Option<Choice>,
    /// It ended, or the bot answered there, and the person hasn't opened it
    /// since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unseen: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<Wait>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snoozed_until: Option<u64>,
    /// What the bot said when it closed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
    pub history: Vec<Event>,
    pub created: u64,
    /// The last time anyone touched it; what Stale after counts from.
    pub touched: u64,
}

impl Item {
    fn pulls(&self) -> impl Iterator<Item = &str> {
        self.links
            .iter()
            .filter(|l| l.kind == LinkKind::PullRequest)
            .map(|l| l.target.as_str())
    }

    /// Whether it asks for a yes to something Arakun holds.
    fn holds(&self) -> bool {
        self.question.as_ref().is_some_and(|q| q.held.is_some())
    }

    /// Whether its last decision is one the bot read in a message.
    pub fn can_undo_decision(&self) -> bool {
        self.taken.is_some() && self.status == Status::Working
    }

    /// When it began to wait on the person, so writing on it or changing its
    /// options doesn't move it in the queue.
    pub fn asked_at(&self) -> u64 {
        let asked = |e: &&Event| matches!(e.change, Change::Asked { again: false, .. });
        let last = self.history.iter().rev().find(asked);
        last.map_or(self.touched, |e| e.at)
    }

    /// What happened to it, oldest first.
    pub fn thread(&self) -> Vec<Told> {
        // Every comment has its event, in the same order.
        let mut words = self.comments.iter().map(|c| c.text.clone());
        let mut out: Vec<Told> = Vec::new();
        for e in &self.history {
            let step = match &e.change {
                Change::Created => Step::Added,
                Change::Asked { again: true, .. } => Step::Changed,
                Change::Asked { text, .. } => Step::Asked(text.clone()),
                Change::Commented => match words.next() {
                    Some(w) => Step::Said(w),
                    None => continue,
                },
                Change::Answered => match words.next() {
                    Some(w) => Step::Decided(w),
                    None => continue,
                },
                Change::Undone => Step::Undone,
                Change::Snoozed { until } => Step::Snoozed(*until),
                Change::Status { from, to } => {
                    let said = out.last().is_some_and(|t| {
                        t.at == e.at
                            && matches!(
                                (&t.step, to),
                                (Step::Asked(_) | Step::Changed, Status::WaitingOnYou)
                                    | (Step::Decided(_), Status::Working)
                            )
                    });
                    if said || from == to {
                        continue;
                    }
                    Step::Moved(*to)
                }
                Change::Edited | Change::Linked | Change::Unsnoozed => continue,
            };
            out.push(Told {
                at: e.at,
                by: e.by,
                step,
            });
        }
        out
    }

    /// What the bot answered there that the person hasn't seen.
    pub fn unseen_answer(&self) -> Option<&str> {
        let last = self.comments.last()?;
        (self.unseen && !self.status.is_closed() && last.by == By::Bot).then_some(&last.text)
    }

    pub fn is_snoozed(&self, now: u64) -> bool {
        self.snoozed_until.is_some_and(|t| t > now)
    }

    /// Open, not snoozed and untouched for `stale_after` days.
    pub fn is_stale(&self, now: u64, stale_after: Option<u8>) -> bool {
        let Some(days) = stale_after else {
            return false;
        };
        !self.status.is_closed()
            && !self.is_snoozed(now)
            && now.saturating_sub(self.touched) >= u64::from(days) * DAY
    }

    fn record(&mut self, by: By, now: u64, change: Change) {
        self.touched = now;
        self.history.push(Event {
            at: now,
            by,
            change,
        });
    }
}

impl Item {
    /// The person's answer becomes a comment, and the bot has it again.
    fn answered(&mut self, text: &str, now: u64) {
        self.comments.push(Comment {
            by: By::Person,
            at: now,
            text: text.to_string(),
        });
        self.record(By::Person, now, Change::Answered);
        let from = std::mem::replace(&mut self.status, Status::Working);
        let options = self.question.take().map(|q| q.options);
        let picked = options.into_iter().flatten().find(|c| c.label == text);
        self.chose = Some(picked.unwrap_or_else(|| text.into()));
        self.taken = None;
        let to = Status::Working;
        self.record(By::Person, now, Change::Status { from, to });
    }
}

/// Whether an item's link `target` is the pull request `pull`, which may say
/// only its number.
fn is_pull(target: &str, pull: &str) -> bool {
    let Some((repo, n)) = super::event::parse_subject(target) else {
        return false;
    };
    let Some((of, m)) = pull.split_once('#') else {
        return false;
    };
    m == n.to_string() && (of.is_empty() || of.eq_ignore_ascii_case(&repo))
}

/// How the queue groups items, in the order it shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    WaitingOnYou,
    InProgress,
    Planned,
    Snoozed,
    Stale,
    Closed,
}

impl Group {
    pub const ALL: [Group; 6] = [
        Group::WaitingOnYou,
        Group::InProgress,
        Group::Planned,
        Group::Snoozed,
        Group::Stale,
        Group::Closed,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Group::WaitingOnYou => "waiting on you",
            Group::InProgress => "in progress",
            Group::Planned => "planned",
            Group::Snoozed => "snoozed",
            Group::Stale => "gone quiet",
            Group::Closed => "closed",
        }
    }

    /// The group `item` shows in. A question waiting on the person stays on
    /// top even when old: going quiet is for work nobody is looking at.
    pub fn of(item: &Item, now: u64, stale_after: Option<u8>) -> Group {
        if item.status.is_closed() {
            Group::Closed
        } else if item.is_snoozed(now) {
            Group::Snoozed
        } else if item.status == Status::WaitingOnYou {
            Group::WaitingOnYou
        } else if item.is_stale(now, stale_after) {
            Group::Stale
        } else if item.status == Status::Planned {
            Group::Planned
        } else {
            Group::InProgress
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NoItem(u32),
    EmptyTitle,
    LongTitle,
    /// Waiting on the person needs the question it waits for.
    NeedsQuestion,
    /// Waiting needs what it waits on.
    NeedsReason,
    NothingToAnswer(u32),
    /// Arakun does something on a yes, so only the person in the window gives it.
    OnlyInWindow(u32),
    /// A bot can't move an item off what Arakun holds in it: the person would
    /// never see the question.
    HeldThere(u32),
    /// A bot can't drop its own question without a word to the person.
    AsksThere(u32),
    EmptyText,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoItem(n) => write!(f, "there is no item #{n}"),
            Error::EmptyTitle => write!(f, "an item needs a title"),
            Error::LongTitle => write!(f, "a title has at most {TITLE_MAX} characters"),
            Error::NeedsQuestion => write!(f, "waiting on you needs the question (--ask)"),
            Error::NeedsReason => write!(f, "waiting needs what it waits on (--wait)"),
            Error::NothingToAnswer(n) => write!(f, "#{n} asks nothing"),
            Error::OnlyInWindow(n) => write!(
                f,
                "#{n} asks for a yes that only the person can give, in Arakun"
            ),
            Error::HeldThere(n) => write!(
                f,
                "#{n} waits for the person's yes to what Arakun holds in it, and goes on when they answer: leave it as it is. Cancel it only to take the question back"
            ),
            Error::AsksThere(n) => write!(
                f,
                "#{n} waits for the person's answer: leave it, or ask it better with --ask. If their message decides it, `arakun bot item decided {n} <their choice>`. If it no longer matters, close it with --note saying why"
            ),
            Error::EmptyText => write!(f, "the text is empty"),
        }
    }
}

impl std::error::Error for Error {}

/// What a status change carries besides the status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Move {
    pub question: Option<Question>,
    pub wait: Option<Wait>,
    pub note: Option<String>,
}

/// The file: every item of one bot and the next number to give.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Items {
    pub next: u32,
    pub items: Vec<Item>,
}

impl Items {
    pub fn get(&self, n: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.number == n)
    }

    fn get_mut(&mut self, n: u32) -> Result<&mut Item, Error> {
        self.items
            .iter_mut()
            .find(|i| i.number == n)
            .ok_or(Error::NoItem(n))
    }

    /// Adds an item and returns its number.
    pub fn add(
        &mut self,
        title: &str,
        done_means: Option<&str>,
        description: Option<&str>,
        by: By,
        now: u64,
    ) -> Result<u32, Error> {
        let title = check_title(title)?;
        // Numbers start at 1 and are never reused, also after a file edited by
        // hand lost `next`.
        let number = self
            .next
            .max(self.items.iter().map(|i| i.number).max().unwrap_or(0) + 1)
            .max(1);
        self.next = number + 1;
        let mut item = Item {
            number,
            title: title.to_string(),
            description: nonempty(description),
            done_means: nonempty(done_means),
            created: now,
            ..Item::default()
        };
        item.record(by, now, Change::Created);
        self.items.push(item);
        Ok(number)
    }

    pub fn edit(
        &mut self,
        n: u32,
        title: Option<&str>,
        done_means: Option<&str>,
        description: Option<&str>,
        by: By,
        now: u64,
    ) -> Result<(), Error> {
        let title = title.map(check_title).transpose()?;
        let item = self.get_mut(n)?;
        if let Some(t) = title {
            item.title = t.to_string();
        }
        if let Some(d) = done_means {
            item.done_means = nonempty(Some(d));
        }
        if let Some(d) = description {
            item.description = nonempty(Some(d));
        }
        item.record(by, now, Change::Edited);
        Ok(())
    }

    /// Moves item `n` to `to`. Waiting on the person needs a question, and
    /// waiting a reason; leaving either drops it, so an answered question
    /// never shows again.
    pub fn set_status(
        &mut self,
        n: u32,
        to: Status,
        m: Move,
        by: By,
        now: u64,
    ) -> Result<(), Error> {
        let item = self.get_mut(n)?;
        let again = m.question.as_ref().is_some_and(|q| q.held.is_some());
        if by == By::Bot && item.holds() && !again && to != Status::Canceled {
            return Err(Error::HeldThere(n));
        }
        let says_why = to.is_closed() && nonempty(m.note.as_deref()).is_some();
        if by == By::Bot
            && item.status == Status::WaitingOnYou
            && !item.holds()
            && to != Status::WaitingOnYou
            && !says_why
        {
            return Err(Error::AsksThere(n));
        }
        item.taken = None;
        match to {
            Status::WaitingOnYou => {
                let q = m.question.filter(|q| !q.text.trim().is_empty());
                let mut q = q.ok_or(Error::NeedsQuestion)?;
                let text = q.shown();
                let before = item.question.take().filter(|b| b.shown() == text);
                if let Some(b) = &before {
                    for c in &mut q.options {
                        c.new = b.options.iter().all(|o| o.label != c.label);
                    }
                }
                item.question = Some(q);
                item.wait = None;
                item.chose = None;
                let again = before.is_some();
                item.record(by, now, Change::Asked { text, again });
            }
            Status::Waiting => {
                let w = m.wait.filter(|w| !w.reason.trim().is_empty());
                item.wait = Some(w.ok_or(Error::NeedsReason)?);
                item.question = None;
            }
            _ => {
                item.question = None;
                item.wait = None;
            }
        }
        if to.is_closed() {
            item.note = nonempty(m.note.as_deref());
            item.snoozed_until = None;
        } else if item.status.is_closed() {
            // Opened again: the old closing note no longer says how it ended.
            item.note = None;
        }
        let from = item.status;
        item.status = to;
        item.unseen = to.is_closed() && by == By::Bot;
        item.record(by, now, Change::Status { from, to });
        Ok(())
    }

    pub fn comment(&mut self, n: u32, text: &str, by: By, now: u64) -> Result<(), Error> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::EmptyText);
        }
        let item = self.get_mut(n)?;
        item.comments.push(Comment {
            by,
            at: now,
            text: text.to_string(),
        });
        item.record(by, now, Change::Commented);
        Ok(())
    }

    /// Somebody works on `n` now: one that waited for its turn moves on.
    pub fn started(&mut self, n: u32, now: u64) -> Result<(), Error> {
        if self.get_mut(n)?.status != Status::Planned {
            return Ok(());
        }
        self.set_status(n, Status::Working, Move::default(), By::Arakun, now)
    }

    /// The bot answered on `n`, which the person was not looking at.
    pub fn unsee(&mut self, n: u32) -> Result<(), Error> {
        self.get_mut(n)?.unseen = true;
        Ok(())
    }

    /// The person opened `n`.
    pub fn see(&mut self, n: u32) -> Result<(), Error> {
        self.get_mut(n)?.unseen = false;
        Ok(())
    }

    /// The person answers the question `n` waits on: the answer becomes a
    /// comment and the bot has the item again.
    pub fn answer(&mut self, n: u32, text: &str, now: u64) -> Result<(), Error> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Error::EmptyText);
        }
        let item = self.get_mut(n)?;
        if item.status != Status::WaitingOnYou {
            return Err(Error::NothingToAnswer(n));
        }
        if item.question.as_ref().is_some_and(|q| q.held.is_some()) {
            return Err(Error::OnlyInWindow(n));
        }
        item.answered(text, now);
        Ok(())
    }

    /// The bot read the person's decision in a message of theirs. What
    /// Arakun holds still needs their click.
    pub fn decided(&mut self, n: u32, text: &str, now: u64) -> Result<(), Error> {
        let question = self.get(n).and_then(|i| i.question.clone());
        self.answer(n, text, now)?;
        self.get_mut(n)?.taken = question;
        Ok(())
    }

    /// The bot read them wrong: it asks again.
    pub fn undo_decision(&mut self, n: u32, now: u64) -> Result<(), Error> {
        let item = self.get_mut(n)?;
        if !item.can_undo_decision() {
            return Err(Error::NothingToAnswer(n));
        }
        item.question = item.taken.take();
        item.chose = None;
        item.status = Status::WaitingOnYou;
        item.record(By::Person, now, Change::Undone);
        Ok(())
    }

    /// Asks the person before what the gate held happens: on the item about
    /// its pull request, or the one its session works on, else on a new one.
    /// Trying the same again changes the question there is. The item's number.
    pub fn hold(&mut self, held: Held, now: u64) -> u32 {
        let about = held.about();
        let again = |i: &&Item| {
            let q = i.question.as_ref().and_then(|q| q.held.as_ref());
            q.is_some_and(|h| h.is_again(&held))
        };
        let same_pull = |i: &&Item| about.iter().any(|p| i.pulls().any(|l| is_pull(l, p)));
        let works = |i: &&Item| {
            let at = |l: &Link| {
                l.kind == LinkKind::Session && Some(l.target.as_str()) == held.session.as_deref()
            };
            // One session may work on several: never ask under another
            // pull request's name.
            let other = !about.is_empty() && i.pulls().next().is_some();
            i.links.iter().any(at) && !other
        };
        let free = || {
            self.items
                .iter()
                .filter(|i| !i.status.is_closed() && i.question.is_none())
        };
        let there = self
            .items
            .iter()
            .find(again)
            .or_else(|| free().find(same_pull))
            .or_else(|| free().find(works));
        let pulls: Vec<String> = about
            .iter()
            .filter(|p| !p.starts_with('#'))
            .map(|p| p.to_string())
            .collect();
        let question = Question {
            text: held.text(),
            ..Question::default()
        };
        let n = match there {
            Some(i) => i.number,
            None => {
                let title: String = question.text.chars().take(TITLE_MAX).collect();
                let n = self
                    .add(&title, None, None, By::Bot, now)
                    .expect("a question has words");
                self.get_mut(n).expect("just added").only_asks = true;
                let session = held.session.iter().map(|id| (LinkKind::Session, id));
                let pulls = pulls.iter().map(|p| (LinkKind::PullRequest, p));
                for (kind, target) in pulls.chain(session) {
                    let link = Link {
                        kind,
                        target: target.clone(),
                        title: None,
                    };
                    self.link(n, link, By::Bot, now).expect("just added");
                }
                n
            }
        };
        let ask = Move {
            question: Some(Question {
                held: Some(Box::new(held)),
                ..question
            }),
            ..Move::default()
        };
        self.set_status(n, Status::WaitingOnYou, ask, By::Bot, now)
            .expect("it is there and asks something");
        n
    }

    /// The person said yes or no to what `n` holds: `text` is their answer,
    /// and the bot has the item again. What was held, for the window to do.
    pub fn settle(&mut self, n: u32, text: &str, now: u64) -> Result<Held, Error> {
        let item = self.get_mut(n)?;
        let held = item
            .question
            .as_mut()
            .and_then(|q| q.held.take())
            .ok_or(Error::NothingToAnswer(n))?;
        item.answered(text, now);
        Ok(*held)
    }

    /// What `n` held is over: closes it as `to` when it was there only to
    /// ask. Whether it did.
    pub fn end_ask(&mut self, n: u32, to: Status, now: u64) -> bool {
        let ends = self
            .get(n)
            .is_some_and(|i| i.only_asks && i.status == Status::Working);
        ends && self
            .set_status(n, to, Move::default(), By::Arakun, now)
            .is_ok()
    }

    pub fn link(&mut self, n: u32, link: Link, by: By, now: u64) -> Result<(), Error> {
        let item = self.get_mut(n)?;
        // The same link twice only refreshes its title.
        match item
            .links
            .iter_mut()
            .find(|l| l.kind == link.kind && l.target == link.target)
        {
            Some(l) => l.title = link.title.or(l.title.take()),
            None => item.links.push(link),
        }
        item.record(by, now, Change::Linked);
        Ok(())
    }

    /// Snoozes item `n` until `until`; a time already past wakes it.
    pub fn snooze(&mut self, n: u32, until: u64, by: By, now: u64) -> Result<(), Error> {
        let item = self.get_mut(n)?;
        if by == By::Bot && item.holds() && until > now {
            return Err(Error::HeldThere(n));
        }
        if until <= now {
            item.snoozed_until = None;
            item.record(by, now, Change::Unsnoozed);
        } else {
            item.snoozed_until = Some(until);
            item.record(by, now, Change::Snoozed { until });
        }
        Ok(())
    }

    /// The items in the queue's groups and order, empty groups left out; newest
    /// first inside a group, except closed ones, most recently closed first.
    pub fn grouped(&self, now: u64, stale_after: Option<u8>) -> Vec<(Group, Vec<&Item>)> {
        Group::ALL
            .into_iter()
            .filter_map(|g| {
                let mut rows: Vec<&Item> = self
                    .items
                    .iter()
                    .filter(|i| Group::of(i, now, stale_after) == g)
                    .collect();
                match g {
                    // The order the bot takes them in.
                    Group::Planned => rows.sort_by_key(|i| i.number),
                    Group::WaitingOnYou => {
                        rows.sort_by_key(|i| std::cmp::Reverse((i.asked_at(), i.number)));
                    }
                    _ => rows.sort_by_key(|i| std::cmp::Reverse((i.touched, i.number))),
                }
                (!rows.is_empty()).then_some((g, rows))
            })
            .collect()
    }
}

fn check_title(title: &str) -> Result<&str, Error> {
    let t = title.trim();
    if t.is_empty() {
        Err(Error::EmptyTitle)
    } else if t.chars().count() > TITLE_MAX {
        Err(Error::LongTitle)
    } else {
        Ok(t)
    }
}

fn nonempty(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> (Items, u32) {
        let mut items = Items::default();
        let n = items
            .add("Fix #3131", Some("checks green"), None, By::Bot, 100)
            .unwrap();
        (items, n)
    }

    fn ask(text: &str) -> Move {
        Move {
            question: Some(Question {
                text: text.into(),
                options: vec!["Allow it".into(), "Split it".into()],
                ..Question::default()
            }),
            ..Move::default()
        }
    }

    #[test]
    fn numbers_start_at_one_and_are_never_reused() {
        let mut items = Items::default();
        assert_eq!(items.add("a", None, None, By::Bot, 1), Ok(1));
        assert_eq!(items.add("b", None, None, By::Bot, 1), Ok(2));
        items.items.retain(|i| i.number != 2);
        assert_eq!(items.add("c", None, None, By::Bot, 1), Ok(3));
        // A file edited by hand that lost `next`.
        items.next = 0;
        assert_eq!(items.add("d", None, None, By::Bot, 1), Ok(4));
    }

    #[test]
    fn a_title_is_needed_and_trimmed() {
        let mut items = Items::default();
        assert_eq!(
            items.add("  ", None, None, By::Bot, 1),
            Err(Error::EmptyTitle)
        );
        let n = items
            .add("  Fix it ", Some("  "), None, By::Bot, 1)
            .unwrap();
        let item = items.get(n).unwrap();
        assert_eq!(item.title, "Fix it");
        assert_eq!(item.done_means, None);
        assert_eq!(item.history.len(), 1);
    }

    #[test]
    fn waiting_on_you_needs_a_question_and_waiting_a_reason() {
        let (mut items, n) = one();
        assert_eq!(
            items.set_status(n, Status::WaitingOnYou, Move::default(), By::Bot, 2),
            Err(Error::NeedsQuestion)
        );
        assert_eq!(
            items.set_status(n, Status::Waiting, Move::default(), By::Bot, 2),
            Err(Error::NeedsReason)
        );
        items
            .set_status(n, Status::WaitingOnYou, ask("Allow the lint?"), By::Bot, 2)
            .unwrap();
        assert_eq!(
            items
                .get(n)
                .unwrap()
                .question
                .as_ref()
                .unwrap()
                .options
                .len(),
            2
        );
    }

    #[test]
    fn an_answer_goes_back_to_the_bot_and_the_question_goes() {
        let (mut items, n) = one();
        assert_eq!(
            items.answer(n, "split it", 2),
            Err(Error::NothingToAnswer(n))
        );
        items
            .set_status(n, Status::WaitingOnYou, ask("Allow the lint?"), By::Bot, 2)
            .unwrap();
        items.answer(n, " Split it ", 3).unwrap();
        let item = items.get(n).unwrap();
        assert_eq!(item.status, Status::Working);
        assert_eq!(item.question, None);
        assert_eq!(item.comments[0].by, By::Person);
        assert_eq!(item.comments[0].text, "Split it");
        assert_eq!(item.touched, 3);
    }

    #[test]
    fn closing_keeps_the_note_and_opening_again_drops_it() {
        let (mut items, n) = one();
        let note = Move {
            note: Some("merged".into()),
            ..Move::default()
        };
        items.snooze(n, 500, By::Person, 2).unwrap();
        items.set_status(n, Status::Done, note, By::Bot, 3).unwrap();
        let item = items.get(n).unwrap();
        assert_eq!(item.note.as_deref(), Some("merged"));
        assert_eq!(item.snoozed_until, None);
        items
            .set_status(n, Status::Working, Move::default(), By::Person, 4)
            .unwrap();
        assert_eq!(items.get(n).unwrap().note, None);
        let last = &items.get(n).unwrap().history.last().unwrap().change;
        assert_eq!(
            *last,
            Change::Status {
                from: Status::Done,
                to: Status::Working
            }
        );
    }

    #[test]
    fn an_item_goes_quiet_only_when_open_unsnoozed_and_untouched() {
        let (mut items, n) = one();
        let later = 100 + 5 * DAY;
        assert!(!items.get(n).unwrap().is_stale(later - 1, Some(5)));
        assert!(items.get(n).unwrap().is_stale(later, Some(5)));
        assert!(!items.get(n).unwrap().is_stale(later, None));
        items.snooze(n, later + DAY, By::Person, 100).unwrap();
        assert!(!items.get(n).unwrap().is_stale(later, Some(5)));
        items
            .set_status(n, Status::Canceled, Move::default(), By::Person, 100)
            .unwrap();
        assert!(!items.get(n).unwrap().is_stale(later + 2 * DAY, Some(5)));
    }

    #[test]
    fn a_question_stays_on_top_even_when_old() {
        let (mut items, n) = one();
        items
            .set_status(n, Status::WaitingOnYou, ask("Allow?"), By::Bot, 100)
            .unwrap();
        let old = 100 + 30 * DAY;
        assert_eq!(
            Group::of(items.get(n).unwrap(), old, Some(3)),
            Group::WaitingOnYou
        );
    }

    #[test]
    fn work_on_a_planned_item_moves_it_and_leaves_the_rest() {
        let mut items = Items::default();
        for title in ["a", "b"] {
            items.add(title, None, None, By::Bot, 1).unwrap();
        }
        let status = |items: &Items, n| items.get(n).unwrap().status;
        items.started(1, 5).unwrap();
        assert_eq!(status(&items, 1), Status::Working);
        items
            .set_status(2, Status::Done, Move::default(), By::Bot, 6)
            .unwrap();
        items.started(2, 7).unwrap();
        assert_eq!(status(&items, 2), Status::Done);
        assert!(items.started(9, 7).is_err());
    }

    #[test]
    fn the_queue_lists_groups_in_order_newest_first() {
        let mut items = Items::default();
        let a = items.add("a", None, None, By::Bot, 10).unwrap();
        let b = items.add("b", None, None, By::Bot, 20).unwrap();
        let c = items.add("c", None, None, By::Bot, 30).unwrap();
        items
            .set_status(a, Status::Working, Move::default(), By::Bot, 40)
            .unwrap();
        items
            .set_status(c, Status::WaitingOnYou, ask("?"), By::Bot, 50)
            .unwrap();
        items
            .set_status(b, Status::Working, Move::default(), By::Bot, 60)
            .unwrap();
        let groups = items.grouped(70, Some(5));
        let shape: Vec<(Group, Vec<u32>)> = groups
            .iter()
            .map(|(g, rows)| (*g, rows.iter().map(|i| i.number).collect()))
            .collect();
        assert_eq!(
            shape,
            vec![
                (Group::WaitingOnYou, vec![c]),
                (Group::InProgress, vec![b, a]),
            ]
        );
    }

    #[test]
    fn a_link_twice_is_one_link() {
        let (mut items, n) = one();
        let pr = |title: Option<&str>| Link {
            kind: LinkKind::PullRequest,
            target: "ArakunAI/arakun#3131".into(),
            title: title.map(String::from),
        };
        items.link(n, pr(None), By::Bot, 2).unwrap();
        items.link(n, pr(Some("feat(bots)")), By::Bot, 3).unwrap();
        let item = items.get(n).unwrap();
        assert_eq!(item.links.len(), 1);
        assert_eq!(item.links[0].title.as_deref(), Some("feat(bots)"));
    }

    #[test]
    fn a_snooze_in_the_past_wakes_it() {
        let (mut items, n) = one();
        items.snooze(n, 50, By::Person, 100).unwrap();
        assert_eq!(items.get(n).unwrap().snoozed_until, None);
        assert_eq!(
            items.get(n).unwrap().history.last().unwrap().change,
            Change::Unsnoozed
        );
    }

    #[test]
    fn the_file_round_trips_and_words_parse_back() {
        let (mut items, n) = one();
        items
            .set_status(
                n,
                Status::Waiting,
                Move {
                    wait: Some(Wait {
                        reason: "checks on main".into(),
                        until: Some(900),
                    }),
                    ..Move::default()
                },
                By::Bot,
                2,
            )
            .unwrap();
        let back: Items = serde_json::from_str(&serde_json::to_string(&items).unwrap()).unwrap();
        assert_eq!(back, items);
        for s in Status::ALL {
            assert_eq!(Status::parse(s.word()), Some(s));
        }
        for k in LinkKind::ALL {
            assert_eq!(LinkKind::parse(k.word()), Some(k));
        }
    }

    fn merge(session: &str) -> Held {
        let mut h = Held::new(
            vec![crate::bots::autonomy::Act::Merge],
            crate::bots::held::What::Merge { pull: "#41".into() },
            crate::bots::held::Todo::Run {
                program: crate::bots::held::Program::Gh,
                args: vec!["pr".into(), "merge".into(), "41".into()],
                cwd: "/w".into(),
                stdin: None,
            },
        );
        h.session = Some(session.into());
        h
    }

    #[test]
    fn what_is_held_asks_on_the_item_its_session_works_on() {
        let (mut items, n) = one();
        let link = |target: &str| Link {
            kind: LinkKind::Session,
            target: target.into(),
            title: None,
        };
        items.link(n, link("s1"), By::Bot, 101).unwrap();
        assert_eq!(items.hold(merge("s1"), 102), n);
        assert_eq!(items.get(n).unwrap().status, Status::WaitingOnYou);
        // The same again changes the question there is, from any session.
        assert_eq!(items.hold(merge("s1"), 103), n);
        // One no item is about gets its own, linked to its session.
        items.settle(n, "Merge it", 104).unwrap();
        let other = items.hold(merge("s2"), 105);
        assert_ne!(other, n);
        assert_eq!(items.get(other).unwrap().links, [link("s2")]);
        // That one was only a question: the answer ends it, and not the other.
        items.settle(other, "Merge it", 106).unwrap();
        assert!(items.end_ask(other, Status::Done, 107));
        assert!(!items.end_ask(n, Status::Done, 107));
        assert_eq!(items.get(n).unwrap().status, Status::Working);
    }

    #[test]
    fn what_is_held_asks_on_the_item_of_its_pull_request() {
        let link = |kind, target: &str| Link {
            kind,
            target: target.into(),
            title: None,
        };
        let pull = |target| link(LinkKind::PullRequest, target);
        let (mut items, other) = one();
        // The one in progress, by the same session, is about another one.
        items.link(other, pull("a/b#8"), By::Bot, 101).unwrap();
        items
            .link(other, link(LinkKind::Session, "home"), By::Bot, 101)
            .unwrap();
        items
            .set_status(other, Status::Working, Move::default(), By::Bot, 101)
            .unwrap();
        let its = items.add("Refunds", None, None, By::Bot, 101).unwrap();
        let url = pull("https://github.com/A/b/pull/41");
        items.link(its, url, By::Bot, 101).unwrap();
        assert_eq!(items.hold(merge("home"), 102), its);
        // With no item about it, it asks on its own, with its link.
        let mut nine = merge("home");
        nine.what = crate::bots::held::What::Merge {
            pull: "a/b#9".into(),
        };
        nine.todo = crate::bots::held::Todo::Run {
            program: crate::bots::held::Program::Gh,
            args: vec!["pr".into(), "merge".into(), "9".into()],
            cwd: "/w".into(),
            stdin: None,
        };
        let own = items.hold(nine, 103);
        assert!(own != other && own != its);
        assert_eq!(items.get(own).unwrap().links[0], pull("a/b#9"));
    }

    #[test]
    fn a_bot_cannot_move_an_item_off_what_is_held_in_it() {
        let (mut items, n) = one();
        items
            .set_status(n, Status::Working, Move::default(), By::Bot, 101)
            .unwrap();
        let home = Link {
            kind: LinkKind::Session,
            target: "home".into(),
            title: None,
        };
        items.link(n, home, By::Bot, 101).unwrap();
        assert_eq!(items.hold(merge("home"), 102), n);
        let wait = Move {
            wait: Some(Wait {
                reason: "their yes".into(),
                until: None,
            }),
            ..Move::default()
        };
        for (to, m) in [
            (Status::Waiting, wait),
            (Status::Working, Move::default()),
            (Status::WaitingOnYou, ask("Ok?")),
            (Status::Done, Move::default()),
        ] {
            assert_eq!(
                items.set_status(n, to, m, By::Bot, 103),
                Err(Error::HeldThere(n))
            );
        }
        assert_eq!(items.snooze(n, 900, By::Bot, 103), Err(Error::HeldThere(n)));
        assert!(items.get(n).unwrap().holds());
        // Trying it again asks again, and the bot can take it back.
        assert_eq!(items.hold(merge("home"), 104), n);
        items
            .set_status(n, Status::Canceled, Move::default(), By::Bot, 105)
            .unwrap();
        assert!(!items.get(n).unwrap().holds());
    }

    #[test]
    fn only_the_window_settles_what_is_held_and_once() {
        let (mut items, n) = one();
        items
            .link(
                n,
                Link {
                    kind: LinkKind::Session,
                    target: "s1".into(),
                    title: None,
                },
                By::Bot,
                101,
            )
            .unwrap();
        items.hold(merge("s1"), 102);
        assert_eq!(items.answer(n, "yes", 103), Err(Error::OnlyInWindow(n)));
        assert_eq!(items.settle(n, "Merge it", 104), Ok(merge("s1")));
        let i = items.get(n).unwrap();
        assert_eq!((i.status, i.question.is_none()), (Status::Working, true));
        assert_eq!(i.comments.last().unwrap().text, "Merge it");
        assert_eq!(
            items.settle(n, "again", 105),
            Err(Error::NothingToAnswer(n))
        );
        // What is not held is answered, not settled.
        items
            .set_status(n, Status::WaitingOnYou, ask("Ok?"), By::Bot, 106)
            .unwrap();
        assert!(items.settle(n, "yes", 107).is_err());
    }

    /// An item that asks "Which?", with what each option does.
    fn asking() -> (Items, u32) {
        let (mut items, n) = one();
        items
            .set_status(n, Status::WaitingOnYou, ask("Which?"), By::Bot, 110)
            .unwrap();
        (items, n)
    }

    #[test]
    fn a_comment_leaves_the_question_waiting() {
        let (mut items, n) = asking();
        items
            .comment(n, "look @invoice.png", By::Person, 120)
            .unwrap();
        items.comment(n, "I saw it", By::Bot, 130).unwrap();
        let item = items.get(n).unwrap();
        assert_eq!(item.status, Status::WaitingOnYou);
        assert_eq!(item.question.as_ref().unwrap().text, "Which?");
        items.answer(n, "Split it", 140).unwrap();
        assert_eq!(items.get(n).unwrap().status, Status::Working);
    }

    #[test]
    fn a_bot_cannot_take_its_question_back_in_silence() {
        let (mut items, n) = asking();
        for to in [Status::Working, Status::Planned] {
            assert_eq!(
                items.set_status(n, to, Move::default(), By::Bot, 120),
                Err(Error::AsksThere(n))
            );
        }
        assert_eq!(
            items.set_status(n, Status::Done, Move::default(), By::Bot, 120),
            Err(Error::AsksThere(n))
        );
        // It may ask it better.
        items
            .set_status(n, Status::WaitingOnYou, ask("Which one?"), By::Bot, 130)
            .unwrap();
        // It ended elsewhere, and the bot says how.
        let why = Move {
            note: Some("You merged it on GitHub".into()),
            ..Move::default()
        };
        items
            .set_status(n, Status::Done, why, By::Bot, 140)
            .unwrap();
        // The person moves it as they like.
        let (mut items, n) = asking();
        items
            .set_status(n, Status::Done, Move::default(), By::Person, 120)
            .unwrap();
    }

    #[test]
    fn a_decision_taken_from_a_message_can_be_undone() {
        let (mut items, n) = asking();
        items.comment(n, "split it then", By::Person, 120).unwrap();
        items.decided(n, "Split it", 130).unwrap();
        assert_eq!(items.get(n).unwrap().status, Status::Working);
        assert!(items.get(n).unwrap().can_undo_decision());
        items.undo_decision(n, 140).unwrap();
        let item = items.get(n).unwrap();
        assert_eq!(item.status, Status::WaitingOnYou);
        assert_eq!(item.question.as_ref().unwrap().text, "Which?");
        assert!(!item.can_undo_decision());
        // What the person picked themselves has nothing to undo.
        items.answer(n, "Allow it", 150).unwrap();
        assert_eq!(items.undo_decision(n, 160), Err(Error::NothingToAnswer(n)));
    }

    #[test]
    fn the_thread_tells_what_happened_in_order() {
        let (mut items, n) = asking();
        items.comment(n, "what changes?", By::Person, 120).unwrap();
        items.comment(n, "one cent", By::Bot, 130).unwrap();
        items.answer(n, "Split it", 140).unwrap();
        items
            .set_status(n, Status::Done, Move::default(), By::Bot, 150)
            .unwrap();
        let told: Vec<(u64, By, Step)> = items
            .get(n)
            .unwrap()
            .thread()
            .into_iter()
            .map(|e| (e.at, e.by, e.step))
            .collect();
        assert_eq!(
            told,
            [
                (100, By::Bot, Step::Added),
                (110, By::Bot, Step::Asked("Which?".into())),
                (120, By::Person, Step::Said("what changes?".into())),
                (130, By::Bot, Step::Said("one cent".into())),
                (140, By::Person, Step::Decided("Split it".into())),
                (150, By::Bot, Step::Moved(Status::Done)),
            ]
        );
    }

    #[test]
    fn options_saved_as_plain_words_still_load() {
        let q: Question = serde_json::from_str(
            r#"{"text":"Which?","options":["A",{"label":"B","does":"Does b"}]}"#,
        )
        .unwrap();
        assert_eq!(q.options[0], Choice::from("A"));
        assert_eq!(q.options[1].does.as_deref(), Some("Does b"));
        assert_eq!(Choice::parse("B => Does b"), q.options[1]);
        assert_eq!(Choice::parse("A"), q.options[0]);
    }

    #[test]
    fn other_options_for_the_same_question_say_which_are_new() {
        let (mut items, n) = one();
        let with = |options: &[&str]| Move {
            question: Some(Question {
                text: "Which?".into(),
                options: options.iter().map(|o| (*o).into()).collect(),
                ..Question::default()
            }),
            ..Move::default()
        };
        let mut ask = |options: &[&str], now| {
            items
                .set_status(n, Status::WaitingOnYou, with(options), By::Bot, now)
                .unwrap();
            let i = items.get(n).unwrap();
            let q = i.question.as_ref().unwrap();
            let new: Vec<bool> = q.options.iter().map(|o| o.new).collect();
            (new, i.thread().last().unwrap().step.clone())
        };
        assert_eq!(
            ask(&["a", "b"], 110),
            (vec![false, false], Step::Asked("Which?".into()))
        );
        assert_eq!(ask(&["a", "c"], 120), (vec![false, true], Step::Changed));
        let kept = serde_json::to_string(&items).unwrap();
        assert_eq!(serde_json::from_str::<Items>(&kept).unwrap(), items);
    }

    #[test]
    fn what_was_picked_stays_until_it_asks_again() {
        let (mut items, n) = one();
        let mut m = ask("Which?");
        m.question.as_mut().unwrap().options = vec![Choice::parse("Docs => I leave the code")];
        items
            .set_status(n, Status::WaitingOnYou, m, By::Bot, 110)
            .unwrap();
        items.answer(n, "Docs", 120).unwrap();
        let chose = items.get(n).unwrap().chose.clone().unwrap();
        assert_eq!(chose.does.as_deref(), Some("I leave the code"));
        items
            .set_status(n, Status::WaitingOnYou, ask("And now?"), By::Bot, 130)
            .unwrap();
        assert_eq!(items.get(n).unwrap().chose, None);
    }

    #[test]
    fn what_the_bot_ends_is_unseen_until_opened() {
        let (mut items, n) = one();
        items
            .set_status(n, Status::Done, Move::default(), By::Bot, 110)
            .unwrap();
        assert!(items.get(n).unwrap().unseen);
        items.see(n).unwrap();
        assert!(!items.get(n).unwrap().unseen);
        items
            .set_status(n, Status::Canceled, Move::default(), By::Person, 120)
            .unwrap();
        assert!(!items.get(n).unwrap().unseen);
    }

    #[test]
    fn writing_on_a_question_keeps_its_place() {
        let (mut items, first) = one();
        let second = items.add("b", None, None, By::Bot, 100).unwrap();
        for (n, at) in [(first, 110), (second, 120)] {
            items
                .set_status(n, Status::WaitingOnYou, ask("Which?"), By::Bot, at)
                .unwrap();
        }
        items.comment(first, "why?", By::Person, 130).unwrap();
        let (_, rows) = &items.grouped(140, None)[0];
        let order: Vec<u32> = rows.iter().map(|i| i.number).collect();
        assert_eq!(order, [second, first]);
    }
}
