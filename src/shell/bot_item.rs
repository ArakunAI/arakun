//! An item open in the bot panel: its thread, the question it waits on with
//! its options, and a box to write about it. What is written there stays on
//! the item and never answers its question by itself.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, ClipboardEntry, Context, Entity, ExternalPaths, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Window, div, img,
    px,
};

use super::bot_look::avatar;
use super::bot_panel::{Opened, pull_url, render_held, section, status_color, status_label, text};
use super::bots::Listed;
use super::{ContextMenu, MenuTarget, Shell};
use crate::agent::{Thread, attach};
use crate::bots::item::{By, Change, Choice, Item, LinkKind, Move, Question, Quote, Step, Told};
use crate::bots::{Bot, Status as ItemStatus, aside, store};
use crate::input::{self, InputEvent, TextInput};
use crate::model;
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _, icon};

/// The most an image in the thread takes, at the panel's usual width.
const IMAGE_W: f32 = 290.;
const IMAGE_H: f32 = 180.;

/// What is being written about an item: kept while the person looks at
/// another, until it is sent.
pub(super) struct ItemBox {
    input: Entity<TextInput>,
    images: Vec<PathBuf>,
    error: Option<SharedString>,
    _sub: Subscription,
}

/// The items on both sides of `n` in the queue's order, and its place among
/// those of its group.
pub(super) struct Around {
    pub before: Option<u32>,
    pub after: Option<u32>,
    pub at: usize,
    pub of: usize,
}

pub(super) fn around(listed: &Listed, n: u32, now: u64) -> Option<Around> {
    let groups = listed.items.grouped(now, listed.bot.stale_after);
    let all: Vec<u32> = groups
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|i| i.number))
        .collect();
    let ix = all.iter().position(|i| *i == n)?;
    let (_, own) = groups
        .iter()
        .find(|(_, rows)| rows.iter().any(|i| i.number == n))?;
    Some(Around {
        before: ix.checked_sub(1).map(|i| all[i]),
        after: all.get(ix + 1).copied(),
        at: own.iter().position(|i| i.number == n)? + 1,
        of: own.len(),
    })
}

/// The next item that waits on the person, once `n` doesn't.
pub(super) fn next_ask(listed: &Listed, n: u32, now: u64) -> Option<&Item> {
    let here = listed.items.get(n)?;
    if here.status == ItemStatus::WaitingOnYou || here.chose.is_none() {
        return None;
    }
    listed
        .items
        .items
        .iter()
        .filter(|i| i.number != n && i.status == ItemStatus::WaitingOnYou && !i.is_snoozed(now))
        .max_by_key(|i| (i.asked_at(), i.number))
}

/// Copies an image next to the bot, where nothing cleans it up while the
/// item mentions it.
fn keep_image(dir: &Path, bytes: &[u8], ext: &str) -> std::io::Result<PathBuf> {
    let dir = dir.join("files");
    std::fs::create_dir_all(&dir)?;
    crate::state::save_paste(&dir, bytes, ext)
}

/// An option in the open item: its name and what the bot does then.
pub(super) fn choice(id: SharedString, c: &Choice) -> gpui::Stateful<gpui::Div> {
    let says = match &c.does {
        Some(does) => format!("{}. {does}", c.label),
        None => c.label.clone(),
    };
    choice_card(c)
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, says))
        .map(ui::focusable)
        .cursor_pointer()
        .hover(|d| d.bg(theme::fill_hover()))
}

fn choice_card(c: &Choice) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .px(ui::sp(12.))
        .py(ui::sp(6.))
        .rounded(ui::rad(8.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::fill_raised())
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .ty(Type::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().min_w_0().child(c.label.clone()))
                .when(c.new, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .px(ui::sp(4.))
                            .rounded(ui::rad(ui::RADIUS_SM))
                            .bg(theme::needs_you())
                            .ty(Type::Caption)
                            .text_color(theme::background())
                            .child(t!("bots-item-option-new")),
                    )
                }),
        )
        .children(c.does.clone().map(|does| {
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(does)
        }))
}

fn small(label: impl Into<SharedString>) -> gpui::Div {
    div()
        .ty(Type::Caption)
        .text_color(theme::text_faint())
        .child(label.into())
}

/// A step of the thread: its mark, the line down to the next one, and what
/// it says.
pub(super) fn step_row(mark: AnyElement, last: bool, body: AnyElement) -> AnyElement {
    div()
        .flex()
        .gap(ui::sp(8.))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .w(px(18.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(px(20.))
                        .child(mark),
                )
                .when(!last, |d| {
                    d.child(div().flex_1().w(px(1.)).bg(theme::border()))
                }),
        )
        .child(div().flex_1().min_w_0().pb(ui::sp(8.)).child(body))
        .into_any_element()
}

/// What the person reads to decide. Lines of a diff keep their colors, and
/// `pull` is where all of it is.
fn render_quote(i: usize, q: &Quote, pull: Option<String>) -> AnyElement {
    let lines: Vec<&str> = q.text.lines().collect();
    let diff = lines.iter().all(|l| l.starts_with(['+', '-', ' ', '@']))
        && lines.iter().any(|l| l.starts_with(['+', '-']));
    let words = div().flex().flex_col().min_w_0();
    let words = if diff {
        words
            .font_family(theme::FONT_MONO)
            .ty(Type::Caption)
            .children(lines.iter().map(|l| {
                let color = match l.chars().next() {
                    Some('+') => theme::diff_add().into(),
                    Some('-') => theme::diff_del().into(),
                    _ => theme::text_subtle(),
                };
                div().text_color(color).child(l.to_string())
            }))
    } else {
        words.child(text(q.text.clone()))
    };
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(4.))
        .mt(ui::sp(8.))
        .p(ui::sp(8.))
        .rounded(ui::rad(8.))
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .child(small(q.from.clone()).flex_1().min_w_0().truncate())
                .children(pull.filter(|_| diff).map(|url| {
                    let open = t!("bots-item-open-diff");
                    div()
                        .id(("bot-quote-diff", i))
                        .map(|d| ui::labelled(d, gpui::Role::Link, open.clone()))
                        .map(ui::focusable)
                        .flex_none()
                        .cursor_pointer()
                        .ty(Type::Caption)
                        .text_color(theme::link())
                        .hover(|d| d.underline())
                        .child(open)
                        // action: none, a link, opened as chat text opens one.
                        .on_click(move |_, window, cx| {
                            crate::agent::markdown::open_link(&url, window, cx);
                        })
                })),
        )
        .child(words)
        .into_any_element()
}

impl Shell {
    /// Opens item `n` of `bot` in the panel, with its box ready; `write`
    /// puts the caret there.
    pub(super) fn open_bot_item(
        &mut self,
        bot: &str,
        n: u32,
        write: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = (bot.to_string(), n);
        if !self.bot_panel.writing.contains_key(&key) {
            let input = cx.new(|cx| TextInput::new(t!("bots-item-write"), cx).multiline(1, 6));
            let at = key.clone();
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::SubmitAlt => this.send_item_box(&at.0, at.1, window, cx),
                    InputEvent::Changed => cx.notify(),
                    InputEvent::Cancel => window.focus(&this.focus, cx),
                    _ => {}
                },
            );
            self.bot_panel.writing.insert(
                key.clone(),
                ItemBox {
                    input,
                    images: Vec::new(),
                    error: None,
                    _sub: sub,
                },
            );
        }
        if write {
            let focus = self.bot_panel.writing[&key].input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        self.bot_panel.tab = super::bot_panel::BotTab::Queue;
        self.show_bot_panel(cx);
        self.bot_panel.open = Some((bot.to_string(), Opened::Item(n)));
        self.bot_panel.thread_scroll.scroll_to_bottom();
        self.see_bot_item(bot, n, cx);
        cx.notify();
    }

    /// A link in the chat of the bot on screen names its item `n`.
    pub(super) fn open_linked_item(&mut self, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        let bot = self
            .bot_on_screen()
            .filter(|l| l.items.get(n).is_some())
            .map(|l| l.bot.id.clone());
        if let Some(bot) = bot {
            self.open_bot_item(&bot, n, false, window, cx);
        }
    }

    /// The person opened it: it is no longer one that ended unseen.
    pub(super) fn see_bot_item(&mut self, bot: &str, n: u32, cx: &mut Context<Self>) {
        if self.bot_item(bot, n).is_some_and(|i| i.unseen) {
            self.edit_bot_items(bot, cx, |its, _| its.see(n));
        }
    }

    pub(super) fn shows_item(&self, bot: &str, n: u32) -> bool {
        matches!(&self.bot_panel.open, Some((b, Opened::Item(at))) if b == bot && *at == n)
    }

    /// What was decided on `n` and the next question are at its start.
    pub(super) fn show_item_start(&self, bot: &str, n: u32) {
        if self.shows_item(bot, n) {
            let start = gpui::point(px(0.), px(0.));
            self.bot_panel.thread_scroll.set_offset(start);
        }
    }

    /// The last thing said on `n`, while it is open.
    pub(super) fn show_item_end(&self, bot: &str, n: u32) {
        if self.shows_item(bot, n) {
            self.bot_panel.thread_scroll.scroll_to_bottom();
        }
    }

    /// Sends what is in the item's box.
    fn send_item_box(&mut self, bot: &str, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.bot_panel.writing.get_mut(&(bot.to_string(), n)) else {
            return;
        };
        let mut words = b.input.read(cx).text().trim().to_string();
        if words.is_empty() && b.images.is_empty() {
            return;
        }
        for image in std::mem::take(&mut b.images) {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(&attach::mention(&image.to_string_lossy()));
        }
        b.error = None;
        b.input.update(cx, |i, cx| i.clear(cx));
        self.message_bot_item(bot, n, &words, window, cx);
        self.bot_panel.thread_scroll.scroll_to_bottom();
    }

    fn add_item_images(&mut self, bot: &str, n: u32, paths: &[PathBuf], cx: &mut Context<Self>) {
        let dir = store::dir(&store::root(), bot);
        let Some(b) = self.bot_panel.writing.get_mut(&(bot.to_string(), n)) else {
            return;
        };
        b.error = None;
        for path in paths {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png");
            let kept = attach::mime_type(path)
                .and_then(|_| std::fs::read(path).ok())
                .and_then(|bytes| keep_image(&dir, &bytes, ext).ok());
            match kept {
                Some(p) => b.images.push(p),
                None => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    b.error = Some(t!("bots-item-image-refused", name = name.as_ref()));
                }
            }
        }
        cx.notify();
    }

    /// An image on the clipboard goes in the box; false leaves the paste to
    /// the text field.
    fn paste_in_item_box(&mut self, bot: &str, n: u32, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_clipboard(gpui::ClipboardKind::Standard) else {
            return false;
        };
        let dir = store::dir(&store::root(), bot);
        let mut took = false;
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    took = true;
                    let kept = keep_image(
                        &dir,
                        &image.bytes,
                        super::composer::image_ext(&image.format),
                    );
                    if let Some(b) = self.bot_panel.writing.get_mut(&(bot.to_string(), n)) {
                        match kept {
                            Ok(p) => b.images.push(p),
                            Err(e) => eprintln!("arakun: could not save the pasted image: {e}"),
                        }
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    took = true;
                    self.add_item_images(bot, n, paths.paths(), cx);
                }
                ClipboardEntry::String(_) => {}
            }
        }
        cx.notify();
        took
    }

    fn pick_item_images(&mut self, bot: &str, n: u32, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("composer-attach-picker")),
        });
        let bot = bot.to_string();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(picked))) = rx.await {
                let _ = this.update(cx, |this, cx| this.add_item_images(&bot, n, &picked, cx));
            }
        })
        .detach();
    }

    /// The item in place of the queue: its head and its box stay, and the
    /// thread between them scrolls.
    pub(super) fn render_open_item(
        &self,
        listed: &Listed,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.render_item_head(listed, item, cx))
            .child(
                div()
                    .id("bot-item-thread")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.bot_panel.thread_scroll)
                    .px(ui::sp(12.))
                    .pb(ui::sp(8.))
                    .child(self.render_item_body(listed, item, cx)),
            )
            .child(self.render_item_foot(&listed.bot, item, cx))
            .into_any_element()
    }

    fn render_item_head(&self, listed: &Listed, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let n = item.number;
        let around = around(listed, n, model::unix_now());
        let back = self.render_bot_back(None, cx).into_any_element();
        let arrow = |id: &'static str, icon, label: SharedString, to: Option<u32>| {
            let bot = listed.bot.id.clone();
            ui::icon_button(id, icon, 12., label)
                .map(ui::focusable)
                .when(to.is_none(), |d| d.opacity(0.4))
                // action: none, the next one of this panel's list.
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(to) = to {
                        this.open_bot_item(&bot, to, false, window, cx);
                    }
                }))
        };
        let (before, after) = around
            .as_ref()
            .map_or((None, None), |a| (a.before, a.after));
        let place = around.map(|a| t!("bots-item-place", at = a.at, count = a.of));
        let status = status_label(item.status);
        let ended = item.history.iter().rev().find_map(|e| match e.change {
            Change::Status { to, .. } if to == item.status && to.is_closed() => {
                Some(crate::schedule::when(e.at, model::unix_now()))
            }
            _ => None,
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .px(ui::sp(12.))
            .pb(ui::sp(8.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(4.))
                    .child(div().flex_1().child(back))
                    .children(place.map(small))
                    .child(arrow(
                        "bot-item-before",
                        "arrow-up01",
                        t!("bots-item-before"),
                        before,
                    ))
                    .child(arrow(
                        "bot-item-after",
                        "arrow-down01",
                        t!("bots-item-after"),
                        after,
                    )),
            )
            .child(
                div()
                    .ty(Type::Body)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.title.clone()),
            )
            .child(
                div()
                    .id("bot-item-status")
                    .map(|d| ui::labelled(d, gpui::Role::Button, status.clone()))
                    .aria_expanded(
                        matches!(self.menu.as_ref().map(|m| m.target), Some(MenuTarget::BotItem(at)) if at == n),
                    )
                    .map(ui::focusable)
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .mt(ui::sp(4.))
                    .cursor_pointer()
                    .ty(Type::Caption)
                    .text_color(status_color(item.status))
                    .child(status_mark(item.status))
                    .child(status)
                    .child(icon("arrow-down01", 10.).text_color(theme::text_faint()))
                    .children(ended.map(small))
                    // action: none, a menu of what `arakun bot item` does.
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                        this.menu = Some(ContextMenu {
                            target: MenuTarget::BotItem(n),
                            at: ev.position() + gpui::point(px(-8.), px(12.)),
                        });
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// What the person can do with the item whatever it is doing.
    pub(super) fn render_bot_item_menu(&self, n: u32, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = ui::menu_panel("bot-item-menu", 180.);
        let Some((bot, item)) = self
            .bot_on_screen()
            .and_then(|l| Some((l.bot.id.clone(), l.items.get(n)?)))
        else {
            return panel.into_any_element();
        };
        let row = |id: &'static str, mark, label, danger, to: Option<ItemStatus>| {
            let bot = bot.clone();
            ui::menu_item(id, mark, label, danger, true)
                // action: none, the same as `arakun bot item`.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.edit_bot_items(&bot, cx, |its, now| match to {
                        Some(to) => its.set_status(n, to, Move::default(), By::Person, now),
                        None => its.snooze(n, now + 24 * 60 * 60, By::Person, now),
                    });
                }))
        };
        if item.status.is_closed() {
            panel = panel.child(row(
                "bot-item-reopen",
                "arrow-left01",
                t!("bots-item-reopen"),
                false,
                Some(ItemStatus::Planned),
            ));
        } else {
            panel = panel
                .child(row(
                    "bot-item-snooze",
                    "clock01",
                    t!("bots-item-snooze"),
                    false,
                    None,
                ))
                .child(row(
                    "bot-item-done",
                    "tick02",
                    t!("bots-item-done"),
                    false,
                    Some(ItemStatus::Done),
                ))
                .child(row(
                    "bot-item-cancel",
                    "cancel01",
                    t!("bots-item-cancel"),
                    true,
                    Some(ItemStatus::Canceled),
                ));
        }
        panel.into_any_element()
    }

    fn render_item_body(&self, listed: &Listed, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let bot = &listed.bot;
        let mut col = div().flex().flex_col();
        if let Some(chose) = &item.chose {
            col = col
                .child(section(t!("bots-item-step-decided")))
                .child(choice_card(chose));
        }
        if let Some(next) = next_ask(listed, item.number, model::unix_now()) {
            col = col.child(self.render_next_ask(bot, next, cx));
        }
        if let Some(done) = item.done_means.clone() {
            col = col
                .child(section(t!("bots-item-done-means")))
                .child(text(done));
        }
        if let Some(d) = item.description.clone() {
            col = col.child(section(t!("bots-item-about"))).child(text(d));
        }
        if let Some(w) = &item.wait {
            col = col
                .child(section(t!("bots-item-waits-on")))
                .child(text(w.reason.clone()));
        }
        if let Some(q) = &item.question {
            let pull = item
                .links
                .iter()
                .filter(|l| l.kind == LinkKind::PullRequest)
                .find_map(|l| pull_url(&l.target))
                .map(|url| format!("{}/files", url.trim_end_matches('/')));
            let quotes = q.quotes.iter().enumerate();
            col = col
                .children(quotes.map(|(i, q)| render_quote(i, q, pull.clone())))
                .children(q.held.as_deref().and_then(render_held));
        }
        col.children(self.render_item_link_list(item, cx))
            .child(section(t!("bots-item-activity")))
            .child(self.render_item_thread(bot, item, cx))
            .into_any_element()
    }

    /// The question to go on with after answering this one.
    fn render_next_ask(&self, bot: &Bot, next: &Item, cx: &mut Context<Self>) -> AnyElement {
        let label = t!("bots-item-next", title = next.title.as_str());
        let asks = next.question.as_ref().map(Question::shown);
        let (id, n) = (bot.id.clone(), next.number);
        div()
            .id("bot-item-next")
            .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .mt(ui::sp(12.))
            .px(ui::sp(12.))
            .py(ui::sp(8.))
            .rounded(ui::rad(8.))
            .cursor_pointer()
            .bg(theme::content())
            .text_color(theme::background())
            .hover(|d| d.opacity(0.9))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .ty(Type::Body)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .children(asks.map(|a| div().truncate().ty(Type::Caption).child(a))),
            )
            .child(icon("arrow-right01", 14.).text_color(theme::background()))
            // action: none, opens another item in this panel.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_bot_item(&id, n, false, window, cx);
            }))
            .into_any_element()
    }

    fn render_item_link_list(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (i, link) in item.links.iter().enumerate() {
            let target = link.target.clone();
            let opens = match link.kind {
                LinkKind::Session => match self.open_session_act(&target) {
                    Some(act) => Some(act),
                    None => continue,
                },
                _ => None,
            };
            let label: SharedString = match (&link.title, link.kind) {
                (Some(title), _) => title.clone().into(),
                (None, LinkKind::Session) => t!("bots-link-session"),
                (None, _) => target.clone().into(),
            };
            rows.push(
                div()
                    .id(("bot-item-link", i))
                    .map(|d| ui::labelled(d, gpui::Role::Link, label.clone()))
                    .map(ui::focusable)
                    .truncate()
                    .cursor_pointer()
                    .ty(Type::Body)
                    .text_color(theme::link())
                    .hover(|d| d.underline())
                    .child(label)
                    // action: none, a link, opened as chat text opens one;
                    // a session's is the action that opens it.
                    .on_click(cx.listener(move |this, _, window, cx| match &opens {
                        Some(act) => {
                            let _ = this.run_action(
                                act.clone(),
                                crate::actions::Caller::Person,
                                None,
                                window,
                                cx,
                            );
                        }
                        None => crate::agent::markdown::open_link(
                            pull_url(&target).as_deref().unwrap_or(&target),
                            window,
                            cx,
                        ),
                    }))
                    .into_any_element(),
            );
        }
        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .child(section(t!("bots-item-links")))
                .children(rows)
                .into_any_element()
        })
    }

    /// What was said goes in a card, and what was done in a line.
    fn render_item_thread(&self, bot: &Bot, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let told = item.thread();
        let last_decision = told
            .iter()
            .rposition(|t| matches!(t.step, Step::Decided(_)))
            .filter(|_| item.can_undo_decision());
        let waits = self.item_waits_note(bot, item.number, cx);
        let live = self
            .render_item_now(bot, item.number, cx)
            .or_else(|| self.render_live_work(item, cx));
        let count = told.len() + usize::from(live.is_some());
        let mut col = div().flex().flex_col();
        // What the group said about it goes where it began.
        let mut talks = self.item_talks(&bot.id, item.number).into_iter().peekable();
        for (i, t) in told.iter().enumerate() {
            while let Some((_, talk)) = talks.next_if(|(at, _)| *at < t.at) {
                col = col.child(div().pb(ui::sp(8.)).child(talk));
            }
            let last = i + 1 == count;
            let undo = last_decision == Some(i);
            let note = waits
                .clone()
                .filter(|_| i + 1 == told.len() && t.by == By::Person);
            col = col.child(self.render_step(bot, item, t, i, last, undo, note, cx));
        }
        col.children(talks.map(|(_, talk)| div().pb(ui::sp(8.)).child(talk)))
            .children(live)
            .into_any_element()
    }

    /// The session that works on it now, to look in.
    fn render_live_work(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .find(|s| {
                s.status == model::Status::Working
                    && item
                        .links
                        .iter()
                        .any(|l| l.kind == LinkKind::Session && l.target == s.id.as_ref())
            })?;
        let act = self.open_session_act(&session.id)?;
        let doing = session
            .headline
            .clone()
            .unwrap_or_else(|| session.title.clone());
        let open = t!("bots-link-session");
        let body = div()
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .min_h(px(20.))
            .child(small(doing).min_w_0().truncate())
            .child(
                div()
                    .id("bot-item-live")
                    .map(|d| ui::labelled(d, gpui::Role::Link, open.clone()))
                    .map(ui::focusable)
                    .flex_none()
                    .cursor_pointer()
                    .ty(Type::Caption)
                    .text_color(theme::link())
                    .hover(|d| d.underline())
                    .child(open)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = this.run_action(
                            act.clone(),
                            crate::actions::Caller::Person,
                            None,
                            window,
                            cx,
                        );
                    })),
            );
        let mark = super::rail::status_dot(model::Status::Working).into_any_element();
        Some(step_row(mark, true, body.into_any_element()))
    }

    /// The chat where the bot reads what is said on its items.
    pub(super) fn home_thread<'a>(&self, bot: &Bot, cx: &'a Context<Self>) -> Option<&'a Thread> {
        let env = self.find_env(&store::dir(&store::root(), &bot.id))?;
        let home = env.session_index(bot.home_chat.as_deref()?)?;
        let live = env.sessions[home].live.as_ref()?;
        Some(live.thread.read(cx))
    }

    /// The same chat, to change it.
    pub(super) fn home_chat_live(&self, bot: &str) -> Option<Entity<Thread>> {
        let bot = &self.bots.iter().find(|l| l.bot.id == bot)?.bot;
        let env = self.find_env(&store::dir(&store::root(), &bot.id))?;
        let home = env.session_index(bot.home_chat.as_deref()?)?;
        Some(env.sessions[home].live.as_ref()?.thread.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn render_step(
        &self,
        bot: &Bot,
        item: &Item,
        told: &Told,
        i: usize,
        last: bool,
        undo: bool,
        note: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let who: SharedString = match told.by {
            By::Person => t!("bots-item-you"),
            By::Bot => bot.name.clone().into(),
            // l10n: the app's own name.
            By::Arakun => "Arakun".into(),
        };
        let age = model::age(told.at);
        let (head, words) = match &told.step {
            Step::Asked(q) => (t!("bots-item-step-asked", who = who.as_ref()), q),
            Step::Said(w) => (who.clone(), w),
            Step::Decided(w) => (t!("bots-item-step-decided"), w),
            step => {
                let line = match step {
                    Step::Changed => t!("bots-item-step-changed", who = who.as_ref()),
                    Step::Added => t!("bots-item-step-added", who = who.as_ref()),
                    Step::Undone => t!("bots-item-step-undone"),
                    Step::Snoozed(until) => t!(
                        "bots-item-snoozed",
                        when = crate::schedule::when(*until, told.at)
                    ),
                    Step::Moved(ItemStatus::Done) => {
                        t!("bots-item-step-done", who = who.as_ref())
                    }
                    Step::Moved(ItemStatus::Canceled) => {
                        t!("bots-item-step-canceled", who = who.as_ref())
                    }
                    Step::Moved(to) => {
                        let to = status_label(*to);
                        t!(
                            "bots-item-step-moved",
                            who = who.as_ref(),
                            status = to.as_ref()
                        )
                    }
                    Step::Asked(_) | Step::Said(_) | Step::Decided(_) => unreachable!(),
                };
                let mark = match step {
                    Step::Moved(s) if s.is_closed() => status_mark(*s),
                    _ => div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(theme::text_faint())
                        .into_any_element(),
                };
                let why = matches!(step, Step::Moved(s) if s.is_closed())
                    .then(|| item.note.clone())
                    .flatten()
                    .filter(|_| last);
                let body = div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(6.))
                            .min_h(px(20.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(line),
                            )
                            .child(small(age).flex_none()),
                    )
                    .children(why.map(text));
                return step_row(mark, last, body.into_any_element());
            }
        };
        let mark = match told.by {
            By::Bot => avatar(&bot.picture, 18.).into_any_element(),
            _ => icon("user", 14.)
                .text_color(theme::text_subtle())
                .into_any_element(),
        };
        let dir = store::dir(&store::root(), &bot.id);
        let (words, images) = attach::split_images(words, &dir);
        let blocks = crate::agent::markdown::parse(&words);
        let (id, n) = (bot.id.clone(), item.number);
        let body = div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text_muted())
                            .child(head),
                    )
                    .child(small(age).flex_none()),
            )
            .when(!words.is_empty(), |d| {
                d.child(crate::agent::markdown::render_untrusted(
                    ("bot-step", i),
                    &blocks,
                    crate::agent::markdown::MdStyle::compact(),
                ))
            })
            .children(images.into_iter().map(|p| {
                let (w, h) =
                    crate::agent::thumb_size(&p, IMAGE_W, IMAGE_H).unwrap_or((IMAGE_W, IMAGE_H));
                img(p)
                    .max_w_full()
                    .w(px(w))
                    .h(px(h))
                    .rounded(ui::rad(6.))
                    .object_fit(ObjectFit::Contain)
            }))
            .children(note.map(small))
            .when(undo, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(6.))
                        .child(small(t!("bots-item-from-message")))
                        .child(
                            div()
                                .id("bot-item-undo")
                                .map(|d| ui::labelled(d, gpui::Role::Button, t!("bots-item-undo")))
                                .map(ui::focusable)
                                .cursor_pointer()
                                .ty(Type::Caption)
                                .text_color(theme::link())
                                .hover(|d| d.underline())
                                .child(t!("bots-item-undo"))
                                // action: none, only the person takes it back.
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.undo_bot_decision(&id, n, window, cx);
                                })),
                        ),
                )
            });
        step_row(mark, last, body.into_any_element())
    }

    /// The bot read the person wrong: the question waits again, and the bot
    /// is told to stop.
    fn undo_bot_decision(
        &mut self,
        bot: &str,
        n: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_bot_items(bot, cx, |its, now| its.undo_decision(n, now));
        let Some(record) = store::find(&store::root(), bot) else {
            return;
        };
        if let Some(told) = self.bot_item(bot, n).map(aside::undone) {
            self.send_to_bot(&record, None, told, window, cx);
        }
    }

    /// What stays in sight under the thread: the question with its options
    /// while it waits, and the box.
    fn render_item_foot(&self, bot: &Bot, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let n = item.number;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(ui::sp(8.))
            .px(ui::sp(12.))
            .pt(ui::sp(8.))
            .pb(ui::sp(12.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .children(item.question.as_ref().map(|q| {
                div()
                    .id("bot-item-ask")
                    .flex()
                    .flex_col()
                    .gap(ui::sp(6.))
                    // A long one scrolls, so the thread keeps its room.
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .gap(ui::sp(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .h(px(20.))
                                    .child(status_mark(ItemStatus::WaitingOnYou)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(q.shown()),
                            ),
                    )
                    .child(self.render_answers(&bot.id, n, q, true, cx))
            }))
            .children(self.render_item_box(bot, n, cx))
            .into_any_element()
    }

    fn render_item_box(&self, bot: &Bot, n: u32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.bot_panel.writing.get(&(bot.id.clone(), n))?;
        let focus = b.input.focus_handle(cx);
        let empty = b.input.read(cx).text().trim().is_empty() && b.images.is_empty();
        let id = || bot.id.clone();
        let (enter, newline, paste, drop, pick, send) = (id(), id(), id(), id(), id(), id());
        let pictures = b.images.iter().enumerate().map(|(i, p)| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let label = t!("composer-attachment-remove", name = name.as_ref());
            let bot = bot.id.clone();
            div()
                .relative()
                .flex_none()
                .size(px(64.))
                .child(
                    img(p.clone())
                        .size_full()
                        .rounded(ui::rad(6.))
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div().absolute().top_0().right_0().child(
                        ui::icon_button(("bot-item-image-remove", i), "cancel01", 10., label)
                            .map(ui::focusable)
                            .bg(theme::dialog())
                            // action: none, takes an image out of this box.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let key = (bot.clone(), n);
                                if let Some(b) = this.bot_panel.writing.get_mut(&key)
                                    && i < b.images.len()
                                {
                                    b.images.remove(i);
                                }
                                cx.notify();
                            })),
                    ),
                )
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(4.))
                .child(
                    div()
                        .id("bot-item-box")
                        .flex()
                        .flex_col()
                        .gap(ui::sp(6.))
                        .px(ui::sp(12.))
                        .py(ui::sp(8.))
                        .rounded(ui::rad(12.))
                        .border_1()
                        .border_color(theme::border_strong())
                        .bg(theme::fill_raised())
                        // Enter sends here, as in a chat; Shift+Enter is a line.
                        .capture_action(cx.listener(move |this, _: &input::Submit, window, cx| {
                            cx.stop_propagation();
                            this.send_item_box(&enter, n, window, cx);
                        }))
                        .capture_action(cx.listener(move |this, _: &input::Paste, _, cx| {
                            if this.paste_in_item_box(&paste, n, cx) {
                                cx.stop_propagation();
                            }
                        }))
                        .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                            let k = &ev.keystroke;
                            if k.key == "enter" && k.modifiers.shift {
                                cx.stop_propagation();
                                let key = (newline.clone(), n);
                                if let Some(b) = this.bot_panel.writing.get(&key) {
                                    b.input.update(cx, |i, cx| i.insert("\n", cx));
                                }
                            }
                        }))
                        .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                            this.add_item_images(&drop, n, paths.paths(), cx);
                        }))
                        // a11y: a click beside the text puts the caret in it.
                        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                            window.focus(&focus, cx)
                        })
                        .when(!b.images.is_empty(), |d| {
                            d.child(div().flex().flex_wrap().gap(ui::sp(6.)).children(pictures))
                        })
                        .child(div().ty(Type::Body).child(b.input.clone()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    ui::icon_button(
                                        "bot-item-attach",
                                        "add01",
                                        14.,
                                        t!("bots-item-add-image"),
                                    )
                                    .map(ui::focusable)
                                    // action: none, the system's file picker.
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| this.pick_item_images(&pick, n, cx),
                                    )),
                                )
                                .child(
                                    ui::icon_button(
                                        "bot-item-send",
                                        "arrow-up02",
                                        14.,
                                        t!("composer-send"),
                                    )
                                    .map(ui::focusable)
                                    .when(empty, |d| d.opacity(0.4))
                                    // action: none, sends what is in this box.
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.send_item_box(&send, n, window, cx)
                                        },
                                    )),
                                ),
                        ),
                )
                .children(
                    b.error
                        .clone()
                        .map(|e| div().ty(Type::Caption).text_color(theme::error()).child(e)),
                )
                .into_any_element(),
        )
    }
}

/// How an item stands, at a glance: green once done, gray when canceled.
pub(super) fn status_mark(status: ItemStatus) -> AnyElement {
    match status {
        ItemStatus::Done => icon("checkmark-circle02", 14.)
            .text_color(theme::success())
            .into_any_element(),
        ItemStatus::Canceled => icon("cancel-circle", 14.)
            .text_color(theme::text_faint())
            .into_any_element(),
        s => div()
            .size(px(8.))
            .rounded_full()
            .bg(status_color(s))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::{Automations, Items};

    fn listed(asks: &[u32], count: u32) -> Listed {
        let mut items = Items::default();
        for i in 1..=count {
            items
                .add(&format!("Item {i}"), None, None, By::Bot, 1)
                .unwrap();
        }
        for n in asks {
            let question = Question {
                text: "Which?".into(),
                ..Question::default()
            };
            let ask = Move {
                question: Some(question),
                ..Move::default()
            };
            items
                .set_status(
                    *n,
                    ItemStatus::WaitingOnYou,
                    ask,
                    By::Bot,
                    10 - u64::from(*n),
                )
                .unwrap();
        }
        Listed {
            bot: Bot::new("pip", "Pip", "", 1),
            items,
            automations: Automations::default(),
            asks: asks.len(),
        }
    }

    #[test]
    fn the_arrows_go_through_the_queue_and_count_the_group() {
        let l = listed(&[1, 2, 3], 4);
        let a = around(&l, 2, 20).unwrap();
        assert_eq!((a.before, a.after), (Some(1), Some(3)));
        assert_eq!((a.at, a.of), (2, 3));
        // Past the questions, what the bot does next.
        let a = around(&l, 4, 20).unwrap();
        assert_eq!((a.before, a.after), (Some(3), None));
        assert_eq!((a.at, a.of), (1, 1));
        assert!(around(&l, 9, 20).is_none());
    }

    #[test]
    fn the_next_question_shows_only_once_this_one_is_answered() {
        let mut l = listed(&[1, 2], 2);
        assert!(next_ask(&l, 1, 20).is_none());
        l.items.answer(1, "That", 15).unwrap();
        assert_eq!(next_ask(&l, 1, 20).map(|i| i.number), Some(2));
        l.items.answer(2, "That", 16).unwrap();
        assert!(next_ask(&l, 1, 20).is_none());
    }

    #[test]
    fn an_image_is_kept_beside_the_bot() {
        let dir = crate::stored::tests::scratch("bot-item-image");
        let path = keep_image(dir.as_path(), b"png", "png").unwrap();
        assert!(path.starts_with(dir.as_path().join("files")));
        assert_eq!(std::fs::read(path).unwrap(), b"png");
    }
}
