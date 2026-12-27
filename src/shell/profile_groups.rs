//! The dialog that suggests profiles for the projects in none, grouped by
//! GitHub owner or by folder. Each name can change and each project can stay
//! out before they are made.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::profile_editor::Choice;
use super::{Modal, Shell};
use crate::input::{InputEvent, TextInput};
use crate::profiles::Group;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _};

enum ProfileGroupsEvent {
    Create(Vec<Group>),
    Dismissed,
}

struct Draft {
    name: Entity<TextInput>,
    choices: Vec<Choice>,
}

struct ProfileGroups {
    drafts: Vec<Draft>,
    left_out: HashSet<PathBuf>,
    focus: FocusHandle,
}

impl EventEmitter<ProfileGroupsEvent> for ProfileGroups {}

impl ProfileGroups {
    /// The profiles to make: those with a name and a project.
    fn groups(&self, cx: &App) -> Vec<Group> {
        self.drafts
            .iter()
            .map(|d| Group {
                name: d.name.read(cx).text().trim().to_string(),
                projects: d
                    .choices
                    .iter()
                    .filter(|c| !self.left_out.contains(&c.path))
                    .map(|c| c.path.clone())
                    .collect(),
            })
            .filter(|g| !g.name.is_empty() && !g.projects.is_empty())
            .collect()
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        let groups = self.groups(cx);
        if !groups.is_empty() {
            cx.emit(ProfileGroupsEvent::Create(groups));
        }
    }

    fn render_draft(&self, first: usize, d: &Draft, cx: &mut Context<Self>) -> AnyElement {
        let rows: Vec<_> = d
            .choices
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let on = !self.left_out.contains(&c.path);
                let path = c.path.clone();
                c.tick_row(first + i, on)
                    // action: none, a choice in this dialog's draft.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.left_out.remove(&path) {
                            this.left_out.insert(path.clone());
                        }
                        cx.notify();
                    }))
            })
            .collect();
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(ui::sp(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(ui::INPUT_H))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::background())
                    .ty(Type::Body)
                    .child(d.name.clone()),
            )
            .children(rows)
            .into_any_element()
    }
}

impl Focusable for ProfileGroups {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProfileGroups {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = t!("profiles-suggest-title");
        let count = self.groups(cx).len();
        let empty = self.drafts.is_empty();
        let mut first = 0;
        let mut drafts = Vec::new();
        for d in &self.drafts {
            drafts.push(self.render_draft(first, d, cx));
            first += d.choices.len();
        }
        ui::modal_panel("profile-groups", 440., title.clone())
            .track_focus(&self.focus)
            .child(ui::modal_header(
                title,
                (!empty).then(|| t!("profiles-suggest-why")),
                ui::close_button("profile-groups-close")
                    // action: none, closes this dialog.
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ProfileGroupsEvent::Dismissed))),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .p(ui::sp(16.))
                    .map(|d| {
                        if empty {
                            return d.child(ui::text(
                                Type::Body,
                                theme::text_subtle(),
                                t!("profiles-suggest-none"),
                            ));
                        }
                        d.child(
                            div()
                                .id("profile-groups-list")
                                .flex()
                                .flex_col()
                                .gap(ui::sp(16.))
                                .max_h(px(440.))
                                .overflow_y_scroll()
                                .children(drafts),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(ui::sp(8.))
                            .child(
                                ui::button(
                                    "profile-groups-cancel",
                                    t!("session-cancel"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                // action: none, closes this dialog.
                                .on_click(
                                    cx.listener(|_, _, _, cx| {
                                        cx.emit(ProfileGroupsEvent::Dismissed)
                                    }),
                                ),
                            )
                            .when(!empty, |d| {
                                d.child(
                                    ui::button(
                                        "profile-groups-create",
                                        t!("profiles-suggest-create", count = count),
                                        ButtonKind::Primary,
                                        count > 0,
                                    )
                                    // action: none, keeps this dialog's draft.
                                    .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                                )
                            }),
                    ),
            )
    }
}

impl Shell {
    /// Reads who owns the projects in no profile, then opens the dialog with
    /// the profiles that suggests.
    pub(super) fn suggest_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
        let paths: Vec<PathBuf> = self
            .profile_choices(None)
            .into_iter()
            .map(|c| c.path)
            .filter(|p| self.profiles.of(p).is_none())
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let groups = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    let owned = paths
                        .into_iter()
                        .map(|p| {
                            let owner = super::palette::repo_slug(&p)
                                .and_then(|s| Some(s.split_once('/')?.0.to_string()));
                            (p, owner)
                        })
                        .collect();
                    crate::profiles::suggest(owned)
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                // Another dialog came up while git answered.
                if this.modal.is_none() {
                    this.open_profile_groups(groups, window, cx);
                }
            });
        })
        .detach();
    }

    fn open_profile_groups(
        &mut self,
        groups: Vec<Group>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut choices = self.profile_choices(None);
        let dialog = cx.new(|cx: &mut Context<ProfileGroups>| {
            let drafts = groups
                .into_iter()
                .map(|g| {
                    let (own, rest) = std::mem::take(&mut choices)
                        .into_iter()
                        .partition(|c| g.projects.contains(&c.path));
                    choices = rest;
                    let name = cx.new(|cx| {
                        let mut i = TextInput::new(t!("profiles-name"), cx);
                        i.set_text(g.name, cx);
                        i
                    });
                    cx.subscribe(&name, |this: &mut ProfileGroups, _, ev, cx| match ev {
                        InputEvent::Submit => this.create(cx),
                        InputEvent::Cancel => cx.emit(ProfileGroupsEvent::Dismissed),
                        InputEvent::Changed => cx.notify(),
                        _ => {}
                    })
                    .detach();
                    Draft { name, choices: own }
                })
                .collect();
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            ProfileGroups {
                drafts,
                left_out: HashSet::new(),
                focus,
            }
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, _, ev: &ProfileGroupsEvent, window, cx| {
                if let ProfileGroupsEvent::Create(groups) = ev {
                    for g in groups {
                        this.profiles.fill(&g.name, g.projects.clone());
                    }
                    this.show_profile(None, cx);
                }
                this.close_modal(window, cx);
            },
        );
        self.modal = Some((Modal::Session(dialog.into()), sub));
        cx.notify();
    }
}
