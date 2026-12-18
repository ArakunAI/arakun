//! The quick view: `Space` on a session row the keys are on (Alt+1…9, then
//! the arrows) opens a dialog with what the session asks, or its last reply,
//! and a box to answer it, so a session can be read and answered without
//! opening it. `Up` and `Down` move to the session above or below.

use std::path::{Path, PathBuf};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::session_tree::keys::KeyRow;
use super::{Modal, Shell};
use crate::agent::Thread;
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

/// What Enter does with the reply box holding `text`, when the session waits
/// on a choice among `choices`: a choice's number picks it, other text is a
/// reply, and an empty box opens the session.
#[derive(Debug, PartialEq, Eq)]
enum Enter {
    Open,
    Choose(usize),
    Reply(String),
}

fn on_enter(text: &str, choices: usize) -> Enter {
    let text = text.trim();
    if text.is_empty() {
        return Enter::Open;
    }
    match text.parse::<usize>() {
        Ok(n) if (1..=choices).contains(&n) => Enter::Choose(n - 1),
        _ => Enter::Reply(text.to_string()),
    }
}

/// What the session waits on, with the choices the view can answer.
enum Waits {
    Permission {
        title: String,
        /// Option ids and names.
        options: Vec<(String, String)>,
    },
    Question {
        text: String,
        /// Empty when the view can't answer it: several questions, several
        /// answers to pick, or a password.
        options: Vec<String>,
    },
}

fn waits(t: &Thread) -> Option<Waits> {
    if let Some(p) = t.pending_permission() {
        return Some(Waits::Permission {
            title: p.title.clone(),
            options: p
                .options
                .iter()
                .map(|o| (o.id.clone(), o.name.clone()))
                .collect(),
        });
    }
    let q = t.pending_question()?;
    let first = q.questions.first()?;
    let one = q.questions.len() == 1 && !first.multi && !first.secret;
    Some(Waits::Question {
        text: first.question.clone(),
        options: if one {
            first.options.clone()
        } else {
            Vec::new()
        },
    })
}

impl Waits {
    fn choices(&self) -> usize {
        match self {
            Waits::Permission { options, .. } => options.len(),
            Waits::Question { options, .. } => options.len(),
        }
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
                    InputEvent::Changed => cx.notify(),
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
        let choices = self.waits(cx).map_or(0, |w| w.choices());
        match on_enter(&self.text(cx), choices) {
            Enter::Open => cx.emit(QuickViewEvent::Open),
            Enter::Choose(i) => self.choose(i, cx),
            Enter::Reply(text) => {
                self.input.update(cx, |i, cx| i.set_text(String::new(), cx));
                cx.emit(QuickViewEvent::Reply(text));
            }
        }
    }

    /// Answers what the session waits on with its choice `i`, as the card in
    /// the session would. The view stays, to show what comes next.
    fn choose(&mut self, i: usize, cx: &mut Context<Self>) {
        let (Some(thread), Some(waits)) = (self.thread.clone(), self.waits(cx)) else {
            return;
        };
        self.input.update(cx, |i, cx| i.set_text(String::new(), cx));
        thread.update(cx, |t, cx| match waits {
            Waits::Permission { options, .. } => {
                if let Some((id, _)) = options.get(i) {
                    t.respond_permission(id, cx);
                }
            }
            Waits::Question { options, .. } => {
                if let Some(answer) = options.get(i) {
                    t.answer_question(vec![answer.clone()], cx);
                }
            }
        });
        cx.notify();
    }

    fn body(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut body = div().flex().flex_col().gap(ui::sp(12.));
        let thread = self.thread.as_ref().map(|t| t.read(cx));
        if let Some(waits) = thread.and_then(waits) {
            let (asks, options): (String, Vec<String>) = match waits {
                Waits::Permission { title, options } => {
                    (title, options.into_iter().map(|(_, name)| name).collect())
                }
                Waits::Question { text, options } => (text, options),
            };
            body = body.child(ui::text(Type::Body, theme::content(), asks));
            if options.is_empty() {
                body = body.child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("quick-view-open-to-answer"),
                ));
            } else {
                let mut row = div().flex().flex_wrap().gap(ui::sp(8.));
                for (i, name) in options.into_iter().enumerate() {
                    let label = t!("quick-view-choice", number = i + 1, choice = name);
                    row = row.child(
                        ui::button(
                            SharedString::from(format!("quick-view-choice-{i}")),
                            label,
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, answers the session's own pending question.
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(i, cx))),
                    );
                }
                body = body.child(row);
            }
            return body;
        }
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let choices = self.waits(cx).is_some_and(|w| w.choices() > 0);
        ui::modal_panel("quick-view", WIDTH, self.title.clone())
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
                    .child(self.body(cx))
                    .child(ui::field().child(self.input.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(12.))
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(ui::key_hint(
                                &["↵"],
                                if choices {
                                    t!("quick-view-hint-choose")
                                } else {
                                    t!("quick-view-hint-send")
                                },
                            ))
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
        let place: SharedString = format!("{}/{}", project.name, env.name).into();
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

    #[test]
    fn enter_opens_picks_or_replies() {
        assert_eq!(on_enter("  ", 3), Enter::Open);
        assert_eq!(on_enter("2", 3), Enter::Choose(1));
        assert_eq!(on_enter(" 1 ", 1), Enter::Choose(0));
        // A number past the choices, or with nothing to choose, is a reply.
        assert_eq!(on_enter("4", 3), Enter::Reply("4".into()));
        assert_eq!(on_enter("0", 3), Enter::Reply("0".into()));
        assert_eq!(on_enter("2", 0), Enter::Reply("2".into()));
        assert_eq!(
            on_enter("use the second one", 2),
            Enter::Reply("use the second one".into())
        );
    }

    #[test]
    fn a_long_reply_is_cut_and_marked() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("abcdef", 3), "abc…");
        assert_eq!(cut("ñandú", 2), "ña…");
    }
}
