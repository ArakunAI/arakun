//! The panel beside a bot's chats: its queue of items, its automations
//! (`bot_automations.rs`) and its chats. Shown in place of the Workspace panel
//! while a bot's folder is on screen, or over the chat from the title bar in a
//! window with no room for both.

use std::cell::Cell;
use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, relative,
};

use super::Shell;
use super::bot_item::{ItemBox, status_mark};
use super::bot_look::avatar;
use super::bots::Listed;
use crate::bots::held::{self, Held};
use crate::bots::item::{By, Choice, Group, Item, LinkKind, Question};
use crate::bots::{Bot, Status as ItemStatus, aside, session, store};
use crate::model::{self, Status};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum BotTab {
    #[default]
    Queue,
    Automations,
    Chats,
}

/// The line under a chat: what it is at, or the last thing it said.
fn last_said(s: &model::Session) -> String {
    match s.attention() {
        Status::Working => t!("bots-chats-working").to_string(),
        Status::NeedsInput => t!("bots-chats-waits").to_string(),
        _ => s.headline.clone().unwrap_or_default().to_string(),
    }
}

/// The mark before a chat: its state, or a quiet dot.
fn chat_dot(s: &model::Session) -> AnyElement {
    match s.attention() {
        Status::Idle => div()
            .size(px(6.))
            .rounded_full()
            .bg(theme::text_faint())
            .into_any_element(),
        status => super::rail::status_dot(status).into_any_element(),
    }
}

/// What is open in a tab in place of its lists, by number.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Opened {
    Item(u32),
    Automation(u32),
}

/// What the bot panel shows: its tab, what is open in it, and the parts the
/// person opened.
#[derive(Default)]
pub(super) struct BotPanel {
    pub tab: BotTab,
    /// With its bot's id: numbers repeat from bot to bot.
    pub open: Option<(String, Opened)>,
    /// Whether Done is unfolded, once the person chose; until then it is
    /// when there is nothing else.
    pub done: Option<bool>,
    pub earlier: bool,
    /// More of the automations' history shows.
    pub all_runs: bool,
    /// The panel's width on a bot's page, once dragged there.
    pub width: Option<f32>,
    /// What is being written on each item, by its bot and number.
    pub writing: HashMap<(String, u32), ItemBox>,
    pub thread_scroll: ScrollHandle,
    /// Whether the window has room for the panel beside the chat.
    pub fits: Cell<bool>,
    /// Without that room it opens over the chat: its bot, and the tab it was
    /// opened on.
    pub over: Option<(String, u64)>,
}

/// The panel's width on a bot's page: its questions and their buttons need
/// more than the Workspace panel does.
pub(super) const BOT_PANEL_W: f32 = 360.;
/// A chat nobody touched for this long is among the earlier ones.
const EARLIER_AFTER: u64 = 7 * 24 * 60 * 60;

/// A part of a tab: its heading and its rows.
pub(super) fn part() -> gpui::Div {
    div().flex().flex_col().gap(ui::sp(2.))
}

/// A part's name and how many it has, with room for a button at the end.
pub(super) fn part_head(label: SharedString, count: usize) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(8.))
        .h(px(ui::BUTTON_H))
        .px(ui::sp(6.))
        .mb(ui::sp(4.))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(8.))
                .ty(Type::Body)
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .when(count > 0, |d| {
                    d.child(
                        div()
                            .text_color(theme::text_faint())
                            .child(count.to_string()),
                    )
                }),
        )
}

/// What a part is for, under its heading.
fn part_about(words: impl Into<SharedString>) -> gpui::Div {
    small_note(words, theme::text_subtle())
        .px(ui::sp(6.))
        .pb(ui::sp(6.))
}

/// How many things wait on the person, on a tab or a button.
fn ask_count(n: usize) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(16.))
        .h(px(16.))
        .px(ui::sp(4.))
        .rounded_full()
        .bg(theme::needs_you())
        .ty(Type::Caption)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::background())
        .child(n.to_string())
}

/// An option this long no longer reads as a button in a row: it gets a line
/// of its own, where it wraps.
const LONG_OPTION: usize = 28;

/// The heading of a part that folds.
fn fold(
    id: &'static str,
    label: SharedString,
    count: usize,
    open: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
        .aria_expanded(open)
        .map(ui::focusable)
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .h(px(ui::BUTTON_H))
        .px(ui::sp(6.))
        .rounded(ui::rad(8.))
        .cursor_pointer()
        .ty(Type::Body)
        .text_color(theme::text_subtle())
        .hover(|d| d.text_color(theme::content()))
        .child(
            icon(
                if open {
                    "arrow-down01"
                } else {
                    "arrow-right01"
                },
                12.,
            )
            .text_color(theme::text_faint()),
        )
        .child(label)
        .child(
            div()
                .flex_1()
                .text_color(theme::text_faint())
                .child(count.to_string()),
        )
}

/// The parts of a tab, a line between each two.
pub(super) fn divided(parts: Vec<AnyElement>) -> AnyElement {
    let mut col = div().flex().flex_col().pt(ui::sp(4.));
    for (i, part) in parts.into_iter().enumerate() {
        col = col
            .when(i > 0, |d| {
                d.child(
                    div()
                        .flex_none()
                        .h(px(1.))
                        .my(ui::sp(16.))
                        .bg(theme::border_subtle()),
                )
            })
            .child(part);
    }
    col.into_any_element()
}

/// A row of the panel: a mark, a title with its time, and a line under it.
pub(super) fn panel_row(
    id: impl Into<gpui::ElementId>,
    lead: AnyElement,
    title: SharedString,
    when: Option<SharedString>,
    line: Option<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let says: Vec<&str> = [title.as_ref()]
        .into_iter()
        .chain(line.as_deref())
        .chain(when.as_deref())
        .collect();
    let says = says.join(", ");
    div()
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, says))
        .map(ui::focusable)
        .flex()
        .gap(ui::sp(8.))
        .px(ui::sp(6.))
        .py(ui::sp(6.))
        .rounded(ui::rad(8.))
        .cursor_pointer()
        .hover(|d| d.bg(theme::fill_hover()))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(14.))
                .h(px(20.))
                .child(lead),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .ty(Type::Body)
                                .child(title),
                        )
                        .children(when.map(|w| small_note(w, theme::text_faint()).flex_none())),
                )
                .children(line.map(|l| small_note(l, theme::text_subtle()).truncate())),
        )
}

pub(super) fn small_note(words: impl Into<SharedString>, color: gpui::Hsla) -> gpui::Div {
    div()
        .ty(Type::Caption)
        .text_color(color)
        .child(words.into())
}

/// A box that calls for the person: `words` beside a dot of `color`.
pub(super) fn ask_box(color: gpui::Hsla, words: gpui::Div) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .gap(ui::sp(8.))
        .p(ui::sp(12.))
        .mb(ui::sp(6.))
        .rounded(ui::rad(12.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::fill_raised())
        .child(
            div()
                .flex_none()
                .mt(ui::sp(6.))
                .size(px(8.))
                .rounded_full()
                .bg(color),
        )
        .child(words.flex().flex_col().flex_1().min_w_0().gap(ui::sp(4.)))
        .into_any_element()
}

/// The queue of a bot with nothing to say yet: what it listens to.
fn render_nothing_yet(listed: &Listed) -> AnyElement {
    let bot = &listed.bot;
    let on = listed.automations.list.iter().filter(|a| a.enabled).count();
    let body = if on == 0 || !bot.active {
        t!("bots-queue-empty-body", bot = bot.name.as_str())
    } else {
        t!(
            "bots-queue-empty-listens",
            bot = bot.name.as_str(),
            count = on
        )
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(ui::sp(8.))
        .pt(ui::sp(32.))
        .px(ui::sp(16.))
        .child(avatar(&bot.picture, 48.))
        .child(
            div()
                .ty(Type::Body)
                .font_weight(FontWeight::SEMIBOLD)
                .child(t!("bots-queue-none")),
        )
        .child(small_note(body, theme::text_subtle()).text_center())
        .into_any_element()
}

/// The line under an item's title: how it ended, its question, what it waits
/// on, or its description.
fn item_line(item: &Item) -> Option<String> {
    let ended = item.note.clone().filter(|_| item.status.is_closed());
    if ended.is_some() {
        return ended;
    }
    item.question
        .as_ref()
        .map(crate::bots::item::Question::shown)
        .or_else(|| item.wait.as_ref().map(|w| w.reason.clone()))
        .or_else(|| {
            item.description
                .as_deref()
                .and_then(|d| d.lines().next())
                .map(str::to_string)
        })
        .filter(|s| !s.trim().is_empty())
}

/// The name over a part of what is open.
pub(super) fn section(label: SharedString) -> gpui::Div {
    div()
        .mt(ui::sp(16.))
        .mb(ui::sp(4.))
        .ty(Type::Caption)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_subtle())
        .child(label)
}

pub(super) fn text(s: impl Into<SharedString>) -> gpui::Div {
    div()
        .ty(Type::Body)
        .text_color(theme::text_muted())
        .child(s.into())
}

pub(super) fn status_color(status: ItemStatus) -> gpui::Hsla {
    match status {
        ItemStatus::WaitingOnYou => theme::needs_you(),
        ItemStatus::Working => theme::working(),
        ItemStatus::Done => theme::success().into(),
        _ => theme::text_faint(),
    }
}

/// Where a pull request a bot linked is: its address, or `owner/repo#n`.
pub(super) fn pull_url(target: &str) -> Option<String> {
    if target.starts_with("https://") {
        return Some(target.to_string());
    }
    let (repo, n) = target.split_once('#')?;
    let n: u64 = n.parse().ok()?;
    crate::bots::event::is_repo(repo).then(|| format!("https://github.com/{repo}/pull/{n}"))
}

/// The arguments of a call of a service's tool, by name, and whole: a yes is
/// to all of it. One too long to show is never held.
fn arguments(args: &serde_json::Value) -> Vec<(String, String)> {
    let said = |v: &serde_json::Value| v.as_str().map_or_else(|| v.to_string(), String::from);
    match args.as_object() {
        Some(args) => args.iter().map(|(k, v)| (k.clone(), said(v))).collect(),
        None => vec![(String::new(), said(args))],
    }
}

/// A call of a service's tool: each argument under its name, so a text can't
/// pass for another one, and whether it may delete something.
fn render_call(args: &serde_json::Value, deletes: bool) -> AnyElement {
    let mut card = div()
        .id("bot-held")
        .flex()
        .flex_col()
        .gap(ui::sp(6.))
        .mt(ui::sp(6.))
        .p(ui::sp(8.))
        .max_h(px(240.))
        .overflow_y_scroll()
        .rounded(ui::rad(8.))
        .bg(theme::fill_hover())
        .when(deletes, |d| {
            d.child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::error())
                    .child(t!("bots-held-deletes")),
            )
        });
    for (name, said) in arguments(args) {
        card = card.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(name),
                )
                .child(div().ty(Type::Body).child(said)),
        );
    }
    card.into_any_element()
}

/// What Arakun holds, exactly: the command, and the commits or the words.
pub(super) fn render_held(held: &Held) -> Option<AnyElement> {
    if let (held::Todo::Tool { args, .. }, held::What::Tool { deletes, .. }) =
        (&held.todo, &held.what)
    {
        let nothing = args.as_object().is_none_or(serde_json::Map::is_empty);
        return (*deletes || !nothing).then(|| render_call(args, *deletes));
    }
    let parts: Vec<String> = [Some(held.detail.clone()), held.command()]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .collect();
    (!parts.is_empty()).then(|| {
        div()
            .id("bot-held")
            .mt(ui::sp(6.))
            .p(ui::sp(8.))
            .max_h(px(240.))
            .overflow_y_scroll()
            .rounded(ui::rad(8.))
            .bg(theme::fill_hover())
            .ty(Type::Caption)
            .font_family(theme::FONT_MONO)
            .text_color(theme::text_muted())
            .child(parts.join("\n\n"))
            .into_any_element()
    })
}

impl Shell {
    /// The bot whose folder is on screen.
    pub(super) fn bot_on_screen(&self) -> Option<&Listed> {
        if !self.has_projects() {
            return None;
        }
        let dir = &self.env().path;
        let root = store::root();
        self.bots
            .iter()
            .find(|l| &store::dir(&root, &l.bot.id) == dir)
    }

    /// The bot panel, while a bot's folder is on screen.
    pub(super) fn render_bot_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let listed = self.bot_on_screen()?;
        let header = self.render_bot_header(&listed.bot, cx);
        Some(
            self.side_card()
                .id("bot-panel")
                .map(ui::stop_window_move)
                .flex()
                .flex_col()
                .flex_none()
                .w(px(self.panel_width()))
                .h_full()
                .child(header)
                .child(self.render_bot_tabs(listed, cx))
                .child(self.render_bot_tab(listed, cx))
                .into_any_element(),
        )
    }

    fn render_bot_header(&self, bot: &Bot, cx: &mut Context<Self>) -> gpui::Div {
        let identity = bot.identity.lines().next().unwrap_or_default().to_string();
        let group = self.render_group_of(bot, cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::BAR_H))
            .px(ui::icon_inset())
            .child(avatar(&bot.picture, 28.))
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
                            .child(bot.name.clone()),
                    )
                    .when(group.is_none() && !identity.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(identity),
                        )
                    })
                    .children(group),
            )
            .child({
                let id = bot.id.clone();
                ui::icon_button("bot-settings", "settings01", 14., t!("bots-settings"))
                    .map(ui::focusable)
                    // action: none, the same as `arakun bot set`.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_bot_settings(&id, window, cx);
                    }))
            })
    }

    /// What the tab in front shows: what is open in it, or its lists.
    fn render_bot_tab(&self, listed: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let bot = &listed.bot;
        let open = self
            .bot_panel
            .open
            .as_ref()
            .filter(|(id, _)| *id == bot.id)
            .map(|(_, open)| *open);
        let mut item = None;
        let body = match (self.bot_panel.tab, open) {
            // It scrolls inside, between its head and its box.
            (BotTab::Queue, Some(Opened::Item(n))) => {
                item = listed
                    .items
                    .get(n)
                    .map(|i| self.render_open_item(listed, i, cx));
                None
            }
            (BotTab::Automations, Some(Opened::Automation(n))) => listed
                .automations
                .get(n)
                .map(|a| self.render_bot_automation(listed, a, cx)),
            _ => None,
        };
        item.unwrap_or_else(|| {
            let list = body.unwrap_or_else(|| match self.bot_panel.tab {
                BotTab::Queue => self.render_bot_queue(listed, cx),
                BotTab::Automations => self.render_bot_automations(listed, cx),
                BotTab::Chats => self.render_bot_chats(bot, cx),
            });
            div()
                .id("bot-panel-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(ui::sp(8.))
                .pb(ui::sp(12.))
                .child(list)
                .into_any_element()
        })
    }

    /// Shows the bot panel: beside the chat, or over it in a window with no
    /// room for both.
    pub(super) fn show_bot_panel(&mut self, cx: &mut Context<Self>) {
        if self.panel_shown() {
            return;
        }
        if self.bot_panel.fits.get() {
            self.toggle_panel(cx);
        } else {
            let bot = self.bot_on_screen().map(|l| l.bot.id.clone());
            self.bot_panel.over = bot.zip(self.strip.active().map(|t| t.id));
        }
        cx.notify();
    }

    /// Closes the panel over the chat. False when it isn't open.
    pub(super) fn close_bot_over(&mut self) -> bool {
        self.bot_panel.over.take().is_some()
    }

    /// The panel over the chat goes once there is room beside it, or another
    /// tab is in front.
    pub(super) fn settle_bot_over(&mut self) {
        let Some((bot, tab)) = &self.bot_panel.over else {
            return;
        };
        let stays = !self.panel_shown()
            && self.strip.active().is_some_and(|t| t.id == *tab)
            && self.bot_on_screen().is_some_and(|l| l.bot.id == *bot);
        if !stays {
            self.bot_panel.over = None;
        }
    }

    /// The bot panel over the chat, held to its right edge.
    pub(super) fn render_bot_over(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.bot_panel.over.as_ref()?;
        let listed = self.bot_on_screen()?;
        let dim = div()
            .id("bot-over-dim")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(gpui::black().opacity(0.45))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_bot_over();
                    cx.notify();
                }),
            )
            .map(|d| ui::motion::fade_in(d, "bot-over-dim-in", ui::motion::BASE));
        let panel = ui::labelled(
            div().id("bot-over"),
            gpui::Role::Dialog,
            listed.bot.name.clone(),
        )
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(BOT_PANEL_W))
        .max_w(relative(0.92))
        .flex()
        .flex_col()
        .pt(ui::sp(4.))
        .bg(theme::sidebar())
        .border_l_1()
        .border_color(theme::border())
        .shadow_lg()
        .occlude()
        .child(self.render_bot_tabs(listed, cx))
        .child(self.render_bot_tab(listed, cx))
        .map(|d| ui::motion::enter_from_right(d, "bot-over-in", 24., ui::motion::BASE));
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .overflow_hidden()
                .child(dim)
                .child(panel)
                .into_any_element(),
        )
    }

    /// The title bar's way to the bot's panel while the window hides it, with
    /// how many of its tasks wait on the person.
    pub(super) fn render_bot_tasks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.panel_shown() {
            return None;
        }
        let asks = self.bot_on_screen()?.asks;
        let open = self.bot_panel.over.is_some();
        let label = t!("bots-tab-queue");
        let says = match asks {
            0 => label.clone(),
            n => t!("bots-tab-asks", tab = label.as_ref(), count = n),
        };
        Some(
            ui::button("title-bot-tasks", label, ButtonKind::Outline, true)
                .aria_label(says)
                .aria_expanded(open)
                .mr(ui::sp(8.))
                .when(open, |d| d.bg(theme::fill_selected()))
                .when(asks > 0, |d| d.child(ask_count(asks)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // action: none, shows and hides this window's panel.
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.close_bot_over() {
                        this.bot_panel.tab = BotTab::Queue;
                        this.show_bot_panel(cx);
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    fn render_bot_tabs(&self, listed: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let failed = listed.automations.unseen_failure().is_some();
        let tab = |id: &'static str, which: BotTab, label: SharedString, cx: &mut Context<Self>| {
            let active = self.bot_panel.tab == which;
            let asks = if which == BotTab::Queue {
                listed.asks
            } else {
                0
            };
            let failed = failed && which == BotTab::Automations;
            let says = match (asks, failed) {
                (0, false) => label.clone(),
                (0, true) => t!("bots-tab-failed", tab = label.as_ref()),
                (n, _) => t!("bots-tab-asks", tab = label.as_ref(), count = n),
            };
            div()
                .id(id)
                .map(|d| ui::labelled(d, gpui::Role::Tab, says))
                .aria_selected(active)
                .map(ui::focusable)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .gap(ui::sp(6.))
                .h_full()
                .rounded(ui::nested(ui::RADIUS, 2.))
                .ty(Type::Label)
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(theme::fill_selected()).text_color(theme::content())
                })
                .when(!active, |d| {
                    d.text_color(theme::text_subtle())
                        .hover(|s| s.bg(theme::fill_hover()).text_color(theme::content()))
                })
                .child(div().truncate().child(label))
                .when(asks > 0, |d| d.child(ask_count(asks)))
                .when(failed, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .size(px(6.))
                            .rounded_full()
                            .bg(theme::error()),
                    )
                })
                // action: none, switches this panel's tab.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.bot_panel.tab = which;
                    this.bot_panel.open = None;
                    this.see_bot_failures(cx);
                    cx.notify();
                }))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(40.))
            .px(ui::sp(8.))
            .child(
                div()
                    .id("bot-panel-tabs")
                    .role(gpui::Role::TabList)
                    .flex()
                    .flex_1()
                    .items_center()
                    .h(px(28.))
                    .p(ui::sp(2.))
                    .gap(ui::sp(2.))
                    .rounded(ui::rad(8.))
                    .bg(theme::fill_hover())
                    .child(tab(
                        "bot-tab-queue",
                        BotTab::Queue,
                        t!("bots-tab-queue"),
                        cx,
                    ))
                    .child(tab(
                        "bot-tab-automations",
                        BotTab::Automations,
                        t!("bots-auto-title"),
                        cx,
                    ))
                    .child(tab(
                        "bot-tab-chats",
                        BotTab::Chats,
                        t!("bots-tab-chats"),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// The person is looking at the bot's automations: what failed is seen.
    pub(super) fn see_bot_failures(&mut self, cx: &mut Context<Self>) {
        if self.bot_panel.tab != BotTab::Automations {
            return;
        }
        let Some(id) = self
            .bot_on_screen()
            .filter(|l| l.automations.unseen_failure().is_some())
            .map(|l| l.bot.id.clone())
        else {
            return;
        };
        super::bot_runs::edit(&id, |all| {
            all.looked = model::unix_now();
            (true, ())
        });
        self.bots_changed(cx);
    }

    /// The queue in three levels: what needs the person in boxes with its
    /// answers, what the bot does in rows, and what is done folded.
    fn render_bot_queue(&self, listed: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let bot = &listed.bot;
        let now = model::unix_now();
        let groups = listed.items.grouped(now, bot.stale_after);
        let team = self.render_group_part(bot, cx);
        if groups.is_empty() {
            return team.unwrap_or_else(|| render_nothing_yet(listed));
        }
        let of = |wanted: &[Group]| -> Vec<&Item> {
            groups
                .iter()
                .filter(|(g, _)| wanted.contains(g))
                .flat_map(|(_, items)| items.iter().copied())
                .collect()
        };
        let mut parts: Vec<AnyElement> = Vec::new();
        let asks = of(&[Group::WaitingOnYou]);
        if !asks.is_empty() {
            let mut part = part().child(part_head(t!("bots-group-needs-you"), asks.len()));
            for item in asks {
                part = part.child(self.render_bot_ask(bot, item, cx));
            }
            parts.push(part.into_any_element());
        } else if groups.iter().all(|(g, _)| *g == Group::Closed) {
            parts.push(
                part()
                    .child(part_head(t!("bots-queue-empty-title"), 0))
                    .into_any_element(),
            );
        }
        parts.extend(team);
        for (label, items) in [
            (t!("bots-group-working-on"), of(&[Group::InProgress])),
            (
                t!("bots-group-up-next"),
                of(&[Group::Planned, Group::Snoozed, Group::Stale]),
            ),
        ] {
            if items.is_empty() {
                continue;
            }
            let mut part = part().child(part_head(label, items.len()));
            for item in items {
                part = part.child(self.render_bot_item_row(bot, item, now, cx));
            }
            parts.push(part.into_any_element());
        }
        let done = of(&[Group::Closed]);
        if let Some(last) = done.first() {
            let alone = groups.iter().all(|(g, _)| *g == Group::Closed);
            let open = self.bot_panel.done.unwrap_or(alone);
            let age = model::age(last.touched);
            let when = t!("bots-group-last", age = age.as_ref());
            let mut part = part().child(
                fold("bot-queue-done", t!("bots-group-done"), done.len(), open)
                    .child(small_note(when, theme::text_faint()).flex_none())
                    // action: none, folds a part of this panel.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.bot_panel.done = Some(!open);
                        cx.notify();
                    })),
            );
            for item in done.into_iter().filter(|_| open) {
                part = part.child(self.render_bot_item_row(bot, item, now, cx));
            }
            parts.push(part.into_any_element());
        }
        divided(parts)
    }

    /// An item that waits on the person: its question, what it is about, and
    /// the answers.
    fn render_bot_ask(&self, bot: &Bot, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let n = item.number;
        let line = item_line(item).filter(|l| *l != item.title);
        let open_in = bot.id.clone();
        let words = div()
            .child(
                div()
                    .id(SharedString::from(format!("bot-item-{n}")))
                    .map(|d| ui::labelled(d, gpui::Role::Button, item.title.clone()))
                    .map(ui::focusable)
                    .cursor_pointer()
                    .ty(Type::Body)
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_clamp(3)
                    .hover(|d| d.text_color(theme::text_muted()))
                    .child(item.title.clone())
                    // action: none, opens the item in this panel.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_bot_item(&open_in, n, false, window, cx);
                    })),
            )
            .children(line.map(|l| {
                small_note(l, theme::text_subtle())
                    .line_clamp(8)
                    .text_ellipsis()
            }))
            .children(
                item.question
                    .as_ref()
                    .and_then(|q| q.held.as_ref())
                    .filter(|h| matches!(h.what, held::What::Tool { deletes: true, .. }))
                    .map(|_| small_note(t!("bots-held-deletes"), theme::error().into())),
            )
            // The commits to push, or the words to post.
            .children(
                item.question
                    .as_ref()
                    .and_then(|q| q.held.as_ref())
                    .filter(|h| !h.detail.is_empty())
                    .map(|h| {
                        small_note(h.detail.clone(), theme::text_muted())
                            .line_clamp(8)
                            .text_ellipsis()
                    }),
            )
            .children(self.render_item_links(item, cx))
            .children(
                item.question
                    .as_ref()
                    .map(|q| self.render_answers(&bot.id, n, q, false, cx)),
            )
            .children(self.render_item_answer(bot, item, cx));
        ask_box(theme::needs_you(), words)
    }

    fn render_bot_item_row(
        &self,
        bot: &Bot,
        item: &Item,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = item.number;
        let line = if item.is_snoozed(now) {
            item.snoozed_until
                .map(|at| t!("bots-item-snoozed", when = crate::schedule::when(at, now)))
        } else {
            item_line(item)
                .filter(|l| *l != item.title)
                .map(SharedString::from)
        };
        let open_in = bot.id.clone();
        let lead = match item.status {
            ItemStatus::Working => super::rail::status_dot(Status::Working).into_any_element(),
            s if s.is_closed() => status_mark(s),
            _ => div()
                .size(px(8.))
                .rounded_full()
                .border_1()
                .border_color(theme::text_faint())
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .rounded(ui::rad(8.))
            .hover(|d| d.bg(theme::fill_hover()))
            .child(
                panel_row(
                    SharedString::from(format!("bot-item-{n}")),
                    lead,
                    item.title.clone().into(),
                    Some(model::age(item.touched)),
                    line,
                )
                // action: none, opens the item in this panel.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_bot_item(&open_in, n, false, window, cx);
                }))
                .when(item.unseen, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .mt(ui::sp(6.))
                            .size(px(8.))
                            .rounded_full()
                            .bg(theme::content()),
                    )
                }),
            )
            .when(!item.status.is_closed(), |d| {
                // Under the title, past the row's lead.
                let under = |l| div().ml(ui::sp(4.)).pl(ui::sp(24.)).pb(ui::sp(6.)).child(l);
                d.children(self.render_item_answer(bot, item, cx).map(under))
                    .children(self.render_item_links(item, cx).map(under))
            })
            .into_any_element()
    }

    /// What an item is about, to open: its pull requests and the sessions
    /// that work on it. Apart from the answers, which go to the bot.
    fn render_item_links(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let link = |i: usize, label: SharedString| {
            div()
                .id(SharedString::from(format!(
                    "bot-row-link-{}-{i}",
                    item.number
                )))
                .map(|d| ui::labelled(d, gpui::Role::Link, label.clone()))
                .map(ui::focusable)
                .cursor_pointer()
                .rounded(ui::rad(ui::RADIUS_SM))
                .ty(Type::Caption)
                .text_color(theme::link())
                .hover(|d| d.underline())
                .child(label)
        };
        let mut row = div().flex().flex_wrap().gap(ui::sp(12.));
        let mut any = false;
        for (i, l) in item.links.iter().enumerate() {
            let el = match l.kind {
                LinkKind::PullRequest => {
                    let Some(url) = pull_url(&l.target) else {
                        continue;
                    };
                    link(i, t!("bots-link-pull"))
                        // action: none, a link, opened as chat text opens one.
                        .on_click(move |_, window, cx| {
                            crate::agent::markdown::open_link(&url, window, cx);
                        })
                }
                LinkKind::Session => {
                    let Some(act) = self.open_session_act(&l.target) else {
                        continue;
                    };
                    link(i, t!("bots-link-session")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let _ = this.run_action(
                                act.clone(),
                                crate::actions::Caller::Person,
                                None,
                                window,
                                cx,
                            );
                        },
                    ))
                }
                _ => continue,
            };
            any = true;
            row = row.child(el);
        }
        any.then(|| row.into_any_element())
    }

    /// The action that opens session `id`, while there is one.
    pub(super) fn open_session_act(&self, id: &str) -> Option<crate::actions::Act> {
        let env = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .find(|e| e.session_index(id).is_some())?;
        // The bot's own chat is beside this panel, and has no changes to see.
        if session::in_bots_folder(&store::root(), &env.path) {
            return None;
        }
        Some(crate::actions::Act::OpenSession {
            env: env.path.clone(),
            id: id.to_string().into(),
        })
    }

    /// An asking item's options as buttons, and Answer… for anything else.
    /// For what Arakun holds, a yes that does it and a no. With the item
    /// `open`, each says what it does, and its box is there for the rest.
    pub(super) fn render_answers(
        &self,
        bot: &str,
        n: u32,
        question: &Question,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = div().flex().flex_wrap().gap(ui::sp(6.)).pt(ui::sp(4.));
        if let Some(held) = &question.held {
            for (id, label, kind, yes) in [
                ("yes", held.yes(), ButtonKind::Primary, true),
                (
                    "no",
                    t!("bots-held-no").to_string(),
                    ButtonKind::Ghost,
                    false,
                ),
            ] {
                let bot = bot.to_string();
                let shown = held.clone();
                row = row.child(
                    ui::button(
                        SharedString::from(format!("bot-held-{n}-{id}")),
                        label,
                        kind,
                        true,
                    )
                    // action: none, only the person says yes to it, here.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settle_bot_item(&bot, n, &shown, yes, window, cx);
                    })),
                );
            }
        }
        let long = question
            .options
            .iter()
            .any(|o| o.label.chars().count() > LONG_OPTION);
        for (i, option) in question.options.iter().enumerate() {
            let id = SharedString::from(format!("bot-answer-{n}-{i}"));
            let button = if open {
                super::bot_item::choice(id, option)
            } else if long {
                let label = option.label.clone();
                super::bot_item::choice(
                    id,
                    &Choice {
                        label,
                        does: None,
                        new: option.new,
                    },
                )
            } else {
                ui::button(id, option.label.clone(), ButtonKind::Outline, true)
            };
            let (bot, option) = (bot.to_string(), option.label.clone());
            row = row.child(
                button
                    // a11y: either kind of button brings its role and name.
                    // action: none, the same as `arakun bot item answer`.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.answer_bot_item(&bot, n, &option, window, cx);
                    })),
            );
        }
        if open {
            return row.into_any_element();
        }
        let bot = bot.to_string();
        row.child(
            ui::button(
                SharedString::from(format!("bot-answer-{n}-own")),
                t!("bots-answer-own"),
                ButtonKind::Ghost,
                true,
            )
            // action: none, opens the item with the caret in its box.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_bot_item(&bot, n, true, window, cx);
            })),
        )
        .into_any_element()
    }

    /// The way back from what is open to its tab's list.
    pub(super) fn render_bot_back(
        &self,
        number: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let back = match self.bot_panel.tab {
            BotTab::Automations => t!("bots-auto-title"),
            _ => t!("bots-tab-queue"),
        };
        div()
            .id("bot-item-back")
            .map(|d| ui::labelled(d, gpui::Role::Button, back.clone()))
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(ui::sp(4.))
            .h(px(28.))
            .cursor_pointer()
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .hover(|d| d.text_color(theme::content()))
            .child(icon("arrow-left01", 12.).text_color(theme::text_subtle()))
            .child(back)
            .child(div().flex_1())
            .children(number)
            // action: none, back to this panel's list.
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some((bot, Opened::Item(n))) = this.bot_panel.open.take() {
                    // It may have ended while the person read it.
                    this.see_bot_item(&bot, n, cx);
                }
                cx.notify();
            }))
    }

    /// The Home Chat, the sessions the bot started in the person's projects,
    /// its other chats, and folded, the ones that are over.
    fn render_bot_chats(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let dir = store::dir(&store::root(), &bot.id);
        let now = model::unix_now();
        let home = bot.home_chat.as_deref();
        let mut own: Vec<&model::Session> = self
            .find_env(&dir)
            .map(|e| e.sessions.iter().collect())
            .unwrap_or_default();
        own.sort_by_key(|s| std::cmp::Reverse(s.updated));
        let (home, rest): (Vec<_>, Vec<_>) =
            own.into_iter().partition(|s| home == Some(s.id.as_ref()));
        let replaced = |s: &model::Session| bot.past_home_chats.iter().any(|p| *p == *s.id);
        let (earlier, other): (Vec<_>, Vec<_>) = rest.into_iter().partition(|s| {
            replaced(s) || s.settled || now.saturating_sub(s.updated) > EARLIER_AFTER
        });
        let mut parts: Vec<AnyElement> = Vec::new();

        let mut first = part()
            .child(part_head(t!("bots-home-chat"), 0).mb_0())
            .child(part_about(t!("bots-chats-home-about")));
        for s in &home {
            let title = match s.title.as_ref() {
                "" => t!("bots-home-chat"),
                _ => s.title.clone(),
            };
            let face = avatar(&bot.picture, 16.).into_any_element();
            first = first.child(self.render_bot_chat(&dir, s, face, title, last_said(s), cx));
        }
        if home.is_empty() {
            first = first
                .child(small_note(t!("bots-chats-empty"), theme::text_subtle()).px(ui::sp(6.)));
        }
        parts.push(first.into_any_element());

        let mut workers: Vec<(&model::Project, &model::Environment, &model::Session)> = self
            .projects
            .iter()
            .flat_map(|p| p.environments.iter().map(move |e| (p, e)))
            .flat_map(|(p, e)| e.sessions.iter().map(move |s| (p, e, s)))
            .filter(|(_, _, s)| !s.settled && s.bot.as_deref() == Some(bot.id.as_str()))
            .collect();
        workers.sort_by_key(|(_, _, s)| std::cmp::Reverse(s.updated));
        if !workers.is_empty() {
            let mut part = part().child(part_head(t!("bots-chats-workers"), workers.len()));
            for (p, e, s) in workers {
                let mut about = vec![p.name.to_string()];
                if !e.branch.is_empty() {
                    about.push(e.branch.to_string());
                }
                if s.attention() == Status::NeedsInput {
                    about.push(t!("bots-chats-waits").to_string());
                }
                let about = about.join(" · ");
                part = part.child(self.render_bot_chat(
                    &e.path,
                    s,
                    chat_dot(s),
                    s.title.clone(),
                    about,
                    cx,
                ));
            }
            parts.push(part.into_any_element());
        }

        let new = ui::button_with(
            "bot-new-chat",
            Some("add01"),
            t!("bots-new-chat"),
            ButtonKind::Outline,
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            let _ = this.run_action(
                crate::actions::Act::NewSession,
                crate::actions::Caller::Person,
                None,
                window,
                cx,
            );
        }));
        let mut part_other = part()
            .child(
                part_head(t!("bots-chats-other"), other.len())
                    .mb_0()
                    .child(new),
            )
            .child(part_about(t!(
                "bots-chats-other-about",
                bot = bot.name.as_str()
            )));
        for s in other {
            part_other = part_other.child(self.render_bot_chat(
                &dir,
                s,
                chat_dot(s),
                s.title.clone(),
                last_said(s),
                cx,
            ));
        }
        parts.push(part_other.into_any_element());

        if !earlier.is_empty() {
            let open = self.bot_panel.earlier;
            let mut part = part().child(
                fold(
                    "bot-chats-earlier",
                    t!("bots-chats-earlier"),
                    earlier.len(),
                    open,
                )
                // action: none, folds a part of this panel.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.bot_panel.earlier = !this.bot_panel.earlier;
                    cx.notify();
                })),
            );
            if open {
                part = part.child(part_about(if earlier.iter().all(|s| replaced(s)) {
                    t!("bots-chats-earlier-about")
                } else {
                    t!("bots-chats-earlier-about-old")
                }));
            }
            for s in earlier.into_iter().filter(|_| open) {
                part = part.child(self.render_bot_chat(
                    &dir,
                    s,
                    chat_dot(s),
                    s.title.clone(),
                    last_said(s),
                    cx,
                ));
            }
            parts.push(part.into_any_element());
        }
        divided(parts)
    }

    /// One session of the bot, which a click opens.
    fn render_bot_chat(
        &self,
        env: &std::path::Path,
        s: &model::Session,
        lead: AnyElement,
        title: SharedString,
        about: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let act = crate::actions::Act::OpenSession {
            env: env.to_path_buf(),
            id: s.id.clone(),
        };
        let selected = self.active_session_id().as_ref() == Some(&s.id);
        panel_row(
            SharedString::from(format!("bot-chat-{}", s.id)),
            lead,
            title,
            Some(model::age(s.updated)),
            (!about.is_empty()).then(|| about.into()),
        )
        .aria_selected(selected)
        .when(selected, |d| d.bg(theme::fill_selected()))
        .on_click(cx.listener(move |this, _, window, cx| {
            let _ = this.run_action(
                act.clone(),
                crate::actions::Caller::Person,
                None,
                window,
                cx,
            );
        }))
        .into_any_element()
    }

    /// Changes the bot's items on disk and shows the change at once.
    pub(super) fn edit_bot_items(
        &mut self,
        bot: &str,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut crate::bots::item::Items, u64) -> Result<(), crate::bots::item::Error>,
    ) {
        let now = model::unix_now();
        let done = store::items(&store::root(), bot).edit(|its| match f(its, now) {
            Ok(()) => (true, Ok(())),
            Err(e) => (false, Err(e)),
        });
        match done {
            Ok(Ok(())) => {
                if let Some(l) = self.bots.iter_mut().find(|l| l.bot.id == bot) {
                    l.items = store::items(&store::root(), bot).load();
                    l.asks = l.count_asks();
                }
            }
            Ok(Err(e)) => eprintln!("arakun: bot {bot}: {e}"),
            Err(e) => eprintln!("arakun: could not save bot {bot}'s items: {e}"),
        }
        cx.notify();
    }

    pub(super) fn bot_item(&self, bot: &str, n: u32) -> Option<&Item> {
        let listed = self.bots.iter().find(|l| l.bot.id == bot)?;
        listed.items.get(n)
    }

    /// The title of item `n`, for what the bot is told about it.
    fn item_title(&self, bot: &str, n: u32) -> String {
        let item = self.bot_item(bot, n);
        item.map(|i| i.title.clone()).unwrap_or_default()
    }

    /// The person picked an answer in the queue: it is saved on the item and
    /// sent to the Home Chat, so the bot goes on.
    fn answer_bot_item(
        &mut self,
        bot: &str,
        n: u32,
        answer: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = self
            .bots
            .iter()
            .find(|l| l.bot.id == bot)
            .and_then(|l| l.items.get(n))
            .and_then(|i| i.question.as_ref())
            .map(Question::shown)
            .unwrap_or_default();
        self.edit_bot_items(bot, cx, |its, now| its.answer(n, answer, now));
        self.show_item_start(bot, n);
        let Some(record) = store::find(&store::root(), bot) else {
            return;
        };
        let told = session::answer_prompt(n, &question, answer);
        let prompt = aside::decision(n, &self.item_title(bot, n), answer, &told);
        self.send_to_bot(&record, None, prompt, window, cx);
        cx.notify();
    }

    /// The person wrote on item `n`: it stays there, with its question if it
    /// asks one, and the bot is told in the background.
    pub(super) fn message_bot_item(
        &mut self,
        bot: &str,
        n: u32,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim();
        let Some(record) = store::find(&store::root(), bot).filter(|_| !text.is_empty()) else {
            return;
        };
        self.edit_bot_items(bot, cx, |its, now| its.comment(n, text, By::Person, now));
        let Some(told) = self.bot_item(bot, n).map(|i| aside::message(i, text)) else {
            return;
        };
        self.send_to_bot(&record, None, told, window, cx);
        cx.notify();
    }

    /// The person said yes or no to what Arakun holds in item `n`. `shown` is
    /// what they read: when the bot tried something else meanwhile, that one
    /// asks again instead. A yes does it in the background, and either way the
    /// Home Chat is told without coming to the front.
    fn settle_bot_item(
        &mut self,
        bot: &str,
        n: u32,
        shown: &Held,
        yes: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = if yes {
            shown.yes()
        } else {
            t!("bots-held-no").to_string()
        };
        let mut settled = None;
        self.edit_bot_items(bot, cx, |its, now| {
            let there = its.get(n).and_then(|i| i.question.as_ref());
            if there.and_then(|q| q.held.as_deref()) != Some(shown) {
                return Err(crate::bots::item::Error::NothingToAnswer(n));
            }
            settled = Some(its.settle(n, &answer, now)?);
            Ok(())
        });
        let Some(held) = settled else {
            self.bots_changed(cx);
            return;
        };
        self.show_item_start(bot, n);
        let title = self.item_title(bot, n);
        let bot = bot.to_string();
        if !yes {
            self.group_heard(&held, false, cx);
            let ended = self.end_bot_ask(&bot, n, ItemStatus::Canceled, cx);
            let prompt = held::settled_prompt(n, &held, None, ended);
            let prompt = aside::decision(n, &title, &answer, &prompt);
            return self.tell_settled(&bot, &prompt, window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let (held, done) = cx
                .background_spawn(async move {
                    let done = held.run();
                    (held, done)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let said = match &done {
                    Ok(_) => t!("bots-held-did"),
                    Err(why) => t!("bots-held-failed", why = why.as_str()),
                };
                this.edit_bot_items(&bot, cx, |its, now| its.comment(n, &said, By::Arakun, now));
                if done.is_ok() {
                    this.group_heard(&held, true, cx);
                }
                let ended = done.is_ok() && this.end_bot_ask(&bot, n, ItemStatus::Done, cx);
                let prompt = held::settled_prompt(n, &held, Some(&done), ended);
                let prompt = aside::decision(n, &title, &answer, &prompt);
                this.tell_settled(&bot, &prompt, window, cx);
            });
        })
        .detach();
    }

    fn end_bot_ask(&mut self, bot: &str, n: u32, to: ItemStatus, cx: &mut Context<Self>) -> bool {
        let mut ended = false;
        self.edit_bot_items(bot, cx, |its, now| {
            ended = its.end_ask(n, to, now);
            Ok(())
        });
        ended
    }

    fn tell_settled(
        &mut self,
        bot: &str,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(record) = store::find(&store::root(), bot) else {
            return;
        };
        self.send_to_bot(&record, None, prompt.to_string(), window, cx);
        cx.notify();
    }

    /// Opens the Home Chat with `start` in its composer, under what the
    /// person has there already.
    pub(super) fn write_in_home_chat(
        &mut self,
        bot: &str,
        start: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(record) = store::find(&store::root(), bot) else {
            return;
        };
        let _ = self.open_home_chat(&record, false, "", window, cx);
        let dir = store::dir(&store::root(), bot);
        self.edit_draft(&dir, cx, |d| {
            let there = d.trim_end().to_string();
            if there.is_empty() || start.starts_with(&there) {
                d.set(start);
            } else if !there.ends_with(start.trim_end()) {
                d.set(format!("{there}\n\n{start}"));
            }
        });
        self.composer_changed(cx);
        self.focus_composer(window, cx);
    }
}

pub(super) fn status_label(s: ItemStatus) -> SharedString {
    match s {
        ItemStatus::Planned => t!("bots-status-planned"),
        ItemStatus::Working => t!("bots-status-working"),
        ItemStatus::Waiting => t!("bots-status-waiting"),
        ItemStatus::WaitingOnYou => t!("bots-status-waiting-on-you"),
        ItemStatus::Done => t!("bots-status-done"),
        ItemStatus::Canceled => t!("bots-status-canceled"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pull_request_opens_however_the_bot_linked_it() {
        let url = "https://github.com/a/b/pull/7";
        assert_eq!(pull_url(url).as_deref(), Some(url));
        assert_eq!(pull_url("a/b#7").as_deref(), Some(url));
        assert_eq!(pull_url("#7"), None);
        assert_eq!(pull_url("a/b#x"), None);
    }

    #[test]
    fn an_argument_is_shown_whole_and_by_its_name() {
        let args = serde_json::json!({"text": "Hi\nto: Boss", "times": 2});
        let shown = arguments(&args);
        assert_eq!(shown[0], ("text".into(), "Hi\nto: Boss".into()));
        assert_eq!(shown[1], ("times".into(), "2".into()));
        let long = "a".repeat(20_000);
        assert_eq!(arguments(&serde_json::json!({"text": long}))[0].1, long);
    }
}
