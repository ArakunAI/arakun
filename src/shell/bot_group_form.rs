//! New group and a group's settings: which bots work together, and which of
//! them the person talks with.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::Shell;
use super::bot_automation_form::labelled;
use super::bot_form::works_on;
use super::bot_look::avatar;
use crate::bots::group::{Group, MAX_WORK, NAME_MAX};
use crate::bots::{Bot, store};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

const WIDTH: f32 = 480.;
/// The caps on the work of one request to choose from.
const CAPS: [u16; 3] = [6, MAX_WORK, 24];

/// A bot that can be in the group.
struct Pick {
    bot: Bot,
    on: bool,
    /// The other group it is in.
    taken: Option<String>,
}

pub(super) enum GroupFormEvent {
    Save(Filled),
    /// Of a bot in it, by id.
    Settings(String),
    Delete,
    Dismissed,
}

pub(super) struct Filled {
    name: String,
    leader: String,
    members: Vec<String>,
    max_work: u16,
}

pub(super) struct GroupForm {
    editing: bool,
    picks: Vec<Pick>,
    leader: Option<String>,
    /// Something was changed: opening a bot's settings would lose it.
    touched: bool,
    max_work: u16,
    name: Entity<TextInput>,
    error: Option<SharedString>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<GroupFormEvent> for GroupForm {}

/// What a group goes by until the person names it, the leader first.
fn suggested(names: &[&str]) -> String {
    let name = match names {
        [] => return String::new(),
        [one] => one.to_string(),
        [a, b] => format!("{a} & {b}"),
        [a, b, c] => format!("{a}, {b} & {c}"),
        [a, b, rest @ ..] => t!("bots-group-name-more", a = *a, b = *b, count = rest.len()).into(),
    };
    name.chars().take(NAME_MAX).collect()
}

impl GroupForm {
    fn new(group: Option<&Group>, picks: Vec<Pick>, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut i = TextInput::new(t!("bots-group-name-placeholder"), cx).tab_stop();
            i.set_text(group.map(|g| g.name.clone()).unwrap_or_default(), cx);
            i
        });
        let sub = cx.subscribe(&name, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit | InputEvent::SubmitAlt => this.submit(cx),
            InputEvent::Cancel => cx.emit(GroupFormEvent::Dismissed),
            InputEvent::Changed => this.changed(cx),
            _ => {}
        });
        let first = picks.iter().find(|p| p.on).map(|p| p.bot.id.clone());
        GroupForm {
            editing: group.is_some(),
            picks,
            leader: group.map(|g| g.leader.clone()).or(first),
            touched: false,
            max_work: group.map_or(MAX_WORK, |g| g.max_work),
            name,
            error: None,
            focus: cx.focus_handle(),
            _sub: sub,
        }
    }

    /// The bots picked, the one that leads first.
    fn chosen(&self) -> Vec<&Bot> {
        let mut all: Vec<&Bot> = self.picks.iter().filter(|p| p.on).map(|p| &p.bot).collect();
        all.sort_by_key(|b| Some(&b.id) != self.leader.as_ref());
        all
    }

    fn suggestion(&self) -> String {
        let names: Vec<&str> = self.chosen().iter().map(|b| b.name.as_str()).collect();
        suggested(&names)
    }

    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        let p = &mut self.picks[i];
        if p.taken.is_some() {
            return;
        }
        p.on = !p.on;
        // The first one picked leads until the person says another.
        let there = |id: &String| self.picks.iter().any(|p| p.on && p.bot.id == *id);
        if !self.leader.as_ref().is_some_and(there) {
            let first = self.picks.iter().find(|p| p.on);
            self.leader = first.map(|p| p.bot.id.clone());
        }
        self.changed(cx);
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.touched = true;
        self.error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        let Some(leader) = self.leader.clone().filter(|_| chosen.len() > 1) else {
            return;
        };
        let members = chosen.iter().skip(1).map(|b| b.id.clone()).collect();
        let typed = self.name.read(cx).text().trim().to_string();
        let name = if typed.is_empty() {
            self.suggestion()
        } else {
            typed
        };
        cx.emit(GroupFormEvent::Save(Filled {
            name,
            leader,
            members,
            max_work: self.max_work,
        }));
    }

    fn render_pick(&self, i: usize, p: &Pick, cx: &mut Context<Self>) -> impl IntoElement {
        let about = match &p.taken {
            Some(group) => t!("bots-group-taken", group = group.as_str()),
            // Each on its own agent and model, whoever leads.
            None => works_on(&p.bot.agent).into(),
        };
        div()
            .flex()
            .items_center()
            .pr(ui::sp(8.))
            .rounded(ui::rad(8.))
            .when(p.on, |d| d.bg(theme::fill_hover()))
            .when(p.taken.is_some(), |d| d.opacity(0.5))
            .child(
                div()
                    .id(("group-pick", i))
                    .map(|d| ui::labelled(d, gpui::Role::CheckBox, p.bot.name.clone()))
                    .aria_toggled(ui::toggled(p.on))
                    .map(ui::focusable)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(ui::sp(8.))
                    .pl(ui::sp(8.))
                    .py(ui::sp(6.))
                    .when(p.taken.is_none(), |d| d.cursor_pointer())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .rounded(ui::rad(4.))
                            .border_1()
                            .border_color(theme::border_strong())
                            .when(p.on, |d| {
                                d.bg(theme::content())
                                    .child(icon("tick02", 12.).text_color(theme::background()))
                            }),
                    )
                    .child(avatar(&p.bot.picture, 24.))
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
                                    .child(p.bot.name.clone()),
                            )
                            .when(!about.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .ty(Type::Caption)
                                        .text_color(theme::text_subtle())
                                        .child(about),
                                )
                            }),
                    )
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(i, cx))),
            )
            .when(self.editing && !self.touched && p.on, |d| {
                let id = p.bot.id.clone();
                let name = t!("bots-group-bot-settings", bot = p.bot.name.as_str());
                d.child(
                    ui::icon_button(("group-pick-settings", i), "settings01", 14., name)
                        // action: none, the same as the bot's own menu.
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(GroupFormEvent::Settings(id.clone()));
                        })),
                )
            })
    }

    /// Which of the bots picked leads. They stay in the order of the list, so
    /// a choice moves nothing.
    fn render_leads(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut row = div().flex().flex_wrap().gap(ui::sp(6.));
        for (i, p) in self.picks.iter().enumerate().filter(|(_, p)| p.on) {
            let leads = self.leader.as_ref() == Some(&p.bot.id);
            let id = p.bot.id.clone();
            row = row.child(
                div()
                    .id(("group-leads", i))
                    .map(|d| ui::labelled(d, gpui::Role::RadioButton, p.bot.name.clone()))
                    .aria_toggled(ui::toggled(leads))
                    .map(ui::focusable)
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .h(px(ui::BUTTON_H))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(8.))
                    .border_1()
                    .cursor_pointer()
                    .ty(Type::Label)
                    .when(leads, |d| {
                        d.bg(theme::fill_selected())
                            .border_color(theme::border_strong())
                            .text_color(theme::content())
                    })
                    .when(!leads, |d| {
                        d.border_color(theme::border())
                            .text_color(theme::text_subtle())
                            .hover(|d| d.text_color(theme::content()))
                    })
                    .child(avatar(&p.bot.picture, 16.))
                    .child(p.bot.name.clone())
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.leader = Some(id.clone());
                        this.changed(cx);
                    })),
            );
        }
        row
    }
}

impl Focusable for GroupForm {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.name.focus_handle(cx)
    }
}

impl Render for GroupForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.editing {
            t!("bots-group-settings")
        } else {
            t!("bots-group-new")
        };
        let enough = self.chosen().len() > 1;
        let leader = self.chosen().first().map(|b| b.name.clone());
        let line: SharedString = match leader.filter(|_| enough) {
            Some(bot) => t!("bots-group-how", bot = bot),
            None => t!("bots-group-pick-two"),
        };
        let mut rows = div()
            .id("group-picks")
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .max_h(px(300.))
            .overflow_y_scroll();
        for (i, p) in self.picks.iter().enumerate() {
            rows = rows.child(self.render_pick(i, p, cx));
        }
        let mut caps = ui::segmented().self_start();
        for (i, n) in CAPS.into_iter().enumerate() {
            caps = caps.child(
                ui::segment(("group-cap", i), None, n.to_string(), self.max_work == n)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.max_work = n;
                        this.changed(cx);
                    })),
            );
        }
        let quiet = |text: SharedString| {
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(text)
        };
        let hint = self.suggestion();
        let typed = !self.name.read(cx).text().trim().is_empty();
        let save = if self.editing {
            t!("bots-auto-save")
        } else {
            t!("bots-group-create")
        };
        ui::modal_panel("bot-group-form", WIDTH, title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    cx.stop_propagation();
                    cx.emit(GroupFormEvent::Dismissed);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(56.))
                    .pl(ui::sp(16.))
                    .pr(ui::sp(12.))
                    .child(div().flex_1().ty(Type::Subtitle).child(title))
                    .child(
                        // action: none, closes this dialog.
                        ui::close_button("group-form-close").on_click(cx.listener(
                            |_, _, _, cx| {
                                cx.emit(GroupFormEvent::Dismissed);
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .px(ui::sp(16.))
                    .pb(ui::sp(16.))
                    .child(labelled(
                        t!("bots-new-name"),
                        div()
                            .flex()
                            .flex_col()
                            .gap(ui::sp(4.))
                            .child(ui::field().child(self.name.clone()))
                            .when(!typed && !hint.is_empty(), |d| {
                                d.child(quiet(t!("bots-group-named", name = hint)))
                            }),
                    ))
                    .child(labelled(t!("bots-group-who"), rows))
                    .when(!enough, |d| d.child(quiet(line.clone())))
                    .when(enough, |d| {
                        d.child(labelled(
                            t!("bots-group-who-leads"),
                            div()
                                .flex()
                                .flex_col()
                                .gap(ui::sp(6.))
                                .child(self.render_leads(cx))
                                .child(quiet(line)),
                        ))
                    })
                    .child(labelled(
                        t!("bots-group-cap"),
                        div()
                            .flex()
                            .flex_col()
                            .gap(ui::sp(6.))
                            .child(caps)
                            .child(quiet(t!("bots-group-cap-line"))),
                    ))
                    .children(
                        self.error
                            .clone()
                            .map(|e| div().ty(Type::Caption).text_color(theme::error()).child(e)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .px(ui::sp(16.))
                    .py(ui::sp(12.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .when(self.editing, |d| {
                        d.child(
                            ui::button(
                                "group-form-delete",
                                t!("bots-menu-break-up"),
                                ButtonKind::Ghost,
                                true,
                            )
                            // action: none, the same as `arakun bot group delete`.
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(GroupFormEvent::Delete);
                            })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        ui::button(
                            "group-form-cancel",
                            t!("dialog-cancel"),
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, closes this dialog.
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(GroupFormEvent::Dismissed);
                        })),
                    )
                    .child(
                        ui::button("group-form-save", save, ButtonKind::Primary, enough)
                            // action: none, the same as `arakun bot group new` and `set`.
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}

impl Shell {
    /// Opens New group, or the settings of group `id`.
    pub(super) fn open_group_form(
        &mut self,
        id: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_group_form_with(id, None, window, cx);
    }

    /// The same, with `bot` picked for a new group.
    pub(super) fn open_group_form_with(
        &mut self,
        id: Option<u32>,
        bot: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_goes_in = None;
        let group = id.and_then(|id| self.groups.list.iter().find(|g| g.id == id));
        let group = group.cloned();
        let picks = self
            .bots
            .iter()
            .map(|l| {
                let other = self.groups.of(&l.bot.id).filter(|g| Some(g.id) != id);
                Pick {
                    bot: l.bot.clone(),
                    on: group.as_ref().is_some_and(|g| g.has(&l.bot.id))
                        || bot == Some(l.bot.id.as_str()),
                    taken: other.map(|g| g.name.clone()),
                }
            })
            .collect();
        let form = cx.new(|cx| GroupForm::new(group.as_ref(), picks, cx));
        let focus = form.focus_handle(cx);
        let sub = cx.subscribe_in(&form, window, move |this, form, ev, window, cx| match ev {
            GroupFormEvent::Save(f) => {
                let bots = store::list(&store::root());
                let now = crate::model::unix_now();
                let done = this.edit_groups(cx, |all| {
                    let id = all.put(id, &f.name, &f.leader, &f.members, &bots, now)?;
                    if let Some(g) = all.get_mut(id) {
                        g.max_work = f.max_work;
                    }
                    Ok(id)
                });
                match done {
                    Ok(saved) => {
                        this.close_modal(window, cx);
                        if id.is_none() {
                            this.group_takes_place(saved, cx);
                        }
                        this.group_changed(saved, id.is_none(), window, cx);
                    }
                    Err(why) => form.update(cx, |f, cx| {
                        f.error = Some(why.into());
                        cx.notify();
                    }),
                }
            }
            GroupFormEvent::Delete => {
                this.close_modal(window, cx);
                if let Some(id) = id {
                    this.ask_break_up(id, window, cx);
                }
            }
            GroupFormEvent::Settings(bot) => {
                this.close_modal(window, cx);
                this.open_bot_settings(bot, window, cx);
            }
            GroupFormEvent::Dismissed => this.close_modal(window, cx),
        });
        self.modal = Some((super::Modal::Session(form.into()), sub));
        window.focus(&focus, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_goes_by_its_bots_until_it_has_a_name() {
        assert_eq!(suggested(&["Fern", "Moss"]), "Fern & Moss");
        assert_eq!(suggested(&["Fern", "Moss", "Ivy"]), "Fern, Moss & Ivy");
        assert_eq!(suggested(&["A", "B", "C", "D", "E"]), "A, B & 3 more");
        let long = "x".repeat(60);
        assert_eq!(suggested(&[&long, &long]).chars().count(), NAME_MAX);
    }
}
