//! The list of bots as the person arranged it: folders, the menu of each row
//! and dragging one somewhere else. A folder only tidies the list.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::bot_drag::Goes;
use super::bot_look::{avatar, folder_face, group_face};
use super::{ContextMenu, MenuTarget, Modal, Shell};
use crate::bots::folder::{Entry, Folder, Folders, Placed, To};
use crate::bots::look::{Badge, Picture};
use crate::bots::store;
use crate::git_dialogs::{ConfirmDialog, GitDialogEvent};
use crate::model::Status;
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _, icon};

/// The face of a row, to draw it without the shell.
#[derive(Clone)]
pub(super) enum Face {
    Bot(Picture),
    /// With its leader and another bot.
    Group(Badge, Box<(Picture, Option<Picture>)>),
    Folder(Badge),
}

impl Face {
    pub fn draw(&self) -> AnyElement {
        match self {
            Face::Bot(p) => avatar(p, 24.),
            Face::Group(badge, of) => {
                group_face(badge, &of.0, of.1.as_ref(), 28., theme::background()).into_any_element()
            }
            Face::Folder(badge) => folder_face(badge, 24.),
        }
    }
}

/// A row in the air.
#[derive(Clone)]
pub(super) struct DraggedRow {
    pub entry: Entry,
    name: SharedString,
    face: Face,
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(232.))
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::dialog())
            .shadow_md()
            .font_family(theme::FONT_SANS)
            .ty(Type::Body)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::content())
            .child(self.face.draw())
            .child(div().min_w_0().truncate().child(self.name.clone()))
    }
}

/// How the bots of a closed folder are doing: whom to look at, and why.
#[derive(Debug, Default, PartialEq)]
struct Inside {
    dot: Option<Status>,
    /// How many wait on the person.
    asks: usize,
    names: Vec<String>,
}

/// What needs the person wins over what failed, and that over who works.
fn inside(bots: &[(String, Option<Status>)]) -> Inside {
    for want in [Status::NeedsInput, Status::Error, Status::Working] {
        let names: Vec<String> = bots
            .iter()
            .filter(|(_, s)| *s == Some(want))
            .map(|(n, _)| n.clone())
            .collect();
        if !names.is_empty() {
            let asks = if want == Status::NeedsInput {
                names.len()
            } else {
                0
            };
            return Inside {
                dot: Some(want),
                asks,
                names,
            };
        }
    }
    Inside::default()
}

impl Shell {
    /// Changes the folders on disk and shows the change at once.
    pub(super) fn edit_folders<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Folders) -> Result<R, String>,
    ) -> Result<R, String> {
        let (out, now) = store::folders(&store::root())
            .edit(|all| {
                let out = f(all);
                (out.is_ok(), (out, all.clone()))
            })
            .map_err(|e| t!("bots-group-not-saved", why = e.to_string()).to_string())?;
        if out.is_ok() {
            self.folders = now;
            cx.notify();
        }
        out
    }

    pub(super) fn move_row(&mut self, entry: &Entry, to: &To, cx: &mut Context<Self>) {
        let bots: Vec<String> = self.bots.iter().map(|l| l.bot.id.clone()).collect();
        let groups = self.groups.clone();
        let done = self.edit_folders(cx, |all| {
            let bots: Vec<&str> = bots.iter().map(String::as_str).collect();
            all.move_to(entry, to, &bots, &groups);
            Ok(())
        });
        if let Err(e) = done {
            eprintln!("arakun: could not move a row of the bots: {e}");
        }
    }

    /// The rows of the list, folders with what is in them.
    pub(super) fn placed_bots(&self) -> Vec<Placed> {
        let ids: Vec<&str> = self.bots.iter().map(|l| l.bot.id.as_str()).collect();
        self.folders.placed(&ids, &self.groups)
    }

    /// The bots a row stands for, by id.
    fn bots_of(&self, entry: &Entry) -> Vec<String> {
        match entry {
            Entry::Bot(id) => vec![id.clone()],
            Entry::Group(id) => {
                let g = self.groups.list.iter().find(|g| g.id == *id);
                g.map(|g| g.bots().map(str::to_string).collect())
                    .unwrap_or_default()
            }
            Entry::Folder(_) => Vec::new(),
        }
    }

    pub(super) fn row_name(&self, entry: &Entry) -> String {
        match entry {
            Entry::Bot(id) => self.bot_name(id),
            Entry::Group(id) => {
                let g = self.groups.list.iter().find(|g| g.id == *id);
                g.map(|g| g.name.clone()).unwrap_or_default()
            }
            Entry::Folder(id) => self
                .folders
                .get(*id)
                .map(|f| f.name.clone())
                .unwrap_or_default(),
        }
    }

    pub(super) fn row_face(&self, entry: &Entry) -> Face {
        let picture = |id: &str| {
            self.listed_bot(id)
                .map(|l| l.bot.picture.clone())
                .unwrap_or_default()
        };
        match entry {
            Entry::Bot(id) => Face::Bot(picture(id)),
            Entry::Group(id) => match self.groups.list.iter().find(|g| g.id == *id) {
                Some(g) => Face::Group(
                    g.badge.clone(),
                    Box::new((picture(&g.leader), g.members.first().map(|m| picture(m)))),
                ),
                None => Face::Folder(Badge::default()),
            },
            Entry::Folder(id) => {
                let folder = self.folders.get(*id);
                Face::Folder(folder.map(|f| f.badge.clone()).unwrap_or_default())
            }
        }
    }

    /// A new group goes where its leader was, or in the folder it was made
    /// from.
    pub(super) fn group_takes_place(&mut self, id: u32, cx: &mut Context<Self>) {
        let group = Entry::Group(id);
        let leader = self.groups.list.iter().find(|g| g.id == id);
        if let Some(leader) = leader.map(|g| Entry::Bot(g.leader.clone())) {
            let _ = self.edit_folders(cx, |all| {
                all.swap(&leader, std::slice::from_ref(&group));
                Ok(())
            });
        }
        self.put_new(&group, cx);
    }

    // ---- dragging ----

    /// Lets a row be dragged to another place of the list.
    pub(super) fn drags(
        &self,
        row: Stateful<Div>,
        entry: Entry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.arranging() {
            return row;
        }
        let dragged = DraggedRow {
            name: self.row_name(&entry).into(),
            face: self.row_face(&entry),
            entry: entry.clone(),
        };
        let lifted = self.lifted_bot_row.as_ref() == Some(&entry) && cx.has_active_drag();
        let shell = cx.weak_entity();
        row.on_drag(dragged, move |d, _, _, cx| {
            let _ = shell.update(cx, |this, cx| {
                this.landed(cx);
                this.lifted_bot_row = Some(d.entry.clone());
                this.menu = None;
                cx.notify();
            });
            cx.new(|_| d.clone())
        })
        .when(lifted, |d| d.opacity(0.5))
    }

    // ---- folders ----

    /// A folder with `rows` in it, shown while it is open.
    pub(super) fn render_folder(
        &self,
        f: &Folder,
        inside_it: &[Entry],
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut block = div().flex().flex_col().gap(ui::sp(2.));
        block = block.child(self.render_folder_row(f, inside_it, cx));
        if f.open {
            let empty = rows.is_empty();
            block = block.child(
                nested()
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(ui::sp(8.))
                                .py(ui::sp(6.))
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(t!("bots-folder-empty")),
                        )
                    })
                    .children(rows),
            );
        }
        self.drops_in(block, f.id, cx).into_any_element()
    }

    fn render_folder_row(
        &self,
        f: &Folder,
        entries: &[Entry],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ids: Vec<String> = entries.iter().flat_map(|e| self.bots_of(e)).collect();
        let bots: Vec<(String, Option<Status>)> = ids
            .iter()
            .filter_map(|id| self.listed_bot(id))
            .map(|l| (l.bot.name.clone(), self.glance_at(l, cx).dot))
            .collect();
        let now = if f.open {
            Inside::default()
        } else {
            inside(&bots)
        };
        let names = now.names.join(", ");
        let (line, color) = match now.dot {
            Some(Status::NeedsInput) => (t!("bots-row-asks", what = names), theme::needs_you()),
            Some(Status::Error) => (t!("bots-row-failed", what = names), theme::error().into()),
            Some(_) => (
                t!("bots-group-working", names = names),
                theme::text_subtle(),
            ),
            None => (SharedString::default(), theme::text_subtle()),
        };
        let (line, color) = if self.files_on_drop(f.id, cx) {
            (t!("bots-folder-drop"), theme::accent())
        } else {
            (line, color)
        };
        let count = t!("bots-folder-count", count = bots.len());
        let says = [f.name.as_str(), count.as_ref(), line.as_ref()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let (id, open) = (f.id, f.open);
        let group = SharedString::from(format!("bot-folder-{id}"));
        let entry = Entry::Folder(id);
        let row = div()
            .id(("bot-folder", id as usize))
            .group(group.clone())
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
            .hover(|s| s.bg(theme::fill_hover()))
            .child(folder_face(&f.badge, 24.))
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
                            .gap(ui::sp(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::content())
                                    .child(f.name.clone()),
                            )
                            .when(!open || bots.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .ty(Type::Body)
                                        .text_color(theme::text_faint())
                                        .child(bots.len().to_string()),
                                )
                            })
                            .child(div().flex_1())
                            .when(now.asks > 1, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(ui::sp(6.))
                                        .rounded_full()
                                        .bg(theme::needs_you())
                                        .ty(Type::Caption)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::background())
                                        .child(now.asks.to_string()),
                                )
                            })
                            .when(now.asks < 2, |d| {
                                d.children(now.dot.map(super::rail::status_dot))
                            })
                            .child(self.row_end(None, &group, &entry, cx)),
                    )
                    .when(!line.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(color)
                                .child(line),
                        )
                    }),
            )
            .child(
                icon(
                    if open {
                        "arrow-down01"
                    } else {
                        "arrow-right01"
                    },
                    12.,
                )
                .text_color(theme::text_subtle()),
            )
            // action: none, folds a row of this list.
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.edit_folders(cx, |all| {
                    if let Some(f) = all.get_mut(id) {
                        f.open = !open;
                    }
                    Ok(())
                });
            }));
        let row = self.row_menu_on(row, entry.clone(), cx);
        self.drags(row, entry, cx).into_any_element()
    }

    // ---- the menu of a row ----

    /// The end of a row's first line: how long ago, and in its place the
    /// button with the row's menu while the pointer or the keys are on it.
    pub(super) fn row_end(
        &self,
        ago: Option<SharedString>,
        group: &SharedString,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.menu_is_on(entry);
        let of = entry.clone();
        div()
            .relative()
            .flex()
            .flex_none()
            .justify_end()
            .min_w(px(22.))
            .h(px(18.))
            .children(ago.map(|ago| {
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .when(open, |d| d.invisible())
                    .group_hover(group.clone(), |s| s.invisible())
                    .child(ago)
            }))
            .child(
                div()
                    .id("row-more")
                    .map(|d| {
                        let name = self.row_name(entry);
                        ui::labelled(d, gpui::Role::Button, t!("bots-row-more", name = name))
                    })
                    .aria_expanded(open)
                    .map(ui::focusable)
                    .absolute()
                    .right_0()
                    .top_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(22.))
                    .h(px(18.))
                    .rounded(ui::rad(6.))
                    .opacity(if open { 1. } else { 0. })
                    .group_hover(group.clone(), |s| s.opacity(1.))
                    .focus_visible(|s| s.opacity(1.))
                    .hover(|s| s.bg(theme::fill_selected()))
                    .child(icon("more-horizontal", 14.).text_color(theme::text_muted()))
                    // action: none, a menu; its rows are actions.
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let at = ev.position() + gpui::point(px(-8.), px(12.));
                        this.open_row_menu(of.clone(), at, cx);
                    })),
            )
    }

    /// The same menu with a right click on the row.
    pub(super) fn row_menu_on(
        &self,
        row: Stateful<Div>,
        entry: Entry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let open = self.menu_is_on(&entry);
        row.when(open, |d| d.bg(theme::fill_hover())).on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_row_menu(entry.clone(), ev.position, cx);
            }),
        )
    }

    fn menu_is_on(&self, entry: &Entry) -> bool {
        matches!(
            self.menu.as_ref().map(|m| m.target),
            Some(MenuTarget::BotRow)
        ) && self.bot_row_menu.as_ref().is_some_and(|(e, _)| e == entry)
    }

    fn open_row_menu(&mut self, entry: Entry, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.bot_row_menu = Some((entry, None));
        self.menu = Some(ContextMenu {
            target: MenuTarget::BotRow,
            at,
        });
        cx.notify();
    }

    /// The menu of a row, `above` where it was opened or under it.
    pub(super) fn render_row_menu(&self, above: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some((entry, moving)) = self.bot_row_menu.clone() else {
            return div().into_any_element();
        };
        let mut panel = ui::menu_panel("bot-row-menu", 208.);
        let rows = match &entry {
            Entry::Bot(id) => self.bot_deeds(id),
            Entry::Group(id) => self.group_deeds(*id),
            Entry::Folder(id) => folder_deeds(*id),
        };
        let count = rows.len();
        // How far the submenu is from the end of the menu that stays put.
        let mut away = 0.;
        for (i, d) in rows.into_iter().enumerate() {
            let danger = matches!(
                d.does,
                Does::DeleteBot(_) | Does::BreakUp(_) | Does::RemoveFolder(_)
            );
            if danger {
                panel = panel.child(ui::menu_divider());
            }
            let submenu = match d.does {
                Does::Show(sub) => Some(sub),
                _ => None,
            };
            let shown = submenu.is_some() && moving == submenu;
            if shown {
                away = submenu_offset(i, count, above);
            }
            let item = ui::menu_item(("bot-row-deed", i), d.icon, d.label, danger, true)
                .when(submenu.is_some(), |el| {
                    el.aria_expanded(shown)
                        .when(shown, |el| el.bg(theme::selection_hover()))
                        .child(icon("arrow-right01", 12.).text_color(theme::text_subtle()))
                })
                .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                    if *on
                        && let Some((_, moving)) = &mut this.bot_row_menu
                        && *moving != submenu
                    {
                        *moving = submenu;
                        cx.notify();
                    }
                }))
                // action: none, does what the bot's page and `arakun bot` do.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.do_row(&d.does, window, cx);
                }));
            panel = panel.child(item);
        }
        let submenu = moving.map(|sub| match sub {
            Sub::Folders => self.render_folders_menu(&entry, cx),
            Sub::Groups => self.render_groups_menu(&entry, cx),
        });
        div()
            .flex()
            .map(|d| {
                if above {
                    d.items_end()
                } else {
                    d.items_start()
                }
            })
            .gap(ui::sp(4.))
            .child(panel)
            // Beside its row, so the way to it crosses no other row.
            .children(submenu.map(|s| {
                let d = div().child(s);
                if above {
                    d.mb(px(away))
                } else {
                    d.mt(px(away))
                }
            }))
            .into_any_element()
    }

    fn bot_deeds(&self, id: &str) -> Vec<Deed> {
        let Some(l) = self.listed_bot(id) else {
            return Vec::new();
        };
        let id = id.to_string();
        let group = self.groups.of(&id);
        let mut out = vec![
            Deed::new(
                "settings01",
                t!("bots-menu-settings"),
                Does::Settings(id.clone()),
            ),
            Deed::new("message01", t!("bots-new-chat"), Does::NewChat(id.clone())),
        ];
        out.push(if l.bot.active {
            Deed::new(
                "pause",
                t!("bots-form-turn-off"),
                Does::Turn(id.clone(), false),
            )
        } else {
            Deed::new(
                "play",
                t!("bots-form-turn-on"),
                Does::Turn(id.clone(), true),
            )
        });
        if group.is_none() {
            out.push(Deed::new(
                "folder01",
                t!("bots-menu-move"),
                Does::Show(Sub::Folders),
            ));
        }
        // Who leads a group stays in it, and one bot alone is no group.
        if self.bots.len() > 1 && group.is_none_or(|g| g.leader != id) {
            out.push(Deed::new(
                "message-multiple01",
                t!("bots-menu-to-group"),
                Does::Show(Sub::Groups),
            ));
        }
        // Who leads a group is deleted once another one does.
        if group.is_none_or(|g| g.leader != id) {
            out.push(Deed::new(
                "delete02",
                t!("bots-menu-delete"),
                Does::DeleteBot(id),
            ));
        }
        out
    }

    fn group_deeds(&self, id: u32) -> Vec<Deed> {
        vec![
            Deed::new(
                "settings01",
                t!("bots-menu-settings"),
                Does::GroupSettings(id),
            ),
            Deed::new("user", t!("bots-menu-add-bots"), Does::GroupSettings(id)),
            Deed::new("image01", t!("bots-menu-icon"), Does::GroupIcon(id)),
            Deed::new("folder01", t!("bots-menu-move"), Does::Show(Sub::Folders)),
            Deed::new("ungroup-items", t!("bots-menu-break-up"), Does::BreakUp(id)),
        ]
    }

    /// The folders a row can go in, and out of the one it is in.
    fn render_folders_menu(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let now = self.folders.of(entry).map(|f| f.id);
        let mut panel = ui::menu_panel("bot-row-folders", 208.)
            .max_h(px(280.))
            .overflow_y_scroll();
        for f in &self.folders.list {
            let here = now == Some(f.id);
            let (id, row) = (f.id, entry.clone());
            panel = panel.child(
                ui::menu_item_lead(
                    ("bot-to-folder", id as usize),
                    folder_face(&f.badge, 18.),
                    f.name.clone(),
                    false,
                    true,
                )
                .when(here, |d| {
                    d.child(icon("tick02", 14.).text_color(theme::text_muted()))
                })
                // action: none, arranges this list.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    if !here {
                        this.move_row(&row, &To::Into(id), cx);
                    }
                    cx.notify();
                })),
            );
        }
        if !self.folders.list.is_empty() {
            panel = panel.child(ui::menu_divider());
        }
        let row = entry.clone();
        panel = panel.child(
            ui::menu_item(
                "bot-to-new-folder",
                "folder-add",
                t!("bots-folder-new-in"),
                false,
                true,
            )
            // action: none, opens a dialog.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.menu = None;
                this.open_folder_form(None, Some(row.clone()), window, cx);
            })),
        );
        if let Some(f) = now.and_then(|id| self.folders.get(id)) {
            let row = entry.clone();
            panel = panel.child(
                ui::menu_item(
                    "bot-out-of-folder",
                    "arrow-turn-backward",
                    t!("bots-folder-out", folder = f.name.as_str()),
                    false,
                    true,
                )
                // action: none, arranges this list.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.move_row(&row, &To::End, cx);
                    cx.notify();
                })),
            );
        }
        panel.into_any_element()
    }

    /// The groups a bot can join, and out of the one it is in.
    fn render_groups_menu(&self, entry: &Entry, cx: &mut Context<Self>) -> AnyElement {
        let Entry::Bot(bot) = entry else {
            return div().into_any_element();
        };
        let now = self.groups.of(bot).map(|g| (g.id, g.name.clone()));
        let mut panel = ui::menu_panel("bot-row-groups", 208.)
            .max_h(px(280.))
            .overflow_y_scroll();
        for g in &self.groups.list {
            let here = now.as_ref().is_some_and(|(id, _)| *id == g.id);
            let (id, bot) = (g.id, bot.clone());
            panel = panel.child(
                ui::menu_item_lead(
                    ("bot-to-group", id as usize),
                    self.row_face(&Entry::Group(id)).draw(),
                    g.name.clone(),
                    false,
                    true,
                )
                .when(here, |d| {
                    d.child(icon("tick02", 14.).text_color(theme::text_muted()))
                })
                // action: none, the same as `arakun bot group set`.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    if !here {
                        this.regroup(&bot, Goes::Group(id), window, cx);
                    }
                    cx.notify();
                })),
            );
        }
        if !self.groups.list.is_empty() {
            panel = panel.child(ui::menu_divider());
        }
        if let Some((_, name)) = now {
            let bot = bot.clone();
            panel = panel.child(
                ui::menu_item(
                    "bot-out-of-group",
                    "arrow-turn-backward",
                    t!("bots-folder-out", folder = name),
                    false,
                    true,
                )
                // action: none, the same as `arakun bot group set`.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.regroup(&bot, Goes::Row(To::End), window, cx);
                    cx.notify();
                })),
            );
        } else {
            let bot = bot.clone();
            panel = panel.child(
                ui::menu_item(
                    "bot-to-new-group",
                    "add01",
                    t!("bots-group-new-in"),
                    false,
                    true,
                )
                // action: none, opens a dialog.
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.open_group_form_with(None, Some(&bot), window, cx);
                })),
            );
        }
        panel.into_any_element()
    }

    fn do_row(&mut self, does: &Does, window: &mut Window, cx: &mut Context<Self>) {
        if let Does::Show(sub) = does {
            if let Some((_, moving)) = &mut self.bot_row_menu {
                *moving = Some(*sub);
            }
            cx.notify();
            return;
        }
        self.menu = None;
        match does {
            Does::Show(_) => {}
            Does::Settings(id) => self.open_bot_settings(id, window, cx),
            Does::NewChat(id) => {
                if let Some(bot) = self.listed_bot(id).map(|l| l.bot.clone()) {
                    let dir = store::dir(&store::root(), &bot.id);
                    self.open_bot_folder(&bot, &dir, window, cx);
                    self.new_session(window, cx);
                }
            }
            Does::Turn(id, on) => {
                if let Err(e) = store::change(&store::root(), id, |b| b.active = *on) {
                    eprintln!("arakun: {e}");
                }
                self.bots_changed(cx);
            }
            Does::DeleteBot(id) => self.ask_delete_bot(id, window, cx),
            Does::GroupSettings(id) => self.open_group_form(Some(*id), window, cx),
            Does::GroupIcon(id) => self.open_group_icon(*id, window, cx),
            Does::BreakUp(id) => self.ask_break_up(*id, window, cx),
            Does::EditFolder(id) => self.open_folder_form(Some(*id), None, window, cx),
            Does::NewBotIn(id) => {
                self.open_new_bot(false, window, cx);
                self.new_goes_in = Some(*id);
            }
            Does::NewGroupIn(id) => {
                self.open_group_form(None, window, cx);
                self.new_goes_in = Some(*id);
            }
            Does::RemoveFolder(id) => self.ask_remove_folder(*id, window, cx),
        }
        cx.notify();
    }

    /// Puts what was just made in the folder it was made from.
    pub(super) fn put_new(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        if let Some(folder) = self.new_goes_in.take() {
            self.move_row(entry, &To::Into(folder), cx);
        }
    }

    /// Asks, and with a yes does `then`.
    pub(super) fn ask_first(
        &mut self,
        title: SharedString,
        body: SharedString,
        yes: SharedString,
        danger: bool,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then = move |this: &mut Self, yes, window: &mut Window, cx: &mut Context<Self>| {
            if yes {
                then(this, window, cx);
            }
        };
        self.ask(title, body, yes, danger, then, window, cx);
    }

    /// Asks a yes or no question, and tells `then` which it was.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ask(
        &mut self,
        title: SharedString,
        body: SharedString,
        yes: SharedString,
        danger: bool,
        then: impl Fn(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog =
            cx.new(|cx| ConfirmDialog::new(title, body, yes, danger, || Ok(()), window, cx));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &GitDialogEvent, window, cx| {
                this.close_modal(window, cx);
                then(this, matches!(ev, GitDialogEvent::Done), window, cx);
            },
        );
        self.modal = Some((Modal::GitConfirm(dialog), sub));
        cx.notify();
    }

    fn ask_delete_bot(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, id) = (self.bot_name(id), id.to_string());
        self.ask_first(
            t!("bots-delete-title", bot = name),
            t!("bots-delete-body"),
            t!("automations-delete"),
            true,
            move |this, window, cx| this.delete_bot(&id, window, cx),
            window,
            cx,
        );
    }

    pub(super) fn ask_break_up(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.row_name(&Entry::Group(id));
        self.ask_first(
            t!("bots-break-up-title", group = name),
            t!("bots-break-up-body"),
            t!("bots-break-up-yes"),
            true,
            move |this, _, cx| this.break_up_group(id, cx),
            window,
            cx,
        );
    }

    /// Takes group `id` apart: its bots stay in the list, where it was.
    fn break_up_group(&mut self, id: u32, cx: &mut Context<Self>) {
        let bots: Vec<Entry> = self
            .bots_of(&Entry::Group(id))
            .into_iter()
            .map(Entry::Bot)
            .collect();
        let _ = self.edit_groups(cx, |all| {
            all.list.retain(|g| g.id != id);
            Ok(())
        });
        let _ = self.edit_folders(cx, |all| {
            all.swap(&Entry::Group(id), &bots);
            Ok(())
        });
    }

    /// An empty one goes without a question.
    fn ask_remove_folder(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let remove = move |this: &mut Self, cx: &mut Context<Self>| {
            let _ = this.edit_folders(cx, |all| {
                all.remove(id);
                Ok(())
            });
        };
        let placed = self.placed_bots();
        let inside: Vec<String> = placed
            .iter()
            .filter(|p| p.entry == Entry::Folder(id))
            .flat_map(|p| &p.inside)
            .map(|e| self.row_name(e))
            .collect();
        if inside.is_empty() {
            return remove(self, cx);
        }
        let name = self.row_name(&Entry::Folder(id));
        self.ask_first(
            t!("bots-folder-remove-title", folder = name),
            t!(
                "bots-folder-remove-body",
                count = inside.len(),
                names = inside.join(", ")
            ),
            t!("bots-folder-remove-yes"),
            false,
            move |this, _, cx| remove(this, cx),
            window,
            cx,
        );
    }
}

/// What is under a folder or a group: pushed in, with a line down its side.
pub(super) fn nested() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(2.))
        .ml(ui::sp(16.))
        .pl(ui::sp(4.))
        .border_l_1()
        .border_color(theme::border())
}

/// What opens beside the menu of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sub {
    Folders,
    Groups,
}

/// What a row of the menu does.
#[derive(Clone)]
enum Does {
    Show(Sub),
    Settings(String),
    NewChat(String),
    Turn(String, bool),
    DeleteBot(String),
    GroupSettings(u32),
    GroupIcon(u32),
    BreakUp(u32),
    EditFolder(u32),
    NewBotIn(u32),
    NewGroupIn(u32),
    RemoveFolder(u32),
}

struct Deed {
    icon: &'static str,
    label: SharedString,
    does: Does,
}

impl Deed {
    fn new(icon: &'static str, label: SharedString, does: Does) -> Deed {
        Deed { icon, label, does }
    }
}

/// How far row `i` of a menu of `count` is from its top, or from its bottom
/// when the menu opens `above`. The last row, which removes, has a line over it.
fn submenu_offset(i: usize, count: usize, above: bool) -> f32 {
    const ROW: f32 = ui::MENU_ROW_H + 1.;
    const LINE: f32 = 8.;
    let rows = if above { count - 1 - i } else { i };
    rows as f32 * ROW + if above && rows > 0 { LINE } else { 0. }
}

fn folder_deeds(id: u32) -> Vec<Deed> {
    vec![
        Deed::new(
            "pencil-edit02",
            t!("bots-folder-edit-in"),
            Does::EditFolder(id),
        ),
        Deed::new("bot", t!("bots-folder-new-bot"), Does::NewBotIn(id)),
        Deed::new(
            "message-multiple01",
            t!("bots-folder-new-group"),
            Does::NewGroupIn(id),
        ),
        Deed::new(
            "delete02",
            t!("bots-folder-remove-in"),
            Does::RemoveFolder(id),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_folder_says_first_who_needs_the_person() {
        let bot = |n: &str, s| (n.to_string(), s);
        let all = [
            bot("Pip", Some(Status::Working)),
            bot("Nora", Some(Status::NeedsInput)),
            bot("Otto", Some(Status::Error)),
            bot("Moss", None),
            bot("Kit", Some(Status::NeedsInput)),
        ];
        let now = inside(&all);
        assert_eq!((now.dot, now.asks), (Some(Status::NeedsInput), 2));
        assert_eq!(now.names, ["Nora", "Kit"]);
        let now = inside(&[all[0].clone(), all[2].clone()]);
        assert_eq!((now.dot, now.asks), (Some(Status::Error), 0));
        assert_eq!(inside(&[all[3].clone()]), Inside::default());
    }
}
