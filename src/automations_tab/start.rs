//! How a new automation starts: a sentence, a template or nothing. The empty
//! tab offers the same.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px,
};

use crate::automation::sentence::{self, Draft};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::hover_fill;
use crate::ui::{self, ButtonKind, Type, icon, motion};

use super::editor::labelled_field;
use super::form::Form;
use super::templates::{TEMPLATES, Template};
use super::{AutomationsTab, ProjectInfo, Then, now};

/// How the sentence in "Describe it" was read.
#[derive(Default)]
pub(super) enum Reading {
    #[default]
    Nothing,
    /// It filled in the fields.
    Done,
    /// Arakun can't read it by itself. Enter again has Claude read it.
    Offered,
    /// Claude reads it, until the task is dropped.
    Asked(#[allow(dead_code)] Task<()>),
    /// Why Claude could not.
    Failed(String),
}

impl AutomationsTab {
    pub(super) fn on_describe(
        &mut self,
        _: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Changed => {
                // Another sentence: what was read or asked is about the old one.
                self.reading = Reading::Nothing;
                cx.notify();
            }
            InputEvent::Submit | InputEvent::SubmitAlt => self.read_sentence(window, cx),
            InputEvent::Complete => window.focus_next(cx),
            InputEvent::Cancel => self.on_escape(window, cx),
            InputEvent::Up | InputEvent::Down => {}
        }
    }

    /// Reads the sentence here, and only on a second Enter with Claude.
    fn read_sentence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.describe.read(cx).text().trim().to_string();
        if text.is_empty() || matches!(self.reading, Reading::Asked(_)) {
            return;
        }
        let repo = self.sentence_project().and_then(|p| p.repo.clone());
        if let Some(draft) = sentence::parse(&text, repo.as_deref(), &self.around.sessions) {
            self.fill_in(&draft, window, cx);
        } else if matches!(self.reading, Reading::Offered) {
            self.ask_claude(text, repo, window, cx);
        } else {
            self.reading = Reading::Offered;
        }
        cx.notify();
    }

    /// The project the fields are for, or a new automation's.
    fn sentence_project(&self) -> Option<&ProjectInfo> {
        let editing = self.editor.as_ref().map(|e| e.form.project.clone());
        match editing {
            Some(project) => self.project(project.as_deref()),
            None => self.new_project(),
        }
    }

    fn fill_in(&mut self, draft: &Draft, window: &mut Window, cx: &mut Context<Self>) {
        let project = self.sentence_project().map(|p| p.path.clone());
        let form = Form::from_draft(draft, project.as_deref(), now());
        self.open_described(form, window, cx);
        self.reading = Reading::Done;
        self.focus(window, cx);
    }

    fn ask_claude(
        &mut self,
        text: String,
        repo: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sessions = self.around.sessions.clone();
        let titles = sessions.iter().map(|(_, title)| title.clone()).collect();
        self.reading = Reading::Asked(cx.spawn_in(window, async move |this, cx| {
            // Held here: when typing or leaving drops this task, it stops.
            let (rx, _job) = crate::palette::answer::start_rule(text, titles);
            let read = cx
                .background_spawn(crate::guard::task(async move {
                    // l10n: shown only if the thread that reads it is gone.
                    rx.recv().unwrap_or_else(|_| Err("stopped".into()))
                }))
                .await;
            let read = read.and_then(|v| sentence::from_json(&v, repo.as_deref(), &sessions));
            let _ = this.update_in(cx, |this, window, cx| {
                match read {
                    Ok(draft) => this.fill_in(&draft, window, cx),
                    Err(why) => this.reading = Reading::Failed(why),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn describe_field(&self, cx: &mut Context<Self>) -> gpui::Div {
        let hint = |text| ui::text(Type::Caption, theme::text_subtle(), text).into_any_element();
        let below = match &self.reading {
            Reading::Nothing if self.editor.is_some() => None,
            Reading::Nothing => Some(hint(t!("automations-describe-hint"))),
            Reading::Done => Some(hint(t!("automations-describe-read"))),
            Reading::Failed(why) => Some(
                ui::text(
                    Type::Caption,
                    theme::attention().into(),
                    t!("palette-note-not-a-rule", error = why.clone()),
                )
                .into_any_element(),
            ),
            Reading::Offered => Some(self.offer(cx)),
            Reading::Asked(_) => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(ui::spinner(12., theme::text_subtle()))
                    .child(hint(t!("palette-automation-reading-sub")))
                    .into_any_element(),
            ),
        };
        labelled_field(
            t!("automations-describe"),
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .child(
                    ui::field()
                        .child(icon("sparkles", 14.).text_color(theme::text_subtle()))
                        .child(div().flex_1().min_w_0().child(self.describe.clone())),
                )
                .children(below),
        )
    }

    /// The palette's offer: nothing leaves the computer before a yes.
    fn offer(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = t!("palette-automation-offer");
        let card = div()
            .id("automations-offer")
            .map(|d| ui::labelled(d, Role::Button, name.clone()))
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .cursor_pointer()
            .map(ui::focusable)
            .child(hover_fill(
                motion::Fills::hover(theme::fill_hover()),
                ui::rad(ui::RADIUS_LG),
            ))
            .child(icon("sparkles", 14.).text_color(theme::text_muted()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::sp(2.))
                    .child(ui::text(Type::Label, theme::content(), name))
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("palette-automation-offer-sub"),
                    )),
            )
            .child(ui::shortcut(&["Enter"]))
            // action: none, it reads the sentence of this form.
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&gpui::Focusable::focus_handle(&this.describe, cx), cx);
                this.read_sentence(window, cx);
            }));
        motion::enter(
            card,
            "automations-offer-in",
            motion::From::Above,
            6.,
            motion::FAST,
        )
        .into_any_element()
    }

    pub(super) fn render_start(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(24.))
            .child(ui::page_title(t!("automations-new-title"), None))
            .children(self.question(cx))
            .child(self.describe_field(cx).w_full().max_w(px(640.)))
            .child(labelled_field(
                t!("automations-or-template"),
                self.templates(cx),
            ))
            .child(
                div().flex().child(
                    ui::button(
                        "automations-start-empty",
                        t!("automations-start-empty"),
                        ButtonKind::Outline,
                        true,
                    )
                    // action: none, it opens the form in this tab.
                    .on_click(cx.listener(|this, _, window, cx| {
                        let project = this.new_project().map(|p| p.path.clone());
                        this.open_form(Form::empty(project.as_deref(), now()), window, cx);
                        this.focus(window, cx);
                    })),
                ),
            )
            .into_any_element()
    }

    pub(super) fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let new = ui::button_with(
            "automations-new-first",
            Some("add01"),
            t!("automations-new"),
            ButtonKind::Primary,
            true,
        )
        // action: none, it opens the form in this tab.
        .on_click(cx.listener(|this, _, window, cx| {
            this.leave_now(Then::New, cx);
            this.focus(window, cx);
        }));
        div()
            .id("automations-empty")
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(1028.))
                    .mx_auto()
                    .p(ui::sp(ui::PAGE_PAD))
                    .child(ui::empty_state(
                        "flash",
                        &t!("automations-empty-title"),
                        &t!("automations-empty-about"),
                        Some(new.into_any_element()),
                    ))
                    .child(labelled_field(
                        t!("automations-field-template"),
                        self.templates(cx),
                    )),
            )
            .into_any_element()
    }

    fn templates(&self, cx: &mut Context<Self>) -> gpui::Div {
        let nowhere = ProjectInfo {
            path: Default::default(),
            name: SharedString::default(),
            repo: None,
            check: None,
            envs: Vec::new(),
        };
        let project = self.new_project().cloned().unwrap_or(nowhere);
        // As many side by side as fit, each as wide as the others.
        let columns = match self.width.get() {
            w if w < 480. => 1,
            w if w < 820. => 2,
            w if w < 1100. || !self.rows.is_empty() => 3,
            _ => 4,
        };
        div()
            .grid()
            .grid_cols(columns)
            .gap(ui::sp(12.))
            .children(TEMPLATES.iter().map(|t| self.template(t, &project, cx)))
    }

    fn template(
        &self,
        t: &'static Template,
        project: &ProjectInfo,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let a = t.automation(project);
        let trigger = a.trigger.describe();
        let lead = a.steps.first().map_or("flash", |s| s.icon());
        div()
            .id(SharedString::from(format!("automations-template-{}", t.id)))
            .map(|d| {
                let name = format!("{}, {trigger}, {}", t.name, t.about);
                ui::labelled(d, Role::Button, name)
            })
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .cursor_pointer()
            .map(ui::focusable)
            .child(hover_fill(
                motion::Fills::hover(theme::fill_hover()),
                ui::rad(ui::RADIUS_LG),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(icon(lead, 14.).text_color(theme::text_muted()))
                    .child(
                        ui::text(Type::Body, theme::content(), t.name.get())
                            .min_w_0()
                            .font_weight(gpui::FontWeight::MEDIUM),
                    ),
            )
            .child(ui::text(Type::Caption, theme::text_muted(), trigger))
            .child(ui::text(Type::Caption, theme::text_subtle(), t.about.get()))
            // action: none, it opens the form in this tab.
            .on_click(cx.listener(move |this, _, window, cx| this.start_from(t, window, cx)))
            .into_any_element()
    }

    fn start_from(&mut self, t: &Template, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.new_project().cloned() else {
            // Without a project the form still says what it needs.
            return self.open_form(Form::empty(None, now()), window, cx);
        };
        let form = Form::from_template(&t.automation(&project), now());
        self.open_form(form, window, cx);
        self.focus(window, cx);
    }
}
