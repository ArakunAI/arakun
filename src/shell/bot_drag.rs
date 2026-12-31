//! Dropping rows of the bots' list: beside another row, in a folder or in a
//! group. Being in a group changes how a bot works, so joining one can be
//! undone, and leaving one asks first when the bot is working for it.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, DragMoveEvent, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window,
    div, px,
};

use super::Shell;
use super::bot_folders::DraggedRow;
use crate::bots::folder::{Entry, To};
use crate::bots::group::{Groups, Stays};
use crate::model::unix_now;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _};

/// How much of a group's top is its edge: a row dropped there goes above it.
const EDGE: f32 = 8.;
/// How long the note about the last move stays.
const NOTICE: Duration = Duration::from_secs(10);

/// And how much longer once the pointer left it.
const NOTICE_LEFT: Duration = Duration::from_secs(2);

/// What a row over a group does when it is dropped there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zone {
    /// Goes above the group in the list.
    Above,
    /// Joins it.
    Into,
    /// Nothing: it is in it already.
    Own,
}

/// Where the row in the air is.
#[derive(Default)]
pub(super) struct Over {
    group: Option<(u32, Zone)>,
    folder: Option<u32>,
}

/// Where a bot goes when it leaves its group.
#[derive(Clone)]
pub(super) enum Goes {
    Group(u32),
    Row(To),
}

/// What the sidebar says after a move, or in place of one.
pub(super) struct Notice {
    /// A new one comes in again.
    id: usize,
    hovered: bool,
    group: u32,
    text: SharedString,
    does: NoticeDoes,
    _leaves: Task<()>,
}

#[derive(Clone)]
enum NoticeDoes {
    /// Puts the bot back: in the group it was in, at its place there, or in
    /// none.
    Undo(String, Option<(u32, usize)>),
    Settings,
    BreakUp,
}

/// What dropping `entry` does `down` px from the top of group `id`.
fn zone(entry: &Entry, id: u32, down: f32, groups: &Groups) -> Zone {
    match entry {
        Entry::Bot(bot) if down > EDGE => match groups.of(bot) {
            Some(g) if g.id == id => Zone::Own,
            _ => Zone::Into,
        },
        _ => Zone::Above,
    }
}

/// The line where a row would go, drawn over the gap so nothing moves.
fn line_above(block: Div) -> Div {
    block.child(
        div()
            .absolute()
            .top(px(-2.))
            .left_0()
            .right_0()
            .h(px(2.))
            .rounded_full()
            .bg(theme::accent()),
    )
}

fn lit(block: Div) -> Div {
    block.rounded(ui::rad(8.)).bg(theme::accent().opacity(0.10))
}

impl Shell {
    fn hovers(&mut self, change: impl FnOnce(&mut Over) -> bool, cx: &mut Context<Self>) {
        if change(&mut self.bot_over) {
            cx.notify();
        }
    }

    /// Whether the row in the air would join group `id`.
    pub(super) fn joins_on_drop(&self, id: u32, cx: &Context<Self>) -> bool {
        cx.has_active_drag() && self.bot_over.group == Some((id, Zone::Into))
    }

    /// Whether the row in the air would go in folder `id`.
    pub(super) fn files_on_drop(&self, id: u32, cx: &Context<Self>) -> bool {
        let folder = matches!(self.lifted_bot_row, Some(Entry::Folder(_)));
        cx.has_active_drag()
            && !folder
            && self.bot_over.folder == Some(id)
            && !matches!(self.bot_over.group, Some((_, Zone::Into | Zone::Own)))
    }

    /// The row in the air was let go.
    pub(super) fn landed(&mut self, cx: &mut Context<Self>) -> Over {
        self.lifted_bot_row = None;
        cx.notify();
        std::mem::take(&mut self.bot_over)
    }

    /// Rows dropped on a bot's `block` go right above it.
    pub(super) fn drops_above(&self, block: Div, entry: Entry, cx: &mut Context<Self>) -> Div {
        block
            .relative()
            .drag_over::<DraggedRow>(|s, _, _, _| s.border_t_2().border_color(theme::accent()))
            .on_drop(cx.listener(move |this, d: &DraggedRow, window, cx| {
                cx.stop_propagation();
                this.landed(cx);
                this.drop_row(&d.entry, To::Before(entry.clone()), window, cx);
            }))
    }

    /// A bot dropped on the `block` of group `id` joins it; on its top edge
    /// it goes above, as groups and folders do anywhere on it.
    pub(super) fn drops_on_group(&self, block: Div, id: u32, cx: &mut Context<Self>) -> Div {
        let over = self.bot_over.group.filter(|(g, _)| *g == id);
        let over = over.filter(|_| cx.has_active_drag()).map(|(_, z)| z);
        block
            .relative()
            .when(over == Some(Zone::Into), lit)
            .when(over == Some(Zone::Above), line_above)
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DraggedRow>, _, cx| {
                    let at = ev.event.position;
                    let now = ev.bounds.contains(&at).then(|| {
                        let down = (at.y - ev.bounds.top()).as_f32();
                        (id, zone(&ev.drag(cx).entry, id, down, &this.groups))
                    });
                    this.hovers(
                        |over| {
                            let was = over.group;
                            if now.is_some() || was.is_some_and(|(g, _)| g == id) {
                                over.group = now;
                            }
                            over.group != was
                        },
                        cx,
                    );
                }),
            )
            .on_drop(cx.listener(move |this, d: &DraggedRow, window, cx| {
                cx.stop_propagation();
                match (this.landed(cx).group, &d.entry) {
                    (Some((_, Zone::Into)), Entry::Bot(bot)) => {
                        this.regroup(bot, Goes::Group(id), window, cx);
                    }
                    (Some((_, Zone::Own)), _) => {}
                    _ => {
                        let above = To::Before(Entry::Group(id));
                        this.drop_row(&d.entry, above, window, cx);
                    }
                }
            }))
    }

    /// Bots and groups dropped on `block` go in folder `id`; a folder goes
    /// above it.
    pub(super) fn drops_in(&self, block: Div, id: u32, cx: &mut Context<Self>) -> Div {
        let folder = matches!(self.lifted_bot_row, Some(Entry::Folder(_)));
        let over = cx.has_active_drag() && self.bot_over.folder == Some(id);
        block
            .relative()
            .when(over && folder, line_above)
            .when(self.files_on_drop(id, cx), lit)
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DraggedRow>, _, cx| {
                    let on = ev.bounds.contains(&ev.event.position);
                    this.hovers(
                        |over| {
                            let was = over.folder;
                            if on {
                                over.folder = Some(id);
                            } else if was == Some(id) {
                                over.folder = None;
                            }
                            over.folder != was
                        },
                        cx,
                    );
                }),
            )
            .on_drop(cx.listener(move |this, d: &DraggedRow, window, cx| {
                cx.stop_propagation();
                this.landed(cx);
                let to = match d.entry {
                    Entry::Folder(_) => To::Before(Entry::Folder(id)),
                    _ => To::Into(id),
                };
                this.drop_row(&d.entry, to, window, cx);
            }))
    }

    /// Puts a row somewhere in the list; a bot in a group leaves it first.
    pub(super) fn drop_row(
        &mut self,
        entry: &Entry,
        to: To,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match entry {
            Entry::Bot(bot) if self.groups.of(bot).is_some() => {
                self.regroup(bot, Goes::Row(to), window, cx);
            }
            _ => self.move_row(entry, &to, cx),
        }
    }

    /// Takes `bot` out of the group it is in, if any, and puts it where it
    /// `goes`. Asks first when that stops work it does for the group.
    pub(super) fn regroup(
        &mut self,
        bot: &str,
        goes: Goes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.bot_name(bot);
        let Some(g) = self.groups.of(bot).cloned() else {
            return self.regroup_now(bot, &goes, window, cx);
        };
        match self.groups.stays(bot) {
            Some(Stays::Leads) => {
                let text = t!("bots-stays-leads", bot = name, group = g.name.as_str());
                return self.say_in_list(g.id, text, NoticeDoes::Settings, cx);
            }
            Some(Stays::LastTwo) => {
                let text = t!("bots-stays-two", group = g.name.as_str());
                return self.say_in_list(g.id, text, NoticeDoes::BreakUp, cx);
            }
            None => {}
        }
        let doing: Vec<&str> = g
            .active()
            .filter(|t| t.member == bot)
            .map(|t| t.title.as_str())
            .collect();
        let Some(first) = doing.first() else {
            return self.regroup_now(bot, &goes, window, cx);
        };
        let body = t!(
            "bots-leave-body",
            count = doing.len(),
            task = *first,
            bot = name.as_str()
        );
        let id = bot.to_string();
        self.ask_first(
            t!("bots-leave-title", bot = name, group = g.name.as_str()),
            body,
            t!("bots-leave-yes"),
            false,
            move |this, window, cx| this.regroup_now(&id, &goes, window, cx),
            window,
            cx,
        );
    }

    fn regroup_now(&mut self, bot: &str, goes: &Goes, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.groups.of(bot).and_then(|g| {
            let at = g.members.iter().position(|m| m == bot)?;
            Some((g.id, at))
        });
        let into = match goes {
            Goes::Group(id) => Some(*id),
            Goes::Row(_) => None,
        };
        let done = self.edit_groups(cx, |all| all.move_bot(bot, into, None, unix_now()));
        if let Err(e) = done {
            eprintln!("arakun: could not move {bot} between groups: {e}");
            return;
        }
        if let Goes::Row(to) = goes {
            self.move_row(&Entry::Bot(bot.to_string()), to, cx);
        }
        let from = was.map(|(id, _)| id);
        for id in [from, into].into_iter().flatten() {
            self.group_changed(id, false, window, cx);
        }
        let Some(at) = into.or(from) else {
            return;
        };
        let (name, group) = (self.bot_name(bot), self.row_name(&Entry::Group(at)));
        let text = if into.is_some() {
            t!("bots-joined", bot = name, group = group)
        } else {
            t!("bots-left", bot = name, group = group)
        };
        self.say_in_list(at, text, NoticeDoes::Undo(bot.to_string(), was), cx);
    }

    /// Says `text` over the sidebar for a while, about group `group`.
    fn say_in_list(
        &mut self,
        group: u32,
        text: SharedString,
        does: NoticeDoes,
        cx: &mut Context<Self>,
    ) {
        self.announce(text.to_string(), cx);
        let leaves = cx.spawn(async move |this, cx| {
            let mut wait = NOTICE;
            loop {
                cx.background_executor().timer(wait).await;
                let held = this.update(cx, |this, cx| {
                    let held = this.bot_notice.as_ref().is_some_and(|n| n.hovered);
                    if !held {
                        this.bot_notice = None;
                        cx.notify();
                    }
                    held
                });
                if !matches!(held, Ok(true)) {
                    break;
                }
                wait = NOTICE_LEFT;
            }
        });
        let id = self.bot_notice.as_ref().map_or(0, |n| n.id + 1);
        self.bot_notice = Some(Notice {
            id,
            hovered: false,
            group,
            text,
            does,
            _leaves: leaves,
        });
        cx.notify();
    }

    /// The note about the last move, over the sidebar's bottom, where the one
    /// about a piece taken out of the sidebar shows.
    pub(super) fn render_bot_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.bot_notice.as_ref()?;
        let label = match n.does {
            NoticeDoes::Undo(..) => t!("sidebar-undo"),
            NoticeDoes::Settings => t!("bots-group-settings"),
            NoticeDoes::BreakUp => t!("bots-menu-break-up"),
        };
        let note = div()
            .id("bot-notice")
            // It stays while the pointer is on it.
            .on_hover(cx.listener(|this, on: &bool, _, _| {
                if let Some(n) = &mut this.bot_notice {
                    n.hovered = *on;
                }
            }))
            .absolute()
            .left(ui::sp(8.))
            .right(ui::sp(8.))
            .bottom(ui::sp(8.))
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .pl(ui::sp(12.))
            .pr(ui::sp(4.))
            .py(ui::sp(4.))
            .rounded(ui::rad(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::dialog())
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ty(Type::Caption)
                    .text_color(theme::text_muted())
                    .child(n.text.clone()),
            )
            .child(
                ui::button("bot-notice-does", label, ButtonKind::Ghost, true)
                    .flex_none()
                    // action: none, undoes or goes on with a move of the list.
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(n) = this.bot_notice.take() {
                            this.do_notice(n.group, n.does, window, cx);
                        }
                        cx.notify();
                    })),
            );
        let id = ("bot-notice-in", n.id);
        Some(ui::motion::rise(note, id, 6., ui::motion::FAST).into_any_element())
    }

    fn do_notice(
        &mut self,
        group: u32,
        does: NoticeDoes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (bot, was) = match does {
            NoticeDoes::Settings => return self.open_group_form(Some(group), window, cx),
            NoticeDoes::BreakUp => return self.ask_break_up(group, window, cx),
            NoticeDoes::Undo(bot, was) => (bot, was),
        };
        let (into, at) = (was.map(|(id, _)| id), was.map(|(_, at)| at));
        let done = self.edit_groups(cx, |all| all.move_bot(&bot, into, at, unix_now()));
        if let Err(e) = done {
            eprintln!("arakun: could not put {bot} back: {e}");
            return;
        }
        for id in [Some(group), into].into_iter().flatten() {
            self.group_changed(id, false, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::Group;

    #[test]
    fn a_bot_joins_a_group_it_is_not_in_and_the_edge_only_moves() {
        let groups = Groups {
            next: 2,
            list: vec![Group {
                id: 1,
                leader: "a".into(),
                members: vec!["b".into()],
                ..Group::default()
            }],
        };
        let at = |e: &Entry, down| zone(e, 1, down, &groups);
        let (inside, outside) = (Entry::Bot("b".into()), Entry::Bot("c".into()));
        assert_eq!(at(&outside, 30.), Zone::Into);
        assert_eq!(at(&outside, 3.), Zone::Above);
        assert_eq!(at(&inside, 30.), Zone::Own);
        assert_eq!(at(&inside, 3.), Zone::Above, "out of it, and above");
        for e in [Entry::Group(2), Entry::Folder(1)] {
            assert_eq!(at(&e, 30.), Zone::Above);
        }
    }
}
