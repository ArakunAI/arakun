//! The dialog that makes or changes a profile: its name and its projects.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::{Modal, Shell};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

enum ProfileEditorEvent {
    Save(String, Vec<PathBuf>),
    Dismissed,
}

/// A project to tick in a dialog.
pub(super) struct Choice {
    pub(super) path: PathBuf,
    name: SharedString,
    icon: u64,
    image: Option<PathBuf>,
    logo: u32,
    /// The other profile it is in, which it would leave.
    from: Option<SharedString>,
}

struct ProfileEditor {
    new: bool,
    input: Entity<TextInput>,
    choices: Vec<Choice>,
    /// In the order picked: the first gives the profile its icon.
    picked: Vec<PathBuf>,
    _sub: Subscription,
}

impl EventEmitter<ProfileEditorEvent> for ProfileEditor {}

impl ProfileEditor {
    fn name(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_string()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.name(cx);
        if !name.is_empty() {
            cx.emit(ProfileEditorEvent::Save(name, self.picked.clone()));
        }
    }

    fn render_choice(&self, i: usize, c: &Choice, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.picked.contains(&c.path);
        let path = c.path.clone();
        c.tick_row(i, on)
            // action: none, a choice in this dialog's draft.
            .on_click(cx.listener(move |this, _, _, cx| {
                if on {
                    this.picked.retain(|p| *p != path);
                } else {
                    this.picked.push(path.clone());
                }
                cx.notify();
            }))
    }
}

impl Choice {
    /// Its row, ticked when `on`.
    pub(super) fn tick_row(&self, i: usize, on: bool) -> gpui::Stateful<gpui::Div> {
        let c = self;
        let color: Hsla = gpui::rgb(c.logo).into();
        div()
            .id(("profile-choice", i))
            .role(gpui::Role::CheckBox)
            .aria_label(c.name.clone())
            .aria_toggled(ui::toggled(on))
            .map(ui::focusable)
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::MENU_ROW_H))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS))
            .cursor_pointer()
            .hover(|s| s.bg(theme::fill_hover()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .child(ui::project_badge(c.image.as_deref(), c.icon, 1.5, color)),
            )
            .child(
                ui::text(
                    Type::Body,
                    if on {
                        theme::text()
                    } else {
                        theme::text_muted()
                    },
                    c.name.clone(),
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .when_some(c.from.clone().filter(|_| !on), |d, from| {
                d.child(ui::text(Type::Caption, theme::text_faint(), from).flex_none())
            })
            .child(div().flex_none().size(px(14.)).when(on, |d| {
                d.child(icon("tick02", 14.).text_color(theme::text()))
            }))
    }
}

impl Focusable for ProfileEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for ProfileEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.new {
            t!("profiles-new")
        } else {
            t!("profiles-edit")
        };
        let rows: Vec<_> = self
            .choices
            .iter()
            .enumerate()
            .map(|(i, c)| self.render_choice(i, c, cx).into_any_element())
            .collect();
        let ready = !self.name(cx).is_empty();
        ui::modal_panel("profile-editor", 420., title.clone())
            .child(ui::modal_header(
                title,
                None,
                ui::close_button("profile-editor-close")
                    // action: none, closes this dialog.
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ProfileEditorEvent::Dismissed))),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .p(ui::sp(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(ui::INPUT_H))
                            .px(ui::sp(8.))
                            .rounded(ui::rad(ui::RADIUS))
                            .border_1()
                            .border_color(theme::border_strong())
                            .bg(theme::background())
                            .ty(Type::Body)
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(ui::sp(6.))
                            .child(ui::text(
                                Type::Label,
                                theme::text_subtle(),
                                t!("profiles-pick"),
                            ))
                            .child(
                                div()
                                    .id("profile-choices")
                                    .flex()
                                    .flex_col()
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .children(rows),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(ui::sp(8.))
                            .child(
                                ui::button(
                                    "profile-editor-cancel",
                                    t!("session-cancel"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                // action: none, closes this dialog.
                                .on_click(
                                    cx.listener(|_, _, _, cx| {
                                        cx.emit(ProfileEditorEvent::Dismissed)
                                    }),
                                ),
                            )
                            .child(
                                ui::button(
                                    "profile-editor-save",
                                    if self.new {
                                        t!("profiles-create")
                                    } else {
                                        t!("profiles-save")
                                    },
                                    ButtonKind::Primary,
                                    ready,
                                )
                                // action: none, keeps this dialog's draft.
                                .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                            ),
                    ),
            )
    }
}

impl Shell {
    /// The projects a profile can hold, to tick. Each says the profile it
    /// would leave, unless that is `own`.
    pub(super) fn profile_choices(&self, own: Option<&str>) -> Vec<Choice> {
        let chats = crate::model::chats_root();
        self.projects
            .iter()
            .filter(|p| p.path != chats && !super::is_bot_folder(&p.path))
            .map(|p| Choice {
                path: p.path.clone(),
                name: p.name.clone(),
                icon: p.icon,
                image: p.icon_file().map(|f| f.to_path_buf()),
                logo: p.logo,
                from: self
                    .profiles
                    .of(&p.path)
                    .filter(|o| Some(&*o.id) != own)
                    .map(|o| o.name.clone().into()),
            })
            .collect()
    }

    /// Opens the dialog for profile `id`, or for a new one with `picked` in it.
    pub(super) fn open_profile_editor(
        &mut self,
        id: Option<&str>,
        picked: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let profile = id.and_then(|id| self.profiles.get(id)).cloned();
        let id = profile.as_ref().map(|p| p.id.clone());
        let choices = self.profile_choices(id.as_deref());
        let dialog = cx.new(|cx: &mut Context<ProfileEditor>| {
            let input = cx.new(|cx| {
                let mut i = TextInput::new(t!("profiles-name"), cx);
                if let Some(p) = &profile {
                    i.set_text(p.name.clone(), cx);
                    i.select_all_text(cx);
                }
                i
            });
            let sub = cx.subscribe(&input, |this: &mut ProfileEditor, _, ev, cx| match ev {
                InputEvent::Submit => this.save(cx),
                InputEvent::Cancel => cx.emit(ProfileEditorEvent::Dismissed),
                InputEvent::Changed => cx.notify(),
                _ => {}
            });
            window.focus(&input.focus_handle(cx), cx);
            ProfileEditor {
                new: profile.is_none(),
                input,
                choices,
                picked: profile.map_or(picked, |p| p.projects),
                _sub: sub,
            }
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &ProfileEditorEvent, window, cx| {
                if let ProfileEditorEvent::Save(name, projects) = ev {
                    let made = this.profiles.put(id.as_deref(), name, projects.clone());
                    // A new one opens; an edited one leaves the sidebar as it is.
                    if id.is_none() {
                        this.show_profile(Some(&made), cx);
                    } else {
                        this.profiles.save();
                    }
                }
                this.close_modal(window, cx);
            },
        );
        self.modal = Some((Modal::Session(dialog.into()), sub));
        cx.notify();
    }
}
