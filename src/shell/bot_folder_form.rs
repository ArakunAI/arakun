//! New folder, a folder's name and icon, and a group's icon.

use std::collections::HashSet;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::Shell;
use super::bot_automation_form::labelled;
use super::bot_folders::Face;
use super::bot_look::{Choice, Colors, color_row, folder_face, group_face, icon_grid, image_part};
use crate::bots::folder::{self, Entry, To};
use crate::bots::look::{self, Badge, BadgeShow, Picture};
use crate::color_picker::{ColorPicker, PickEvent};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

const WIDTH: f32 = 430.;
const SIDE: f32 = 64.;

/// A row that can go in a new folder.
struct Pick {
    entry: Entry,
    name: String,
    about: SharedString,
    face: Face,
    on: bool,
}

/// Whose icon it is.
enum Whose {
    Folder,
    /// A group's, with its leader and another bot.
    Group(Box<(Picture, Option<Picture>)>),
}

pub(super) enum FolderFormEvent {
    Save {
        name: String,
        badge: Badge,
        entries: Vec<Entry>,
    },
    Dismissed,
}

pub(super) struct FolderForm {
    title: SharedString,
    save: SharedString,
    whose: Whose,
    /// None for a group, which has its name in its settings.
    name: Option<Entity<TextInput>>,
    picks: Vec<Pick>,
    /// The icon's part shows: always, but in New folder.
    icon_open: bool,
    badge: Badge,
    image_failed: bool,
    picking: Option<(Entity<ColorPicker>, Subscription)>,
    error: Option<SharedString>,
    focus: FocusHandle,
    _sub: Option<Subscription>,
}

impl EventEmitter<FolderFormEvent> for FolderForm {}

/// `badge` as it is kept: a gray folder is the usual one, and what shows an
/// image has one.
fn kept(badge: &Badge, whose: &Whose) -> Badge {
    let plain = badge.icon() == look::BADGE_ICONS[0] && badge.color.is_none();
    match badge.show {
        BadgeShow::Icon if plain && matches!(whose, Whose::Folder) => Badge::default(),
        BadgeShow::Image if badge.image.is_none() => Badge::default(),
        _ => badge.clone(),
    }
}

impl FolderForm {
    fn submit(&mut self, cx: &mut Context<Self>) {
        let typed = self
            .name
            .as_ref()
            .map(|n| n.read(cx).text().trim().to_string());
        if typed.as_ref().is_some_and(String::is_empty) {
            self.error = Some(t!("bots-folder-needs-name"));
            cx.notify();
            return;
        }
        let picked = self.picks.iter().filter(|p| p.on);
        cx.emit(FolderFormEvent::Save {
            name: typed.unwrap_or_default(),
            badge: kept(&self.badge, &self.whose),
            entries: picked.map(|p| p.entry.clone()).collect(),
        });
    }

    fn show(&mut self, show: BadgeShow, cx: &mut Context<Self>) {
        // A folder on a group would read as a folder of the list.
        if show == BadgeShow::Icon
            && self.badge.icon.is_empty()
            && !matches!(self.whose, Whose::Folder)
        {
            self.badge.icon = look::BADGE_ICONS[1].into();
        }
        self.badge.show = show;
        self.picking = None;
        cx.notify();
    }

    fn take_image(&mut self, image: Result<String, String>, cx: &mut Context<Self>) {
        self.image_failed = image.is_err();
        if let Ok(name) = image {
            self.badge.image = Some(name);
            self.show(BadgeShow::Image, cx);
        }
        cx.notify();
    }

    fn set_color(&mut self, color: Option<String>, cx: &mut Context<Self>) {
        self.badge.color = color;
        self.badge.show = BadgeShow::Icon;
        cx.notify();
    }

    fn pick_color(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.picking.take().is_some();
        match choice {
            Choice::Color(c) => self.set_color(c.map(str::to_string), cx),
            Choice::Other if open => cx.notify(),
            Choice::Other => {
                let before = self.badge.color.clone();
                let now = before.clone().unwrap_or_else(|| "#8a8a8a".into());
                let picker = cx.new(|cx| ColorPicker::new(&now, window, cx));
                let sub = cx.subscribe_in(&picker, window, move |this, _, ev, window, cx| {
                    match ev {
                        PickEvent::Changed(c) => return this.set_color(Some(c.clone()), cx),
                        PickEvent::Undone(_) => this.set_color(before.clone(), cx),
                        PickEvent::Done | PickEvent::Left => {}
                    }
                    this.picking = None;
                    if !matches!(ev, PickEvent::Left) {
                        window.focus(&this.focus, cx);
                    }
                    cx.notify();
                });
                self.picking = Some((picker, sub));
                cx.notify();
            }
        }
    }

    fn preview(&self, side: f32) -> AnyElement {
        match &self.whose {
            Whose::Folder => folder_face(&self.badge, side),
            Whose::Group(of) => {
                group_face(&self.badge, &of.0, of.1.as_ref(), side, theme::dialog())
                    .into_any_element()
            }
        }
    }

    fn render_icon(&self, cx: &mut Context<Self>) -> gpui::Div {
        let folder = matches!(self.whose, Whose::Folder);
        let mut tabs = Vec::new();
        if !folder {
            tabs.push((BadgeShow::Usual, t!("bots-badge-faces")));
        }
        tabs.push((BadgeShow::Icon, t!("bots-look-icon")));
        tabs.push((BadgeShow::Image, t!("bots-look-image")));
        // A plain folder is one of the icons.
        let now = match self.badge.show {
            BadgeShow::Usual if folder => BadgeShow::Icon,
            show => show,
        };
        let mut kinds = ui::segmented();
        for (i, (show, label)) in tabs.into_iter().enumerate() {
            kinds = kinds.child(
                ui::segment(("badge-look", i), None, label, now == show)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| this.show(show, cx))),
            );
        }
        let mut col = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(ui::sp(16.))
            .when(now != BadgeShow::Image, |d| {
                d.child(self.preview(if folder { SIDE } else { SIDE * 1.25 }))
            })
            .child(kinds);
        match now {
            BadgeShow::Usual => {
                col = col.child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(t!("bots-badge-faces-line")),
                );
            }
            BadgeShow::Icon => {
                let pick = |this: &mut Self, name: &'static str, cx: &mut Context<Self>| {
                    this.badge.icon = name.into();
                    this.show(BadgeShow::Icon, cx);
                };
                let grid = icon_grid(&look::BADGE_ICONS, Some(self.badge.icon()), pick, cx);
                let row = Colors {
                    id: "badge-color",
                    label: t!("color-picker-title"),
                    gray: true,
                    offered: if folder {
                        &look::FOLDER_COLORS
                    } else {
                        // The last one is the gray that is there already.
                        &look::BACKGROUNDS[..7]
                    },
                    now: self.badge.color.as_deref(),
                    picker: self.picking.as_ref().map(|(p, _)| p.clone()),
                };
                col = col.child(grid.w(px(8. * 34. + 7. * 6.))).child(color_row(
                    row,
                    Self::pick_color,
                    cx,
                ));
            }
            BadgeShow::Image => {
                let shown = self
                    .badge
                    .image
                    .is_some()
                    .then(|| self.preview(SIDE * 1.25));
                col = col.child(div().w_full().child(image_part(
                    shown,
                    SIDE * 1.25,
                    self.image_failed,
                    Self::take_image,
                    cx,
                )));
            }
        }
        col
    }

    fn render_pick(&self, i: usize, p: &Pick, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(("folder-pick", i))
            .map(|d| ui::labelled(d, gpui::Role::CheckBox, p.name.clone()))
            .aria_toggled(ui::toggled(p.on))
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .cursor_pointer()
            .when(p.on, |d| d.bg(theme::fill_hover()))
            .child(ui::check_box(p.on))
            .child(p.face.draw())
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
                            .font_weight(FontWeight::MEDIUM)
                            .child(p.name.clone()),
                    )
                    .when(!p.about.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(p.about.clone()),
                        )
                    }),
            )
            // action: none, a choice in this dialog.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.picks[i].on = !this.picks[i].on;
                cx.notify();
            }))
    }

    fn render_name(&self, name: &Entity<TextInput>, cx: &mut Context<Self>) -> gpui::Div {
        let field = ui::field().flex_1().min_w_0().child(name.clone());
        // In New folder the icon is a button that opens its part.
        let face = (!self.picks.is_empty() || !self.icon_open).then(|| {
            div()
                .id("folder-form-icon")
                .map(|d| ui::labelled(d, gpui::Role::Button, t!("bots-folder-icon")))
                .aria_expanded(self.icon_open)
                .tooltip(ui::tip_text(t!("bots-folder-icon")))
                .map(ui::focusable)
                .relative()
                .flex_none()
                .rounded(ui::rad(ui::RADIUS))
                .cursor_pointer()
                .hover(|d| d.bg(theme::fill_hover()))
                .child(folder_face(&kept(&self.badge, &self.whose), 36.))
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .p(ui::sp(2.))
                        .rounded(ui::rad(4.))
                        .bg(theme::dialog())
                        .child(icon("pencil-edit02", 10.).text_color(theme::text_muted())),
                )
                // action: none, opens a part of this dialog.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.icon_open = !this.icon_open;
                    this.picking = None;
                    cx.notify();
                }))
        });
        labelled(
            t!("bots-new-name"),
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .children(face)
                .child(field),
        )
    }
}

impl Focusable for FolderForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.name {
            Some(name) => name.focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Render for FolderForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("folder-form-body")
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_y_scroll()
            .gap(ui::sp(16.))
            .px(ui::sp(16.))
            .pb(ui::sp(16.));
        if let Some(name) = self.name.clone() {
            body = body.child(self.render_name(&name, cx));
        }
        if self.icon_open {
            body = body.child(self.render_icon(cx));
        }
        if !self.picks.is_empty() && !self.icon_open {
            let mut rows = div()
                .id("folder-picks")
                .flex()
                .flex_col()
                .gap(ui::sp(2.))
                .max_h(px(300.))
                .overflow_y_scroll();
            for (i, p) in self.picks.iter().enumerate() {
                rows = rows.child(self.render_pick(i, p, cx));
            }
            body = body.child(labelled(t!("bots-folder-what"), rows)).child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!("bots-folder-tidy")),
            );
        }
        body = body.children(
            self.error
                .clone()
                .map(|e| div().ty(Type::Caption).text_color(theme::error()).child(e)),
        );
        ui::modal_panel("bot-folder-form", WIDTH, self.title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => cx.emit(FolderFormEvent::Dismissed),
                    "enter" => this.submit(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(56.))
                    .pl(ui::sp(16.))
                    .pr(ui::sp(12.))
                    .child(div().flex_1().ty(Type::Subtitle).child(self.title.clone()))
                    .child(
                        // action: none, closes this dialog.
                        ui::close_button("folder-form-close").on_click(cx.listener(
                            |_, _, _, cx| {
                                cx.emit(FolderFormEvent::Dismissed);
                            },
                        )),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(ui::sp(8.))
                    .px(ui::sp(16.))
                    .py(ui::sp(12.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .child(
                        ui::button(
                            "folder-form-cancel",
                            t!("dialog-cancel"),
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, closes this dialog.
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(FolderFormEvent::Dismissed);
                        })),
                    )
                    .child(
                        ui::button(
                            "folder-form-save",
                            self.save.clone(),
                            ButtonKind::Primary,
                            true,
                        )
                        // action: none, arranges the list of bots.
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}

impl Shell {
    /// New folder, with `with` picked for it, or folder `id`'s name and icon.
    pub(super) fn open_folder_form(
        &mut self,
        id: Option<u32>,
        with: Option<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = id.and_then(|id| self.folders.get(id)).cloned();
        let picks = match folder {
            Some(_) => Vec::new(),
            None => self.folder_picks(with.as_ref()),
        };
        let name = cx.new(|cx| {
            let mut i = TextInput::new(t!("bots-folder-name-hint"), cx).tab_stop();
            i.set_text(
                folder.as_ref().map(|f| f.name.clone()).unwrap_or_default(),
                cx,
            );
            i
        });
        let (title, save) = match &folder {
            Some(_) => (t!("bots-folder-edit"), t!("bots-auto-save")),
            None => (t!("bots-folder-new"), t!("bots-folder-create")),
        };
        let badge = folder.map(|f| f.badge).unwrap_or_default();
        let form = cx.new(|cx| {
            let sub = cx.subscribe(&name, |this: &mut FolderForm, _, ev, cx| match ev {
                InputEvent::Submit | InputEvent::SubmitAlt => this.submit(cx),
                InputEvent::Cancel => cx.emit(FolderFormEvent::Dismissed),
                _ => {
                    this.error = None;
                    cx.notify();
                }
            });
            FolderForm {
                title,
                save,
                whose: Whose::Folder,
                name: Some(name),
                picks,
                icon_open: id.is_some(),
                badge,
                image_failed: false,
                picking: None,
                error: None,
                focus: cx.focus_handle(),
                _sub: Some(sub),
            }
        });
        self.show_folder_form(form, window, cx, move |this, name, badge, entries, cx| {
            let made = this.edit_folders(cx, |all| match id {
                Some(id) => {
                    let name = folder::check_name(name)?.to_string();
                    let f = all.get_mut(id).ok_or_else(String::new)?;
                    (f.name, f.badge) = (name, badge.clone());
                    Ok(id)
                }
                None => all.add(name, badge.clone()),
            })?;
            for e in entries {
                this.move_row(e, &To::Into(made), cx);
            }
            Ok(())
        });
    }

    /// The icon of group `id`.
    pub(super) fn open_group_icon(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Face::Group(badge, of) = self.row_face(&Entry::Group(id)) else {
            return;
        };
        let form = cx.new(|cx| FolderForm {
            title: t!("bots-badge-group"),
            save: t!("bots-auto-save"),
            whose: Whose::Group(of),
            name: None,
            picks: Vec::new(),
            icon_open: true,
            badge,
            image_failed: false,
            picking: None,
            error: None,
            focus: cx.focus_handle(),
            _sub: None,
        });
        self.show_folder_form(form, window, cx, move |this, _, badge, _, cx| {
            this.edit_group(id, cx, |g| g.badge = badge.clone());
            Ok(())
        });
    }

    fn show_folder_form(
        &mut self,
        form: Entity<FolderForm>,
        window: &mut Window,
        cx: &mut Context<Self>,
        save: impl Fn(&mut Self, &str, &Badge, &[Entry], &mut Context<Self>) -> Result<(), String>
        + 'static,
    ) {
        let sub = cx.subscribe_in(&form, window, move |this, form, ev, window, cx| match ev {
            FolderFormEvent::Save {
                name,
                badge,
                entries,
            } => match save(this, name, badge, entries, cx) {
                Ok(()) => this.close_modal(window, cx),
                Err(why) => form.update(cx, |f, cx| {
                    f.error = Some(why.into());
                    cx.notify();
                }),
            },
            FolderFormEvent::Dismissed => this.close_modal(window, cx),
        });
        window.focus(&form.focus_handle(cx), cx);
        self.modal = Some((super::Modal::Session(form.into()), sub));
        cx.notify();
    }

    /// The rows that can go in a new folder, with `with` ticked and first.
    fn folder_picks(&self, with: Option<&Entry>) -> Vec<Pick> {
        let placed = self.placed_bots();
        let rows = placed.iter().flat_map(|p| match p.entry {
            Entry::Folder(_) => p.inside.iter().collect(),
            _ => vec![&p.entry],
        });
        let mut seen = HashSet::new();
        let first = with.into_iter().chain(rows).filter(|e| seen.insert(*e));
        first
            .map(|e| Pick {
                entry: e.clone(),
                name: self.row_name(e),
                about: self.row_about(e),
                face: self.row_face(e),
                on: with == Some(e),
            })
            .collect()
    }

    /// What a bot is for, or who is in a group.
    fn row_about(&self, entry: &Entry) -> SharedString {
        match entry {
            Entry::Bot(id) => match self.listed_bot(id) {
                Some(l) if !l.bot.active => t!("bots-row-off"),
                Some(l) => {
                    let line = l.bot.identity.lines().next().unwrap_or_default();
                    line.to_string().into()
                }
                None => SharedString::default(),
            },
            Entry::Group(id) => {
                let g = self.groups.list.iter().find(|g| g.id == *id);
                let names: Vec<String> = g
                    .map(|g| g.bots().map(|b| self.bot_name(b)).collect())
                    .unwrap_or_default();
                t!("bots-folder-group-of", names = names.join(", "))
            }
            Entry::Folder(_) => SharedString::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_folder_and_an_image_never_chosen_are_the_usual_ones() {
        let badge = |show, icon: &str, color: Option<&str>| Badge {
            show,
            icon: icon.into(),
            color: color.map(str::to_string),
            image: None,
        };
        let folder = |b: &Badge| kept(b, &Whose::Folder);
        assert!(folder(&badge(BadgeShow::Icon, "folder01", None)).is_usual());
        assert!(folder(&badge(BadgeShow::Image, "star", None)).is_usual());
        let blue = badge(BadgeShow::Icon, "folder01", Some("#6fb4ff"));
        assert_eq!(folder(&blue), blue);
        let gray = badge(BadgeShow::Icon, "folder01", None);
        let group = Whose::Group(Box::default());
        assert_eq!(kept(&gray, &group), gray);
    }
}
