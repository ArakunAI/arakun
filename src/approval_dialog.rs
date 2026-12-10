//! The dialog that asks a person to allow what a command asked for, such as
//! `arakun marketplace remove`. Arakun can't tell which process sent a
//! command, only the folder it ran in, so the window asks the person, and
//! names that environment.

use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div,
};

use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _};

/// How long a command waits for the answer before it fails.
pub const WAIT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allow,
    /// Keep, Escape, the close button or the backdrop.
    Keep,
    /// Nobody answered within [`WAIT`].
    TimedOut,
}

/// The dialog was answered: the window closes it.
pub struct Answered;

pub struct ApprovalDialog {
    focus: FocusHandle,
    /// What the command asks for, as a sentence.
    asks: SharedString,
    /// The environment the command ran in.
    from: SharedString,
    /// The words on the button that allows it, such as "Remove".
    allow: SharedString,
    answer: Option<oneshot::Sender<Answer>>,
}

impl EventEmitter<Answered> for ApprovalDialog {}

impl ApprovalDialog {
    pub fn new(
        asks: impl Into<SharedString>,
        from: impl Into<SharedString>,
        allow: impl Into<SharedString>,
        answer: oneshot::Sender<Answer>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            asks: asks.into(),
            from: from.into(),
            allow: allow.into(),
            answer: Some(answer),
        }
    }

    /// Answers the command once; later answers are dropped.
    pub fn answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        if let Some(tx) = self.answer.take() {
            let _ = tx.send(answer);
            cx.emit(Answered);
        }
    }

    pub fn answered(&self) -> bool {
        self.answer.is_none()
    }
}

impl Focusable for ApprovalDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ApprovalDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = t!("approval-title");
        ui::modal_panel("approval", 440., title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.answer(Answer::Keep, cx);
                }
            }))
            .child(ui::modal_header(
                title,
                None,
                ui::close_button("approval-close")
                    // action: none, answers the command that opened this dialog.
                    .on_click(cx.listener(|this, _, _, cx| this.answer(Answer::Keep, cx))),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(12.))
                    .p(ui::sp(16.))
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text())
                            .child(self.asks.clone()),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(t!("approval-from", env = self.from.as_ref())),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(ui::sp(8.))
                            .pt(ui::sp(4.))
                            .child(
                                ui::button(
                                    "approval-keep",
                                    t!("approval-keep"),
                                    ButtonKind::Outline,
                                    true,
                                )
                                // action: none, answers the command that opened this dialog.
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.answer(Answer::Keep, cx)),
                                ),
                            )
                            .child(
                                ui::button(
                                    "approval-allow",
                                    self.allow.clone(),
                                    ButtonKind::Danger,
                                    true,
                                )
                                // action: none, answers the command that opened this dialog.
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.answer(Answer::Allow, cx)),
                                ),
                            ),
                    ),
            )
    }
}
