//! The sign-in dialog: GitHub or an address first; then the wait for GitHub in
//! the browser (or GitHub's device code and what to do with it), or the box for
//! the code mailed to the address; then how it ended. The flows themselves run in [`Teams`]; this only draws where
//! they stand.

use std::time::{Duration, Instant};

use gpui::AppContext as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};

use super::{Phase, Teams, hub};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Tone, Type, Typography as _, icon};

pub enum SignInEvent {
    Dismissed,
    /// "Open Team", after a sign-in to an account with Teams.
    OpenTeam,
}

pub struct SignInDialog {
    teams: Entity<Teams>,
    /// The address to mail a code to.
    email: Entity<TextInput>,
    /// The code mailed to it.
    code: Entity<TextInput>,
    /// "Send a new code" was pressed: while it mails, the code screen stays.
    resending: bool,
    /// The code screen was up at the last change of the sign-in.
    at_code: bool,
    /// Opened for the account itself, not Teams: once signed in there is
    /// nothing more to say here.
    close_when_in: bool,
    focus: FocusHandle,
    copied: bool,
    /// Ticks the countdown while a code waits.
    _tick: Task<()>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SignInEvent> for SignInDialog {}

impl Focusable for SignInDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SignInDialog {
    /// Opens the dialog at the choice of GitHub or an address, or where a
    /// sign-in under way stands. With `close_when_in` it closes itself once
    /// signed in.
    pub fn new(
        teams: Entity<Teams>,
        close_when_in: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let email = cx.new(|cx| TextInput::new("you@example.com", cx));
        let code = cx.new(|cx| TextInput::new("123456", cx).mono());
        window.focus(&email.focus_handle(cx), cx);
        let mut subs = vec![cx.observe_in(&teams, window, |this, teams, window, cx| {
            let (signed_in, code_sent) = {
                let t = teams.read(cx);
                (t.signed_in(), matches!(t.phase(), Phase::CodeSent { .. }))
            };
            if this.close_when_in && signed_in {
                cx.emit(SignInEvent::Dismissed);
            }
            // The code box takes the keys once there is a code to type.
            if code_sent && !this.at_code {
                window.focus(&this.code.focus_handle(cx), cx);
            }
            this.at_code = code_sent;
            if code_sent {
                this.resending = false;
            }
            cx.notify();
        })];
        subs.push(
            cx.subscribe_in(&email, window, |this, _, ev, _, cx| match ev {
                InputEvent::Submit => this.send_code(cx),
                InputEvent::Cancel => this.dismiss(cx),
                InputEvent::Changed => cx.notify(),
                _ => {}
            }),
        );
        subs.push(
            cx.subscribe_in(&code, window, |this, _, ev, _, cx| match ev {
                InputEvent::Submit => this.check_code(cx),
                InputEvent::Cancel => this.dismiss(cx),
                InputEvent::Changed => cx.notify(),
                _ => {}
            }),
        );
        let tick = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let ticked = this.update(cx, |this, cx| {
                    if matches!(this.teams.read(cx).phase(), Phase::Waiting { .. }) {
                        cx.notify();
                    }
                });
                if ticked.is_err() {
                    return;
                }
            }
        });
        Self {
            teams,
            email,
            code,
            resending: false,
            at_code: false,
            close_when_in,
            focus,
            copied: false,
            _tick: tick,
            _subs: subs,
        }
    }

    /// The address typed, when it could be one.
    fn address(&self, cx: &App) -> Option<String> {
        let a = self.email.read(cx).text().trim();
        (a.contains('@') && a.len() >= 3).then(|| a.to_string())
    }

    /// The code typed, spaces left out, when it is six digits.
    fn typed_code(&self, cx: &App) -> Option<String> {
        let c: String = self
            .code
            .read(cx)
            .text()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        (c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit())).then_some(c)
    }

    fn github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The address box goes away; the dialog keeps the keys, for Esc.
        window.focus(&self.focus, cx);
        self.teams.update(cx, |t, cx| {
            t.cancel(cx);
            t.sign_in(cx);
        });
    }

    fn github_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.copied = false;
        self.teams.update(cx, |t, cx| {
            t.cancel(cx);
            t.sign_in_with_github_code(cx);
        });
    }

    fn send_code(&mut self, cx: &mut Context<Self>) {
        let Some(address) = self.address(cx) else {
            return;
        };
        self.resending = matches!(self.teams.read(cx).phase(), Phase::CodeSent { .. });
        self.code.update(cx, |c, cx| c.clear(cx));
        self.teams
            .update(cx, |t, cx| t.send_email_code(address, cx));
    }

    fn check_code(&mut self, cx: &mut Context<Self>) {
        let Some(code) = self.typed_code(cx) else {
            return;
        };
        self.teams.update(cx, |t, cx| t.sign_in_with_code(code, cx));
    }

    /// Back to the choice, with the address kept to fix it.
    fn other_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resending = false;
        self.code.update(cx, |c, cx| c.clear(cx));
        self.teams.update(cx, |t, cx| t.cancel(cx));
        window.focus(&self.email.focus_handle(cx), cx);
    }

    /// Closes the dialog; a sign-in still waiting on GitHub is given up.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.teams.update(cx, |t, cx| {
            if !t.signed_in() {
                t.cancel(cx);
            }
        });
        cx.emit(SignInEvent::Dismissed);
    }

    /// GitHub's code, a box per character, split where GitHub puts its dash.
    fn code_boxes(code: &str, faded: bool) -> gpui::Div {
        let shown = crate::redact::value(code);
        let mut row = div()
            .flex()
            .items_center()
            .gap(ui::sp(4.))
            .when(faded, |d| d.opacity(0.4));
        for c in shown.chars() {
            if c == '-' {
                row = row.child(
                    div()
                        .w(ui::sp(8.))
                        .h(px(1.))
                        .mx(ui::sp(4.))
                        .bg(theme::border_strong()),
                );
                continue;
            }
            row = row.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(ui::INPUT_H))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::background())
                    .font_family(theme::FONT_MONO)
                    .text_size(px(ui::TEXT_LG))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text())
                    .child(c.to_string()),
            );
        }
        row
    }

    fn step(n: usize, text: impl Into<SharedString>) -> gpui::Div {
        div()
            .flex()
            .gap(ui::sp(8.))
            .ty(Type::Body)
            .text_color(theme::text())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(18.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::border_strong())
                    .font_family(theme::FONT_MONO)
                    .text_size(px(ui::TEXT_XS))
                    .text_color(theme::text_subtle())
                    .child(n.to_string()),
            )
            .child(div().flex_1().min_w_0().child(text.into()))
    }

    /// A line under the code: an icon and what happened.
    fn note(lead: gpui::AnyElement, text: impl Into<SharedString>) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .ty(Type::Label)
            .font_weight(FontWeight::NORMAL)
            .text_color(theme::text_subtle())
            .child(lead)
            .child(div().flex_1().min_w_0().child(text.into()))
    }

    fn buttons() -> gpui::Div {
        div().flex().justify_end().gap(ui::sp(8.))
    }

    fn render_signed_in(&self, cx: &mut Context<Self>) -> (String, String, gpui::Div) {
        let teams = self.teams.read(cx);
        let me = teams.me().cloned();
        let enabled = teams.enabled();
        let error = teams.error().cloned();
        let request = super::request::message(teams.request(), crate::model::unix_now());
        let ask = (!enabled)
            .then(|| super::request::button("signin-request-teams", &self.teams, cx))
            .flatten();
        let login = me
            .as_ref()
            .map(|m| crate::redact::value(&m.login))
            .unwrap_or_default();
        let name = me
            .as_ref()
            .map(|m| super::account_name(&m.login))
            .unwrap_or_default();
        let via = me.as_ref().map_or_else(
            || t!("teams-signin-signed-in"),
            |m| super::signed_in_with(&m.login),
        );
        let picture = me
            .as_ref()
            .filter(|_| !crate::redact::on())
            .and_then(|m| teams.picture(&m.login))
            .map(|p| p.to_path_buf());
        let device = crate::redact::value(&hub::device_name());
        let body = div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .p(ui::sp(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(ui::avatar_image(&login, picture.as_deref(), 32.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(ui::sp(3.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child(t!("teams-signin-signed-in-as", name = &name)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(t!(
                                        "teams-signin-via-device",
                                        via = &*via,
                                        device = &device
                                    )),
                            ),
                    )
                    .child(ui::badge(t!("teams-signin-connected"), Tone::Success)),
            )
            .child(Self::note(
                icon(if enabled { "ungroup-items" } else { "user" }, 14.)
                    .text_color(theme::text_subtle())
                    .into_any_element(),
                if enabled {
                    t!("teams-signin-teams-on").to_string()
                } else {
                    request
                },
            ))
            // Signed in, but something still went wrong: the keyring could
            // not keep the session, so the next start asks again.
            .when_some(error, |d, e| {
                d.child(Self::note(
                    icon("alert-circle", 14.)
                        .text_color(theme::attention())
                        .into_any_element(),
                    crate::redact::text(&e).into_owned(),
                ))
            })
            .child(
                Self::buttons()
                    .child(
                        ui::button(
                            "signin-close",
                            t!("teams-signin-close"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::Dismissed))),
                    )
                    .children(ask)
                    .when(enabled, |d| {
                        d.child(
                            ui::button(
                                "signin-open-team",
                                t!("teams-signin-open-team"),
                                ButtonKind::Primary,
                                true,
                            )
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SignInEvent::OpenTeam))),
                        )
                    }),
            );
        (
            t!("teams-signin-signed-in").to_string(),
            t!("teams-signin-signed-in-description").to_string(),
            body,
        )
    }

    fn render_flow(&self, cx: &mut Context<Self>) -> (String, String, gpui::Div) {
        let teams = self.teams.read(cx);
        let phase = teams.phase().clone();
        let error = teams.error().cloned();
        let copied = self.copied;
        let copy = |code: Option<SharedString>, enabled: bool, cx: &mut Context<Self>| {
            ui::button_with(
                "signin-copy",
                Some(if copied && enabled {
                    "tick02"
                } else {
                    "copy01"
                }),
                if copied && enabled {
                    t!("teams-signin-copied")
                } else {
                    t!("teams-signin-copy")
                },
                ButtonKind::Outline,
                enabled,
            )
            .when_some(code.filter(|_| enabled), |b, code| {
                b.on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        ClipboardItem::new_string(code.to_string()),
                    );
                    this.copied = true;
                    cx.notify();
                }))
            })
        };
        let code_row = |code: &SharedString, live: bool, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(Self::code_boxes(code, !live))
                .child(copy(Some(code.clone()), live, cx))
        };
        let ended = |what: SharedString,
                     lead: gpui::AnyElement,
                     text: SharedString,
                     again: SharedString,
                     code: Option<SharedString>,
                     cx: &mut Context<Self>| {
            // Tried again the way it was tried.
            let with_code = code.is_some();
            (
                t!("teams-signin-github-title").to_string(),
                what.to_string(),
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .p(ui::sp(16.))
                    .when_some(code, |d, code| d.child(code_row(&code, false, cx)))
                    .child(Self::note(lead, text))
                    .child(
                        Self::buttons()
                            .child(
                                ui::button(
                                    "signin-cancel",
                                    t!("teams-signin-cancel"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                            )
                            .child(
                                ui::button("signin-again", again, ButtonKind::Primary, true)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if with_code {
                                            this.github_code(window, cx);
                                        } else {
                                            this.github(window, cx);
                                        }
                                    })),
                            ),
                    ),
            )
        };
        match phase {
            Phase::Browser { url } => (
                t!("teams-signin-github-title").to_string(),
                t!("teams-signin-github-description").to_string(),
                div().child(ui::motion::enter(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(16.))
                        .p(ui::sp(16.))
                        .child(Self::note(
                            ui::spinner(14., theme::text_subtle()).into_any_element(),
                            t!("teams-signin-browser-waiting"),
                        ))
                        .child(
                            Self::buttons()
                                .child(
                                    ui::button(
                                        "signin-use-code",
                                        t!("teams-signin-use-code"),
                                        ButtonKind::Ghost,
                                        true,
                                    )
                                    // action: none, a step of this dialog.
                                    .on_click(cx.listener(
                                        |this, _, window, cx| this.github_code(window, cx),
                                    )),
                                )
                                .child(
                                    ui::button(
                                        "signin-browser-open",
                                        t!("teams-signin-open-github-again"),
                                        ButtonKind::Outline,
                                        true,
                                    )
                                    // action: none, a step of this dialog.
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                                ),
                        ),
                    "signin-browser",
                    ui::motion::From::Below,
                    4.,
                    ui::motion::FAST,
                )),
            ),
            Phase::Waiting {
                user_code,
                verification_uri,
                expires_at,
            } => {
                let left = expires_at
                    .saturating_duration_since(Instant::now())
                    .as_secs();
                let uri = verification_uri.to_string();
                let shown_uri = uri
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .to_string();
                (
                    t!("teams-signin-github-title").to_string(),
                    t!("teams-signin-github-description").to_string(),
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(16.))
                        .p(ui::sp(16.))
                        .child(code_row(&user_code, true, cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(ui::sp(8.))
                                .child(Self::step(1, t!("teams-signin-step-copy")))
                                .child(Self::step(
                                    2,
                                    t!("teams-signin-step-open", address = &shown_uri),
                                ))
                                .child(Self::step(3, t!("teams-signin-step-paste"))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(ui::sp(8.))
                                .child(Self::note(
                                    ui::spinner(14., theme::text_subtle()).into_any_element(),
                                    t!(
                                        "teams-signin-waiting",
                                        time = format!("{}:{:02}", left / 60, left % 60)
                                    ),
                                ))
                                .child(
                                    ui::button(
                                        "signin-open",
                                        t!("teams-signin-open-github"),
                                        ButtonKind::Primary,
                                        true,
                                    )
                                    .on_click(move |_, _, cx| cx.open_url(&uri)),
                                ),
                        ),
                )
            }
            Phase::Starting | Phase::Finishing => (
                t!("teams-signin-github-title").to_string(),
                t!("teams-signin-github-description").to_string(),
                div().p(ui::sp(16.)).child(Self::note(
                    ui::spinner(14., theme::text_subtle()).into_any_element(),
                    if phase == Phase::Starting {
                        t!("teams-signin-github-opening")
                    } else {
                        t!("teams-signin-github-finishing")
                    },
                )),
            ),
            Phase::Expired { user_code: None } => ended(
                t!("teams-signin-unanswered-title"),
                icon("clock01", 14.)
                    .text_color(theme::text_subtle())
                    .into_any_element(),
                t!("teams-signin-unanswered"),
                t!("teams-signin-try-again"),
                None,
                cx,
            ),
            Phase::Expired { user_code } => ended(
                t!("teams-signin-expired-title"),
                icon("clock01", 14.)
                    .text_color(theme::text_subtle())
                    .into_any_element(),
                t!("teams-signin-expired"),
                t!("teams-signin-new-code"),
                user_code,
                cx,
            ),
            Phase::Denied { user_code } => ended(
                t!("teams-signin-denied-title"),
                icon("cancel-circle", 14.)
                    .text_color(theme::error())
                    .into_any_element(),
                t!("teams-signin-denied"),
                t!("teams-signin-try-again"),
                user_code,
                cx,
            ),
            Phase::Idle => self.render_choose(false, error, cx),
            Phase::Mailing { email } if self.resending => self.render_code(email, true, error, cx),
            Phase::Mailing { .. } => self.render_choose(true, error, cx),
            Phase::CodeSent { email } => self.render_code(email, false, error, cx),
            Phase::Checking { email } => self.render_code(email, true, error, cx),
        }
    }

    /// A line saying what went wrong, under the form it is about.
    fn error_note(error: Option<SharedString>) -> Option<gpui::Div> {
        error.map(|e| {
            Self::note(
                icon("alert-circle", 14.)
                    .text_color(theme::error())
                    .into_any_element(),
                crate::redact::text(&e).into_owned(),
            )
        })
    }

    /// GitHub, or an address to mail a code to. `mailing` while the server
    /// is asked to send one.
    fn render_choose(
        &self,
        mailing: bool,
        error: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> (String, String, gpui::Div) {
        let can_send = !mailing && self.address(cx).is_some();
        let body = div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .p(ui::sp(16.))
            .child(
                ui::button_with(
                    "signin-github",
                    Some("github"),
                    t!("teams-signin-continue-github"),
                    ButtonKind::Outline,
                    !mailing,
                )
                .w_full()
                .on_click(cx.listener(|this, _, window, cx| this.github(window, cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(div().flex_1().h(px(1.)).bg(theme::border()))
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("teams-signin-or-email"),
                    ))
                    .child(div().flex_1().h(px(1.)).bg(theme::border())),
            )
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(
                        ui::field()
                            .flex_1()
                            .min_w_0()
                            .bg(theme::background())
                            .child(div().flex_1().min_w_0().child(self.email.clone())),
                    )
                    .child(
                        ui::button(
                            "signin-email",
                            if mailing {
                                t!("teams-signin-sending")
                            } else {
                                t!("teams-signin-email-send")
                            },
                            ButtonKind::Primary,
                            can_send,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.send_code(cx))),
                    ),
            )
            .children(Self::error_note(error))
            .child(Self::note(
                icon("inbox", 14.)
                    .text_color(theme::text_subtle())
                    .into_any_element(),
                t!("teams-signin-no-account"),
            ));
        (
            t!("teams-signin-title").to_string(),
            t!("teams-signin-description").to_string(),
            body,
        )
    }

    /// The box for the code mailed to `email`. `busy` while it is checked, or
    /// a new one is mailed.
    fn render_code(
        &self,
        email: SharedString,
        busy: bool,
        error: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> (String, String, gpui::Div) {
        let checking = matches!(self.teams.read(cx).phase(), Phase::Checking { .. });
        let can_check = !busy && self.typed_code(cx).is_some();
        let shown = crate::redact::value(&email);
        let body = div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .p(ui::sp(16.))
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(
                        ui::field()
                            .flex_1()
                            .min_w_0()
                            .bg(theme::background())
                            .child(div().flex_1().min_w_0().child(self.code.clone())),
                    )
                    .child(
                        ui::button(
                            "signin-code",
                            if checking {
                                t!("teams-signin-signing-in")
                            } else {
                                t!("teams-signin-sign-in")
                            },
                            ButtonKind::Primary,
                            can_check,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.check_code(cx))),
                    ),
            )
            .children(Self::error_note(error))
            .child(Self::note(
                if busy {
                    ui::spinner(14., theme::text_subtle()).into_any_element()
                } else {
                    icon("inbox", 14.)
                        .text_color(theme::text_subtle())
                        .into_any_element()
                },
                if checking {
                    t!("teams-signin-checking")
                } else if busy {
                    t!("teams-signin-resending", address = shown.as_str())
                } else {
                    t!("teams-signin-code-hint")
                },
            ))
            .child(
                Self::buttons()
                    .child(
                        ui::button(
                            "signin-other",
                            t!("teams-signin-other-address"),
                            ButtonKind::Ghost,
                            !checking,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.other_address(window, cx)),
                        ),
                    )
                    .child(
                        ui::button(
                            "signin-resend",
                            t!("teams-signin-resend"),
                            ButtonKind::Outline,
                            !busy,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.send_code(cx))),
                    ),
            );
        (
            t!("teams-signin-code-title").to_string(),
            t!("teams-signin-code-description", address = shown.as_str()).to_string(),
            body,
        )
    }
}

impl Render for SignInDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, description, body) = if self.teams.read(cx).signed_in() {
            self.render_signed_in(cx)
        } else {
            self.render_flow(cx)
        };
        ui::modal_panel("teams-sign-in", 440., title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.dismiss(cx);
                }
            }))
            .child(ui::modal_header(
                title,
                Some(description.into()),
                ui::close_button("teams-sign-in-close")
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
            ))
            .child(body)
    }
}
