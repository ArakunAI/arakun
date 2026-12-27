//! The quick view: `Space` on a session row the keys are on (Alt+1…9, then
//! the arrows) opens a dialog with what the session asks, or its last reply,
//! and a box to answer it, so a session can be read and answered without
//! opening it. `Up` and `Down` move to the session above or below.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::session_tree::keys::KeyRow;
use super::{Modal, Shell};
use crate::agent::{PermissionOption, Question, Thread};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _};

const WIDTH: f32 = 560.;
/// The most of a reply the view shows; the session has the rest.
const REPLY_CHARS: usize = 2400;

pub enum QuickViewEvent {
    Reply(String),
    Open,
    /// To the session below (`true`) or above.
    Step(bool),
    Dismissed,
}

/// What the session waits on, as the view shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Waits {
    /// The request's id: a choice answers only the request it was drawn for.
    pub call: String,
    pub asks: String,
    pub answer: Answer,
}

/// How the view can answer what the session waits on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    /// A permission's option ids and names.
    Permission(Vec<(String, String)>),
    /// The choices of a single question.
    Question(Vec<String>),
    /// Only in the session: a plan to read before it is approved, several
    /// questions, or several answers to pick.
    InSession,
    /// A secret. The view has no box for it, so nothing typed there can reach
    /// the agent or the transcript.
    Secret,
}

impl Waits {
    pub fn choices(&self) -> Vec<String> {
        match &self.answer {
            Answer::Permission(options) => options.iter().map(|(_, n)| n.clone()).collect(),
            Answer::Question(options) => options.clone(),
            Answer::InSession | Answer::Secret => Vec::new(),
        }
    }
}

/// `in_session` as in [`crate::agent::PermissionRequest::in_session`].
fn permission_waits(
    call: &str,
    title: &str,
    in_session: bool,
    options: &[PermissionOption],
) -> Waits {
    Waits {
        call: call.to_string(),
        asks: title.to_string(),
        answer: if in_session {
            Answer::InSession
        } else {
            Answer::Permission(
                options
                    .iter()
                    .map(|o| (o.id.clone(), o.name.clone()))
                    .collect(),
            )
        },
    }
}

fn question_waits(call: &str, questions: &[Question]) -> Option<Waits> {
    let first = questions.first()?;
    let answer = if first.secret || questions.iter().any(|q| q.secret) {
        Answer::Secret
    } else if questions.len() == 1 && !first.multi && !first.options.is_empty() {
        Answer::Question(first.options.clone())
    } else {
        Answer::InSession
    };
    Some(Waits {
        call: call.to_string(),
        asks: first.question.clone(),
        answer,
    })
}

/// In the order the session's cards come: a permission, a secret, a question.
pub(super) fn waits(t: &Thread) -> Option<Waits> {
    if let Some(p) = t.pending_permission() {
        return Some(permission_waits(
            &p.tool_call_id,
            &p.title,
            p.in_session(),
            &p.options,
        ));
    }
    if let Some(r) = t.pending_secret() {
        return Some(Waits {
            call: format!("secret-{}", r.id),
            asks: t!("island-asks-secret", secret = &r.label).to_string(),
            answer: Answer::Secret,
        });
    }
    let q = t.pending_question()?;
    question_waits(&q.tool_call_id, &q.questions)
}

/// Whether request `drawn`, which a button or a number was for, is still the
/// one the session waits on: a second click on a choice must not answer the
/// request that came after it.
fn still_first(drawn: &str, now: Option<&Waits>) -> bool {
    now.is_some_and(|w| w.call == drawn)
}

/// Answers request `call` of `thread` with its choice `i`, as the card in the
/// session would. False when the session no longer waits on it.
pub(super) fn answer(thread: &Entity<Thread>, call: &str, i: usize, cx: &mut App) -> bool {
    let now = waits(thread.read(cx));
    let Some(waits) = now.filter(|w| still_first(call, Some(w))) else {
        return false;
    };
    thread.update(cx, |t, cx| match waits.answer {
        Answer::Permission(options) => {
            if let Some((id, _)) = options.get(i) {
                t.respond_permission(id, cx);
            }
        }
        Answer::Question(options) => {
            if let Some(answer) = options.get(i) {
                t.answer_question(vec![answer.clone()], cx);
            }
        }
        Answer::InSession | Answer::Secret => {}
    });
    true
}

/// What Enter does with the reply box holding `text`, given what the session
/// waits on.
#[derive(Debug, PartialEq, Eq)]
enum Enter {
    Open,
    Choose(usize),
    /// Text while the session waits on an answer: sent as a prompt it would
    /// queue behind the question, so the view says so instead.
    NotAChoice,
    Reply(String),
}

fn on_enter(text: &str, waits: Option<&Waits>) -> Enter {
    let text = text.trim();
    if text.is_empty() || waits.is_some_and(|w| w.answer == Answer::Secret) {
        return Enter::Open;
    }
    let Some(waits) = waits else {
        return Enter::Reply(text.to_string());
    };
    match text.parse::<usize>() {
        Ok(n) if (1..=waits.choices().len()).contains(&n) => Enter::Choose(n - 1),
        _ => Enter::NotAChoice,
    }
}

pub struct QuickView {
    env: PathBuf,
    id: SharedString,
    title: SharedString,
    /// "project/environment".
    place: SharedString,
    headline: Option<SharedString>,
    /// None for a session whose agent isn't running: replying starts it.
    thread: Option<Entity<Thread>>,
    input: Entity<TextInput>,
    /// The dialog's own focus, for when it shows no box.
    focus: FocusHandle,
    /// Enter got text that is not a choice's number.
    not_a_choice: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<QuickViewEvent> for QuickView {}

impl QuickView {
    fn new(
        (env, id): (PathBuf, SharedString),
        (title, place, headline): (SharedString, SharedString, Option<SharedString>),
        thread: Option<Entity<Thread>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(t!("quick-view-reply-placeholder"), cx));
        let mut subs =
            vec![
                cx.subscribe_in(&input, window, |this: &mut Self, _, ev, _, cx| match ev {
                    InputEvent::Submit => this.enter(cx),
                    InputEvent::Cancel => cx.emit(QuickViewEvent::Dismissed),
                    // With text in the box the arrows move in it.
                    InputEvent::Up | InputEvent::Down if this.text(cx).is_empty() => {
                        cx.emit(QuickViewEvent::Step(matches!(ev, InputEvent::Down)))
                    }
                    InputEvent::Changed => {
                        this.not_a_choice = false;
                        cx.notify()
                    }
                    _ => {}
                }),
            ];
        if let Some(thread) = &thread {
            subs.push(cx.observe(thread, |_, _, cx| cx.notify()));
        }
        window.focus(&input.focus_handle(cx), cx);
        Self {
            env,
            id,
            title,
            place,
            headline,
            thread,
            input,
            focus: cx.focus_handle(),
            not_a_choice: false,
            _subs: subs,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    fn waits(&self, cx: &App) -> Option<Waits> {
        self.thread.as_ref().and_then(|t| waits(t.read(cx)))
    }

    fn enter(&mut self, cx: &mut Context<Self>) {
        let waits = self.waits(cx);
        match on_enter(&self.text(cx), waits.as_ref()) {
            Enter::Open => cx.emit(QuickViewEvent::Open),
            Enter::Choose(i) => {
                if let Some(call) = waits.map(|w| w.call) {
                    self.choose(&call, i, cx);
                }
            }
            Enter::NotAChoice => {
                self.not_a_choice = true;
                cx.notify();
            }
            Enter::Reply(text) => {
                self.input.update(cx, |i, cx| i.set_text(String::new(), cx));
                cx.emit(QuickViewEvent::Reply(text));
            }
        }
    }

    /// Answers request `call` with its choice `i`. The view stays, to show
    /// what comes next.
    fn choose(&mut self, call: &str, i: usize, cx: &mut Context<Self>) {
        let Some(thread) = self.thread.clone() else {
            return;
        };
        if answer(&thread, call, i, cx) {
            self.input.update(cx, |i, cx| i.set_text(String::new(), cx));
        }
        cx.notify();
    }

    fn body(&self, waits: Option<Waits>, cx: &mut Context<Self>) -> gpui::Div {
        let mut body = div().flex().flex_col().gap(ui::sp(12.));
        if let Some(waits) = waits {
            let choices = waits.choices();
            let call = waits.call.clone();
            body = body.child(ui::text(Type::Body, theme::content(), waits.asks));
            if choices.is_empty() {
                body = body.child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("quick-view-open-to-answer"),
                ));
            } else {
                let mut row = div().flex().flex_wrap().gap(ui::sp(8.));
                for (i, name) in choices.into_iter().enumerate() {
                    let call = call.clone();
                    let label = t!("quick-view-choice", number = i + 1, choice = name);
                    row = row.child(
                        ui::button(
                            SharedString::from(format!("quick-view-choice-{i}")),
                            label,
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, answers the session's own pending question.
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(&call, i, cx))),
                    );
                }
                body = body.child(row);
            }
            return body;
        }
        let thread = self.thread.as_ref().map(|t| t.read(cx));
        let doing = thread.and_then(super::island::live_line);
        let reply = thread
            .filter(|t| !t.is_busy())
            .and_then(|t| super::island::last_text(t.entries()))
            .map(|r| cut(r.trim(), REPLY_CHARS));
        match (doing, reply) {
            (Some(doing), _) => body.child(ui::text(Type::Body, theme::content(), doing)),
            (None, Some(reply)) => body.child(
                div()
                    .id("quick-view-reply")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .ty(Type::Body)
                    .text_color(theme::content())
                    .child(reply),
            ),
            (None, None) => match &self.headline {
                Some(line) => body.child(ui::text(Type::Body, theme::content(), line.clone())),
                None => body.child(ui::text(
                    Type::Body,
                    theme::text_subtle(),
                    t!("quick-view-nothing-yet"),
                )),
            },
        }
    }

    /// Keys while the dialog itself has the focus, with no box shown: what
    /// the box does for them otherwise.
    fn own_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        match ev.keystroke.key.as_str() {
            "enter" => cx.emit(QuickViewEvent::Open),
            "escape" => cx.emit(QuickViewEvent::Dismissed),
            "up" | "down" => cx.emit(QuickViewEvent::Step(ev.keystroke.key == "down")),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// `text` cut to `max` characters, marked as cut.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

impl Focusable for QuickView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for QuickView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waits = self.waits(cx);
        let boxed = !waits.as_ref().is_some_and(|w| w.answer == Answer::Secret);
        // No box while a secret waits; the box again once it is answered.
        let input_focus = self.input.focus_handle(cx);
        if !boxed && input_focus.contains_focused(window, cx) {
            self.input.update(cx, |i, cx| i.set_text(String::new(), cx));
            window.focus(&self.focus, cx);
        } else if boxed && self.focus.is_focused(window) {
            window.focus(&input_focus, cx);
        }
        let hint = match waits.as_ref().map(|w| &w.answer) {
            None => t!("quick-view-hint-send"),
            Some(Answer::Permission(_) | Answer::Question(_)) => t!("quick-view-hint-choose"),
            Some(Answer::InSession | Answer::Secret) => t!("quick-view-hint-open"),
        };
        ui::modal_panel("quick-view", WIDTH, self.title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::own_key))
            .child(ui::modal_header(
                self.title.clone(),
                Some(self.place.clone()),
                ui::close_button("quick-view-close")
                    // action: none, closes this dialog.
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(QuickViewEvent::Dismissed))),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .p(ui::sp(16.))
                    .child(self.body(waits, cx))
                    .when(boxed, |d| d.child(ui::field().child(self.input.clone())))
                    .when(self.not_a_choice, |d| {
                        d.child(ui::text(
                            Type::Caption,
                            theme::text_muted(),
                            t!("quick-view-not-a-choice"),
                        ))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(12.))
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(ui::key_hint(&["↵"], hint))
                            .child(ui::key_hint(&["↑", "↓"], t!("quick-view-hint-move")))
                            .child(ui::key_hint(&["Esc"], t!("quick-view-hint-close")))
                            .child(div().flex_1())
                            .child(
                                ui::button(
                                    "quick-view-open",
                                    t!("quick-view-open"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                // action: none, opens the session this dialog shows.
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(QuickViewEvent::Open))),
                            ),
                    ),
            )
    }
}

impl Shell {
    /// The project and environment indices of the environment at `env_path`.
    fn env_place(&self, env_path: &Path) -> Option<(usize, usize)> {
        self.projects.iter().enumerate().find_map(|(pi, p)| {
            let ei = p.environments.iter().position(|e| e.path == env_path)?;
            Some((pi, ei))
        })
    }

    /// The folder of the environment that lists session `id`.
    pub(super) fn env_of_session(&self, id: &str) -> Option<PathBuf> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .find(|e| e.session_index(id).is_some())
            .map(|e| e.path.clone())
    }

    /// Opens the quick view on session `id` of environment `env_path`, in
    /// place of one already open.
    pub(super) fn open_quick_view(
        &mut self,
        env_path: &Path,
        id: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((pi, ei)) = self.env_place(env_path) else {
            return;
        };
        let project = &self.projects[pi];
        let env = &project.environments[ei];
        let Some(s) = env.sessions.iter().find(|s| s.id == *id) else {
            return;
        };
        let title = if s.title.is_empty() {
            t!("session-untitled")
        } else {
            s.title.clone()
        };
        // A project's main checkout carries the project's name.
        let place: SharedString = if env.name == project.name {
            project.name.clone()
        } else {
            format!("{}/{}", project.name, env.name).into()
        };
        let headline = self.row_headline(s, cx);
        let thread = s.live.as_ref().map(|l| l.thread.clone());
        let view = cx.new(|cx| {
            QuickView::new(
                (env_path.to_path_buf(), id.clone()),
                (title, place, headline),
                thread,
                window,
                cx,
            )
        });
        let sub = cx.subscribe_in(&view, window, Self::quick_view_event);
        self.menu = None;
        self.modal = Some((Modal::QuickView(view), sub));
        cx.notify();
    }

    fn quick_view_event(
        &mut self,
        view: &Entity<QuickView>,
        ev: &QuickViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (env, id) = {
            let v = view.read(cx);
            (v.env.clone(), v.id.clone())
        };
        match ev {
            QuickViewEvent::Reply(text) => {
                self.send_to_session(&env, &id, text.clone(), window, cx);
            }
            QuickViewEvent::Open => {
                self.close_modal(window, cx);
                if let Some((pi, ei)) = self.env_place(&env) {
                    self.open_session_at(pi, ei, id, window, cx);
                }
            }
            QuickViewEvent::Step(down) => {
                // The keys' cursor moves with the view, so Esc leaves it on
                // the session last shown.
                if self.rail_key(if *down { "down" } else { "up" }, window, cx)
                    && let Some(KeyRow::Session(next)) =
                        self.rail.keys.as_ref().map(|k| k.row.clone())
                    && next != id
                    && let Some(env) = self.env_of_session(&next)
                {
                    self.open_quick_view(&env, &next, window, cx);
                }
            }
            QuickViewEvent::Dismissed => self.close_modal(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(id: &str, name: &str) -> PermissionOption {
        PermissionOption {
            id: id.into(),
            name: name.into(),
            kind: "allow_once".into(),
        }
    }

    fn question(text: &str, options: &[&str], multi: bool, secret: bool) -> Question {
        Question {
            index: 1,
            topic: String::new(),
            question: text.into(),
            options: options.iter().map(|o| o.to_string()).collect(),
            multi,
            secret,
        }
    }

    fn permission() -> Waits {
        permission_waits(
            "c1",
            "Run rm",
            false,
            &[option("a", "Allow"), option("r", "Reject")],
        )
    }

    #[test]
    fn enter_opens_picks_or_replies() {
        let waits = permission();
        assert_eq!(on_enter("  ", Some(&waits)), Enter::Open);
        assert_eq!(on_enter("2", Some(&waits)), Enter::Choose(1));
        assert_eq!(on_enter(" 1 ", Some(&waits)), Enter::Choose(0));
        // With nothing waiting, any text is a reply.
        assert_eq!(on_enter("2", None), Enter::Reply("2".into()));
        assert_eq!(on_enter("go on", None), Enter::Reply("go on".into()));
        assert_eq!(on_enter("", None), Enter::Open);
    }

    #[test]
    fn text_that_is_no_choice_is_not_queued_behind_the_question() {
        let waits = permission();
        for text in ["3", "0", "use the second one"] {
            assert_eq!(on_enter(text, Some(&waits)), Enter::NotAChoice, "{text}");
        }
    }

    #[test]
    fn a_secret_has_no_box_and_enter_opens_the_session() {
        let token = format!("ghp_{}", "a".repeat(36));
        let secret = question_waits("c2", &[question("Token?", &[], false, true)]).unwrap();
        assert_eq!(secret.answer, Answer::Secret);
        assert_eq!(on_enter(&token, Some(&secret)), Enter::Open);
        // One secret among several questions is enough.
        let mixed = question_waits(
            "c3",
            &[
                question("Name?", &["a"], false, false),
                question("Password?", &[], false, true),
            ],
        )
        .unwrap();
        assert_eq!(mixed.answer, Answer::Secret);
    }

    #[test]
    fn a_plan_is_read_in_the_session_not_approved_by_number() {
        let plan = permission_waits("c4", "Plan ready", true, &[option("a", "Approve")]);
        assert_eq!(plan.answer, Answer::InSession);
        assert!(plan.choices().is_empty());
        assert_eq!(on_enter("1", Some(&plan)), Enter::NotAChoice);
    }

    #[test]
    fn only_one_plain_question_is_answered_by_number() {
        let one = question_waits("c5", &[question("Which?", &["x", "y"], false, false)]).unwrap();
        assert_eq!(one.answer, Answer::Question(vec!["x".into(), "y".into()]));
        let multi = question_waits("c6", &[question("Which?", &["x"], true, false)]).unwrap();
        assert_eq!(multi.answer, Answer::InSession);
        let two = question_waits(
            "c7",
            &[
                question("A?", &["x"], false, false),
                question("B?", &["y"], false, false),
            ],
        )
        .unwrap();
        assert_eq!(two.answer, Answer::InSession);
        assert_eq!(question_waits("c8", &[]), None);
    }

    #[test]
    fn a_choice_answers_only_the_request_it_was_drawn_for() {
        let a = permission();
        let b = permission_waits("c9", "Run ls", false, &[option("a", "Allow")]);
        assert!(still_first("c1", Some(&a)));
        // The first click answered c1 and c9 came next: the second does nothing.
        assert!(!still_first("c1", Some(&b)));
        assert!(!still_first("c1", None));
    }

    #[test]
    fn a_long_reply_is_cut_and_marked() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("abcdef", 3), "abc…");
        assert_eq!(cut("ñandú", 2), "ña…");
    }
}
