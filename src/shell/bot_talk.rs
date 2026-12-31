//! The thread of a group: what the bot that leads it and its members said to
//! each other for one thing the person asked. It shows in the Home Chat under
//! the message that asked for it, and in an item with only the item's part.
//! The person reads it; who they talk with is the leader.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, px,
};

use super::Shell;
use super::bot_item::step_row;
use super::bot_loader::{dots, step_of};
use super::bot_look::avatar;
use super::bot_panel::small_note;
use crate::agent::markdown::{self, Block, MdStyle};
use crate::agent::{Thread, ThreadView};
use crate::bots::group::{Group, How, State, Task};
use crate::bots::record::Picture;
use crate::bots::store;
use crate::bots::talk::{Stand, Talk};
use crate::island::fmt_elapsed;
use crate::model::unix_now;
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _, icon};

/// A message longer than this shows cut, until the person opens it.
const LINES: usize = 6;
const CHARS: usize = 420;

/// A message: its task, when, and what it was. It stays while more is said.
type Said = (u32, u64, How);

/// Who says it, or who it is said to.
#[derive(Clone, Debug, PartialEq)]
struct Face {
    name: SharedString,
    picture: Picture,
}

#[derive(Clone, PartialEq)]
enum Line {
    Said {
        key: Said,
        from: Face,
        to: SharedString,
        /// The session where the one it is said to reads it.
        opens: Option<String>,
        how: How,
        at: u64,
        text: String,
    },
    Note {
        says: SharedString,
        does: Option<Does>,
    },
    /// At it now.
    Works {
        who: Face,
        since: u64,
        thread: Option<WeakEntity<Thread>>,
    },
}

/// What the link after a note does.
#[derive(Clone, PartialEq)]
enum Does {
    /// Opens the leader's item that asks for the person's yes.
    See { leader: String, item: u32 },
    /// Lets a task that was stopped go on.
    GoOn { group: u32, task: u32 },
}

/// A thread as it is shown, with nothing left to look up.
#[derive(Clone, PartialEq)]
struct Shown {
    faces: Vec<Face>,
    title: SharedString,
    count: SharedString,
    /// At the end of its one line.
    stands: SharedString,
    working: bool,
    failed: bool,
    /// Something is still to come: it shows open until then.
    going: bool,
    lines: Vec<Line>,
}

/// A message's text, whole and cut.
struct Text {
    src: String,
    all: Rc<Vec<Block>>,
    cut: Option<Rc<Vec<Block>>>,
}

pub(super) struct TalkView {
    shown: Shown,
    /// As the person left it.
    open: Option<bool>,
    whole: HashSet<Said>,
    texts: HashMap<Said, Text>,
    shell: WeakEntity<Shell>,
    /// The chat it is in and the message it is under: its height changes
    /// there.
    chat: Option<(WeakEntity<ThreadView>, u64)>,
}

/// Where a thread shows: its group, the item it is cut to, and its request.
type Key = (u32, Option<u32>, u64);

/// The threads on screen.
#[derive(Default)]
pub(super) struct Talks(HashMap<Key, Entity<TalkView>>);

/// The rows of a cut table: its head, the line under it and two more.
const TABLE: usize = 4;

fn is_row(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

/// Whether line `i` is the head of a table, with its line under it.
fn heads_table(lines: &[&str], i: usize) -> bool {
    let rule = |l: &&str| is_row(l) && l.contains("--") && !l.contains(char::is_alphanumeric);
    is_row(lines[i]) && lines.get(i + 1).is_some_and(rule)
}

/// `text` with an empty line before each table that has none: agents often
/// write one right under a sentence, and Markdown then reads it as more of it.
fn tables_apart(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len() + 2);
    let mut code = false;
    for (i, line) in lines.iter().enumerate() {
        code ^= line.trim_start().starts_with("```");
        let after = i > 0 && !lines[i - 1].trim().is_empty() && !is_row(lines[i - 1]);
        if after && !code && heads_table(&lines, i) {
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out
}

/// `text` cut to a few lines, when it is longer. A table keeps its first rows.
fn cut(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let code = |l: &&str| l.trim_start().starts_with("```");
    let shown = lines.len().min(LINES);
    let table = (0..shown).find(|&i| heads_table(&lines, i));
    if let Some(at) = table.filter(|&at| !lines[..at].iter().any(code)) {
        let rows = lines[at..].iter().take_while(|l| is_row(l)).count();
        let before: usize = lines[..at].iter().map(|l| l.chars().count()).sum();
        if rows > TABLE && before < CHARS {
            return Some(lines[..at + TABLE].join("\n"));
        }
    }
    let by_lines = text
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(text.len(), |(at, _)| at);
    let by_chars = text
        .char_indices()
        .nth(CHARS)
        .map_or(text.len(), |(at, _)| at);
    let end = by_lines.min(by_chars);
    // A few words more are not worth a click.
    if text[end..].trim().chars().count() < 60 {
        return None;
    }
    let mut short = &text[..end];
    if by_chars < by_lines {
        short = short.rfind(' ').map_or(short, |at| &short[..at]);
    }
    let mut out = short.trim_end().to_string();
    // A table cut in its head is no table, and what follows one goes apart.
    let row = |l: &&str| l.trim_start().starts_with('|');
    let rows = out.lines().rev().take_while(row).count();
    let before = out.lines().count() - rows;
    if (1..3).contains(&rows) && before > 0 {
        let kept: Vec<&str> = out.lines().take(before).collect();
        out = kept.join("\n").trim_end().to_string();
    }
    out.push_str(if rows >= 3 { "\n\n…" } else { "…" });
    let fence = |l: &&str| l.trim_start().starts_with("```");
    if out.lines().filter(fence).count() % 2 == 1 {
        out.push_str("\n```");
    }
    Some(out)
}

/// `text` with who it is said to before it, which opens their session.
fn addressed(to: &str, opens: Option<&str>, text: &str) -> String {
    let name: String = to.chars().filter(|c| !"[]*_`<>\\".contains(*c)).collect();
    let who = match opens {
        Some(id) => format!("[@{name}]({}{id})", markdown::SESSION_LINK),
        None => format!("**@{name}**"),
    };
    let first = text.trim_start().chars().next();
    // A list, a heading, a quote, a table or code starts on a line of its own.
    let block = first.is_some_and(|c| "#>-*+|`~".contains(c) || c.is_ascii_digit());
    let start = text.trim_start();
    let inline = start.starts_with("**") || start.starts_with('`') && !start.starts_with("```");
    let gap = if block && !inline { "\n\n" } else { " " };
    format!("{who}{gap}{}", text.trim())
}

fn tag(label: SharedString, color: gpui::Hsla) -> gpui::Div {
    div()
        .flex_none()
        .px(ui::sp(4.))
        .rounded(ui::rad(4.))
        .border_1()
        .border_color(color.opacity(0.5))
        .ty(Type::Caption)
        .text_color(color)
        .child(label)
}

fn card(works: bool) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(2.))
        .px(ui::sp(12.))
        .py(ui::sp(8.))
        .rounded(ui::rad(8.))
        .border_1()
        .border_color(if works {
            theme::working().opacity(0.6)
        } else {
            theme::border()
        })
        .bg(theme::fill_raised())
}

fn card_head(name: SharedString) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .min_h(px(20.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .ty(Type::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
}

impl TalkView {
    fn is_open(&self) -> bool {
        self.open.unwrap_or(self.shown.going)
    }

    /// The thread as it is now. What was said stays as it was drawn.
    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        for line in &shown.lines {
            let Line::Said {
                key,
                to,
                opens,
                text,
                ..
            } = line
            else {
                continue;
            };
            let text = &tables_apart(text);
            let src = addressed(to, opens.as_deref(), text);
            if self.texts.get(key).is_none_or(|t| t.src != src) {
                let read = |s: &str| Rc::new(markdown::parse(s));
                let short = cut(text).map(|t| read(&addressed(to, opens.as_deref(), &t)));
                let text = Text {
                    all: read(&src),
                    cut: short,
                    src,
                };
                self.texts.insert(*key, text);
            }
        }
        if shown != self.shown {
            // It closes by itself once: opened again, it stays as it was left.
            if self.shown.going && !shown.going {
                self.open = None;
            }
            self.shown = shown;
            self.resized(cx);
        } else if self.shown.working {
            cx.notify();
        }
    }

    fn resized(&self, cx: &mut Context<Self>) {
        if let Some((chat, at)) = &self.chat {
            let at = *at;
            let _ = chat.update(cx, |c, cx| c.under_turn_changed(at, cx));
        }
        cx.notify();
    }

    fn render_head(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.shown;
        let open = self.is_open();
        let says = format!("{} {}, {}", s.title, s.count, s.stands);
        div()
            .id("talk-head")
            .map(|d| ui::labelled(d, gpui::Role::Button, says))
            .aria_expanded(open)
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .cursor_pointer()
            .when(!open, |d| d.border_1().border_color(theme::border_subtle()))
            .hover(|d| d.bg(theme::fill_hover()))
            .child(
                icon(
                    if open {
                        "arrow-down01"
                    } else {
                        "arrow-right01"
                    },
                    12.,
                )
                .flex_none()
                .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(ui::sp(2.))
                    .children(s.faces.iter().take(4).map(|f| avatar(&f.picture, 18.))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .child(s.title.clone()),
            )
            .child(small_note(s.count.clone(), theme::text_subtle()).flex_none())
            .child(div().flex_1())
            .child(
                small_note(
                    s.stands.clone(),
                    if s.failed {
                        theme::error().into()
                    } else {
                        theme::text_subtle()
                    },
                )
                .flex_none(),
            )
            .when(s.working, |d| d.child(dots(theme::working())))
            // action: none, folds a part of this chat.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open = Some(!open);
                this.resized(cx);
            }))
    }

    fn render_line(&self, line: &Line, last: bool, i: usize, cx: &mut Context<Self>) -> AnyElement {
        match line {
            Line::Said {
                key, from, how, at, ..
            } => {
                let mark = match how {
                    How::Question => Some(tag(t!("bots-talk-question"), theme::needs_you())),
                    How::Failed => Some(tag(t!("bots-talk-failed"), theme::error().into())),
                    _ => None,
                };
                let text = &self.texts[key];
                let whole = self.whole.contains(key);
                let blocks = match &text.cut {
                    Some(cut) if !whole => cut,
                    _ => &text.all,
                };
                let key = *key;
                let more = text.cut.is_some().then(|| {
                    let label = if whole {
                        t!("bots-talk-less")
                    } else {
                        t!("bots-talk-all")
                    };
                    self.render_does(("talk-more", i), label, true)
                        // action: none, shows the rest of a message.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.whole.remove(&key) {
                                this.whole.insert(key);
                            }
                            this.resized(cx);
                        }))
                });
                let body = card(false)
                    .child(
                        card_head(from.name.clone())
                            .children(mark)
                            .child(div().flex_1())
                            .child(small_note(clock(*at), theme::text_faint()).flex_none()),
                    )
                    .child(markdown::render_untrusted(
                        ("talk-text", i),
                        blocks,
                        MdStyle::compact(),
                    ))
                    .children(more.map(|m| div().flex().child(m)));
                step_row(avatar(&from.picture, 18.), last, body.into_any_element())
            }
            Line::Note { says, does } => {
                let mark = div().size(px(6.)).rounded_full().bg(theme::text_faint());
                let link = does.clone().map(|does| {
                    let label = match does {
                        Does::See { .. } => t!("bots-talk-see"),
                        Does::GoOn { .. } => t!("bots-talk-go-on"),
                    };
                    self.render_does(("talk-does", i), label, false)
                        // action: none, opens an item, or sends a task on.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // Later: the window brings this thread up to date too.
                            let (shell, does) = (this.shell.clone(), does.clone());
                            window.defer(cx, move |window, cx| {
                                let _ = shell.update(cx, |s, cx| s.talk_does(&does, window, cx));
                            });
                        }))
                });
                let body = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui::sp(6.))
                    .min_h(px(20.))
                    .child(small_note(says.clone(), theme::text_subtle()))
                    .children(link);
                step_row(mark.into_any_element(), last, body.into_any_element())
            }
            Line::Works { who, since, thread } => {
                let live = thread.as_ref().and_then(|t| t.upgrade());
                let step = live.and_then(|t| step_of(t.read(cx).entries()));
                let took = Duration::from_secs(unix_now().saturating_sub(*since));
                let body = card(true)
                    .child(
                        card_head(who.name.clone())
                            .child(small_note(t!("bots-talk-on-it"), theme::text_subtle()))
                            .child(dots(theme::working()))
                            .child(div().flex_1())
                            .child(small_note(fmt_elapsed(took), theme::text_faint()).flex_none()),
                    )
                    .children(step.map(|s| {
                        div()
                            .truncate()
                            .ty(Type::Caption)
                            .font_family(theme::FONT_MONO)
                            .text_color(theme::text_subtle())
                            .child(s)
                    }));
                step_row(avatar(&who.picture, 18.), last, body.into_any_element())
            }
        }
    }

    fn render_does(
        &self,
        id: (&'static str, usize),
        label: SharedString,
        quiet: bool,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
            .map(ui::focusable)
            .flex_none()
            .cursor_pointer()
            .ty(Type::Caption)
            .text_color(if quiet {
                theme::text_subtle()
            } else {
                theme::link().into()
            })
            .hover(|d| d.underline())
            .child(label)
    }
}

impl Render for TalkView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.is_open();
        let mut col = div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(self.render_head(cx));
        if open {
            let count = self.shown.lines.len();
            let mut lines = div().flex().flex_col().pt(ui::sp(8.)).pl(ui::sp(4.));
            for (i, line) in self.shown.lines.iter().enumerate() {
                lines = lines.child(self.render_line(line, i + 1 == count, i, cx));
            }
            col = col.child(lines);
        }
        col
    }
}

/// "07:02", with its day when that is not today.
fn clock(at: u64) -> SharedString {
    let same_day = |a: crate::schedule::Local, b: crate::schedule::Local| {
        (a.year, a.month, a.day) == (b.year, b.month, b.day)
    };
    let now = unix_now();
    match (crate::schedule::local(at), crate::schedule::local(now)) {
        (Some(a), Some(n)) if same_day(a, n) => format!("{:02}:{:02}", a.hour, a.minute).into(),
        _ => crate::schedule::when(at, now).into(),
    }
}

/// "Fern", "Fern and Ivy", "Fern, Ivy and Moss".
pub(super) fn names(all: &[String]) -> SharedString {
    match all {
        [] => SharedString::default(),
        [one] => one.clone().into(),
        [rest @ .., last] => t!(
            "bots-talk-names",
            first = rest.join(", "),
            last = last.as_str()
        ),
    }
}

impl Shell {
    fn face(&self, id: &str) -> Face {
        let bot = self.listed_bot(id).map(|l| &l.bot);
        Face {
            name: bot
                .map_or_else(|| id.to_string(), |b| b.name.clone())
                .into(),
            picture: bot.map(|b| b.picture.clone()).unwrap_or_default(),
        }
    }

    /// Brings the threads on screen up to date with what the groups said.
    pub(super) fn sync_talks(&mut self, cx: &mut Context<Self>) {
        let mut seen: HashSet<Key> = HashSet::new();
        for g in self.groups.list.clone() {
            let chat = self.home_view(&g.leader);
            let mut items: Vec<Option<u32>> = vec![None];
            for t in &g.tasks {
                if t.item.is_some() && !items.contains(&t.item) {
                    items.push(t.item);
                }
            }
            for item in items {
                let talks = g.talks(item);
                let mut under: Vec<(u64, gpui::AnyView)> = Vec::new();
                for (i, talk) in talks.iter().enumerate() {
                    let key = (g.id, item, talk.thread);
                    let shown = self.shown_talk(&g, talk, item, i + 1 == talks.len(), cx);
                    let chat = chat.as_ref().filter(|_| item.is_none());
                    let view = self.talk_view(key, chat, cx);
                    view.update(cx, |v, cx| v.show(shown, cx));
                    under.push((talk.thread, view.into()));
                    seen.insert(key);
                }
                if let Some(chat) = chat.as_ref().filter(|_| item.is_none()) {
                    chat.update(cx, |c, cx| c.set_under_turns(under, cx));
                }
            }
        }
        self.bot_talks.0.retain(|k, _| seen.contains(k));
    }

    fn talk_view(
        &mut self,
        key: Key,
        chat: Option<&Entity<ThreadView>>,
        cx: &mut Context<Self>,
    ) -> Entity<TalkView> {
        let chat = chat.map(|c| (c.downgrade(), key.2));
        if let Some(there) = self.bot_talks.0.get(&key) {
            there.update(cx, |v, _| v.chat = chat);
            return there.clone();
        }
        let shell = cx.weak_entity();
        let view = cx.new(|_| TalkView {
            shown: Shown {
                faces: Vec::new(),
                title: SharedString::default(),
                count: SharedString::default(),
                stands: SharedString::default(),
                working: false,
                failed: false,
                going: false,
                lines: Vec::new(),
            },
            open: None,
            whole: HashSet::new(),
            texts: HashMap::new(),
            shell,
            chat,
        });
        self.bot_talks.0.insert(key, view.clone());
        view
    }

    /// The chat of the bot's Home Chat, while it is open.
    fn home_view(&self, bot: &str) -> Option<Entity<ThreadView>> {
        let bot = &self.listed_bot(bot)?.bot;
        let env = self.find_env(&store::dir(&store::root(), &bot.id))?;
        let home = env.session_index(bot.home_chat.as_deref()?)?;
        Some(env.sessions[home].live.as_ref()?.view.clone())
    }

    fn shown_talk(
        &self,
        g: &Group,
        talk: &Talk,
        item: Option<u32>,
        last: bool,
        cx: &Context<Self>,
    ) -> Shown {
        let name = |id: &str| self.face(id).name;
        let leader = self.face(&g.leader);
        let home = self.listed_bot(&g.leader);
        let home = home.and_then(|l| l.bot.home_chat.clone());
        let tasks = talk.tasks();
        let mut lines: Vec<Line> = Vec::new();
        for (t, s) in &talk.lines {
            let who = name(&t.member);
            let bot = who.as_ref();
            let note = |says| Line::Note { says, does: None };
            lines.push(match s.how {
                How::Given => Line::Said {
                    key: (t.id, s.at, s.how),
                    from: leader.clone(),
                    to: who.clone(),
                    opens: t.session.clone(),
                    how: s.how,
                    at: s.at,
                    text: s.text.clone(),
                },
                How::Answered | How::Question | How::Failed => Line::Said {
                    key: (t.id, s.at, s.how),
                    from: self.face(&t.member),
                    to: leader.name.clone(),
                    opens: home.clone(),
                    how: s.how,
                    at: s.at,
                    text: s.text.clone(),
                },
                How::Stopped => {
                    let over = t.state == State::Stopped;
                    let is_last = t.talk.last() == Some(*s);
                    Line::Note {
                        says: t!("bots-talk-you-stopped", bot = bot),
                        does: (over && is_last && g.has(&t.member)).then_some(Does::GoOn {
                            group: g.id,
                            task: t.id,
                        }),
                    }
                }
                How::CalledOff => note(t!(
                    "bots-talk-leader-stopped",
                    leader = leader.name.as_ref(),
                    bot = bot
                )),
                How::Resumed => note(t!("bots-talk-you-resumed", bot = bot)),
                How::Allowed => note(t!("bots-talk-you-allowed", what = s.text.as_str())),
                How::Refused => note(t!("bots-talk-you-refused", what = s.text.as_str())),
            });
        }
        let mut held = false;
        for t in &tasks {
            if let Some((n, _)) = self.held_for(g, t) {
                held = true;
                lines.push(Line::Note {
                    says: t!("bots-talk-held", bot = name(&t.member).to_string()),
                    // The item it is on is open already.
                    does: (item != Some(n)).then(|| Does::See {
                        leader: g.leader.clone(),
                        item: n,
                    }),
                });
            }
        }
        let busy_with = |t: &Task| {
            let other = |o: &&Task| o.member == t.member && o.id != t.id;
            g.active().filter(other).any(|o| o.state == State::Working)
        };
        for t in tasks.iter().filter(|t| t.state.is_active()) {
            lines.push(if t.state == State::Waiting && busy_with(t) {
                Line::Note {
                    says: t!("bots-talk-next", bot = name(&t.member).to_string()),
                    does: None,
                }
            } else {
                let dir = store::dir(&store::root(), &t.member);
                let session = t.session.as_deref().filter(|_| t.state == State::Working);
                let thread = session.and_then(|id| self.live_session(&dir, id));
                Line::Works {
                    who: self.face(&t.member),
                    since: t.at,
                    thread: thread.map(|t| t.downgrade()),
                }
            });
        }
        let stand = talk.stand();
        let named = |ids: &[String]| {
            let all: Vec<String> = ids.iter().map(|id| name(id).to_string()).collect();
            names(&all)
        };
        let worked = || crate::agent::fmt_elapsed(talk.worked() * 1000).into();
        let leader_busy = self
            .home_chat_live(&g.leader)
            .is_some_and(|t| t.read(cx).is_busy());
        let asks = held || stand == Stand::Asks && last && !leader_busy;
        let stands: SharedString = match &stand {
            Stand::Working(n) => t!("bots-talk-working", count = *n),
            _ if asks => t!("bots-talk-waits"),
            Stand::Failed(who) => t!("bots-talk-could-not", who = named(who).to_string()),
            Stand::Stopped(who) => t!("bots-talk-stopped", who = named(who).to_string()),
            Stand::Asks | Stand::Over => worked(),
        };
        let working = matches!(stand, Stand::Working(_));
        let members: Vec<String> = talk.members().iter().map(|m| m.to_string()).collect();
        let faces = members.iter().map(|m| self.face(m));
        // Folded, it would hide the way to let the work go on.
        let may_go_on = |l: &Line| {
            let Line::Note { does, .. } = l else {
                return false;
            };
            matches!(does, Some(Does::GoOn { .. }))
        };
        let stopped = last && lines.iter().any(may_go_on);
        Shown {
            faces: std::iter::once(leader.clone()).chain(faces).collect(),
            title: t!(
                "bots-talk-title",
                leader = leader.name.as_ref(),
                members = named(&members).to_string()
            ),
            count: t!("bots-talk-count", count = talk.messages()),
            stands,
            working,
            failed: matches!(stand, Stand::Failed(_)) && !asks,
            going: working
                || asks
                || stopped
                || stand == Stand::Asks && last
                || tasks.iter().any(|t| !t.told),
            lines,
        }
    }

    fn talk_does(&mut self, does: &Does, window: &mut Window, cx: &mut Context<Self>) {
        match does {
            Does::See { leader, item } => self.open_bot_item(leader, *item, false, window, cx),
            Does::GoOn { group, task } => {
                self.edit_group(*group, cx, |g| {
                    let _ = g.resume(*task, unix_now());
                });
                self.sync_talks(cx);
            }
        }
    }

    /// The threads about item `n` of the bot that leads, oldest first, each
    /// with when it began.
    pub(super) fn item_talks(&self, leader: &str, n: u32) -> Vec<(u64, Entity<TalkView>)> {
        let Some(g) = self.groups.led_by(leader) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for talk in g.talks(Some(n)) {
            if let Some(view) = self.bot_talks.0.get(&(g.id, Some(n), talk.thread)) {
                out.push((talk.lines[0].1.at, view.clone()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_message_is_cut_and_a_short_one_is_whole() {
        assert_eq!(cut("Done.\n\nAll 14 tests pass."), None);
        let words = "word ".repeat(200);
        let short = cut(&words).unwrap();
        assert!(short.ends_with("word…") && short.chars().count() <= CHARS + 1);
        let lines = "- one thing here\n".repeat(20);
        assert_eq!(cut(&lines).unwrap().lines().count(), LINES);
        let code = format!("Look:\n```js\n{}```", "let a = 1;\n".repeat(20));
        assert!(cut(&code).unwrap().ends_with("\n```"));
    }

    #[test]
    fn a_table_is_cut_after_its_first_rows() {
        let head = "| A | B |\n|---|---|";
        let table = |before: &str, rows: usize| {
            let rows = "\n| a | b |".repeat(rows);
            tables_apart(&format!("{before}{head}{rows}"))
        };
        let two = format!("{head}\n| a | b |\n| a | b |");
        assert_eq!(cut(&table("", 20)), Some(two.clone()));
        assert_eq!(cut(&table("Files:\n", 3)), Some(format!("Files:\n\n{two}")));
        assert_eq!(cut(&table("Files:\n", 2)), None);
        let code = format!("```\nx\n{head}\n```");
        assert_eq!(tables_apart(&code), code);
    }

    #[test]
    fn code_that_is_cut_is_closed() {
        let code = format!("Look:\n```js\n{}```", "let a = 1;\n".repeat(20));
        assert!(cut(&code).unwrap().ends_with("\n```"));
    }

    #[test]
    fn a_message_starts_with_who_it_is_for() {
        let link = markdown::SESSION_LINK;
        assert_eq!(
            addressed("Docs", Some("s1"), "Write it"),
            format!("[@Docs]({link}s1) Write it")
        );
        assert_eq!(addressed("Do[cs]", None, "**Done**"), "**@Docs** **Done**");
        assert_eq!(addressed("Docs", None, "`a()` ok"), "**@Docs** `a()` ok");
        assert_eq!(addressed("Docs", None, "- a\n- b"), "**@Docs**\n\n- a\n- b");
    }

    #[test]
    fn names_read_as_a_list() {
        let all: Vec<String> = ["Fern", "Ivy", "Moss"].map(String::from).into();
        assert_eq!(names(&all[..1]), "Fern");
        assert_eq!(names(&all[..2]), "Fern and Ivy");
        assert_eq!(names(&all), "Fern, Ivy and Moss");
    }
}
