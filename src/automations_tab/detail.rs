//! The picked automation: what it does, where and when, and its History.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::automation::{
    Automation, Entry, MadeBy, Run, RunState, RunsIn, Trigger, approval, limits,
};
use crate::schedule;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon, icon_button};

use super::menus::Menu;
use super::rows::{self, Started};
use super::{AutomationsEvent, AutomationsTab, LIST_W, Question, Row, note, now};

/// Narrower than this, a run in History takes two lines.
const SLIM: f32 = 640.;

impl AutomationsTab {
    pub(super) fn render_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.picked.and_then(|id| self.row(id)).cloned() else {
            return div()
                .child(ui::text(
                    Type::Body,
                    theme::text_subtle(),
                    t!("automations-pick-one"),
                ))
                .into_any_element();
        };
        let a = &row.entry.automation;
        let project = self.project(a.project.as_deref());
        let gone = rows::environment_gone(&a.runs_in, project);
        let signed_out = self.around.need_github.contains(&a.id);
        let open = self.is_open(a.id);
        let asks = self.question(cx);
        let server = self.server_note(&row, cx);
        let column = || div().flex().flex_col().gap(ui::sp(16.));
        let about = column()
            .child(self.title(&row.entry, cx))
            .children(asks)
            .when(signed_out && open, |d| d.child(self.sign_in_note(&row, cx)))
            .child(well(a))
            .when(gone && open, |d| d.child(self.gone_note(a.id, cx)))
            .children(
                rows::never_runs(a)
                    .filter(|_| open)
                    .map(|why| self.never_note(a.id, why, cx)),
            )
            .child(self.facts(&row, cx))
            .children(self.history(a.id, cx));
        column()
            .children(server)
            .child(self.greyed(&row, about))
            .into_any_element()
    }

    fn title(&mut self, entry: &Entry, cx: &mut Context<Self>) -> gpui::Div {
        let a = &entry.automation;
        let id = a.id;
        let open = self.is_open(id);
        let switch_name = match &a.trigger {
            Trigger::Schedule(_) | Trigger::At { .. } | Trigger::ByHand => {
                t!("automations-scheduled-switch", name = a.name.clone())
            }
            trigger => t!("automations-event-switch", trigger = trigger.describe()),
        };
        let run_name = t!("automations-run-name-now", name = a.name.clone());
        let limited = (!a.on && entry.memory.off_by_limit).then(|| {
            div()
                .flex()
                .items_center()
                .gap(ui::sp(6.))
                .child(icon("alert-circle", 13.).text_color(theme::attention()))
                .child(ui::text(
                    Type::Label,
                    theme::attention().into(),
                    t!("automations-limited", count = limits::MOST_PER_HOUR),
                ))
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(ui::sp(12.))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .gap(ui::sp(12.))
                            .child(
                                div()
                                    .id("automation-title")
                                    .role(Role::Heading)
                                    .aria_label(a.name.clone())
                                    .min_w_0()
                                    .ty(Type::Title)
                                    .line_height(px(26.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::content())
                                    .child(a.name.clone()),
                            )
                            .child(
                                div()
                                    // The spring of the switch is kept by id: another
                                    // automation's starts where it belongs.
                                    .id(("automation-switch", id))
                                    .map(|d| ui::as_switch(d, switch_name, a.on))
                                    .flex_none()
                                    .mt(px(4.))
                                    .rounded_full()
                                    .when(open, |d| d.cursor_pointer())
                                    .map(ui::focusable)
                                    .child(ui::switch(a.on))
                                    // action: none, `arakun automation` turns it on and off.
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| this.set_on(id, cx)),
                                    ),
                            ),
                    )
                    .child(
                        ui::button_with(
                            "automation-run",
                            Some("play"),
                            t!("automations-run-now"),
                            ButtonKind::Outline,
                            open,
                        )
                        .aria_label(run_name)
                        // action: none, `arakun automation run` does it.
                        .on_click(cx.listener(move |this, _, window, cx| this.run(id, window, cx))),
                    )
                    .child(self.menu_button(
                        "automation-more",
                        Menu::Automation,
                        t!("automation-more", name = a.name.clone()),
                        cx,
                    )),
            )
            .children(limited)
    }

    fn sign_in_note(&self, row: &Row, cx: &mut Context<Self>) -> gpui::Div {
        if let Some(server) = self.server_of(row) {
            return note(
                "github",
                theme::content(),
                t!("automations-wait-github"),
                Some(t!(
                    "automations-server-signed-out",
                    server = server.name.to_string()
                )),
                Vec::new(),
            );
        }
        note(
            "github",
            theme::content(),
            t!("automations-wait-github"),
            Some(t!("automations-signed-out")),
            vec![
                ui::button(
                    "automations-sign-in",
                    t!("automations-sign-in"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, it opens the sign-in of the GitHub tab.
                .on_click(cx.listener(|_, _, _, cx| cx.emit(AutomationsEvent::SignIn)))
                .into_any_element(),
            ],
        )
    }

    fn gone_note(&self, id: u64, cx: &mut Context<Self>) -> gpui::Div {
        note(
            "alert-circle",
            theme::error().into(),
            t!("automations-skipped-environment-gone"),
            Some(t!("automations-gone-body")),
            vec![
                ui::button(
                    "automations-edit-where",
                    t!("automations-edit-where"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, it opens the form in this tab.
                .on_click(cx.listener(move |this, _, window, cx| this.edit(id, true, window, cx)))
                .into_any_element(),
            ],
        )
    }

    fn never_note(&self, id: u64, why: String, cx: &mut Context<Self>) -> gpui::Div {
        note(
            "alert-circle",
            theme::error().into(),
            t!("automations-never-runs"),
            Some(why.into()),
            vec![
                ui::button(
                    "automations-edit-when",
                    t!("automations-edit"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, it opens the form in this tab.
                .on_click(cx.listener(move |this, _, window, cx| this.edit(id, false, window, cx)))
                .into_any_element(),
            ],
        )
    }

    /// What is asked before something happens, at the top of the pane.
    pub(super) fn question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.picked.unwrap_or_default();
        let name = self
            .picked_entry()
            .map(|e| e.automation.name.clone())
            .unwrap_or_default();
        let cancel = |label: SharedString, cx: &mut Context<Self>| {
            ui::button("automations-no", label, ButtonKind::Ghost, true)
                // action: none, it closes a question of this tab.
                .on_click(cx.listener(|this, _, window, cx| this.close_question(window, cx)))
                .into_any_element()
        };
        let card = match self.question.as_ref()? {
            Question::Delete => note(
                "delete02",
                theme::error().into(),
                t!("automations-delete-ask", name = name),
                Some(t!("automations-delete-body")),
                vec![
                    ui::button(
                        "automations-delete",
                        t!("automations-delete"),
                        ButtonKind::Danger,
                        true,
                    )
                    // action: none, `arakun automation remove` does it.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.emit(AutomationsEvent::Delete(id));
                        this.close_question(window, cx);
                    }))
                    .into_any_element(),
                    cancel(t!("automations-cancel"), cx),
                ],
            ),
            Question::Merge(number) => note(
                "git-merge",
                theme::attention().into(),
                t!("automations-merge-ask", number = *number),
                Some(t!("automations-merge-body")),
                vec![
                    ui::button(
                        "automations-merge",
                        t!("automations-merge-now", number = *number),
                        ButtonKind::Primary,
                        true,
                    )
                    // action: none, `arakun automation run` does it.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.press_run(id, None, cx);
                        this.close_question(window, cx);
                    }))
                    .into_any_element(),
                    cancel(t!("automations-cancel"), cx),
                ],
            ),
            Question::Pull {
                number,
                error,
                busy,
                ..
            } => {
                let mut parts = vec![
                    ui::field()
                        .w(px(120.))
                        .child(ui::text(Type::Mono, theme::text_subtle(), "#"))
                        .child(div().flex_1().min_w_0().child(number.clone()))
                        .into_any_element(),
                    ui::button(
                        "automations-run-on",
                        t!("automations-run-now"),
                        ButtonKind::Primary,
                        !busy,
                    )
                    // action: none, `arakun automation run` does it.
                    .on_click(cx.listener(move |this, _, _, cx| this.run_on_pull(id, cx)))
                    .into_any_element(),
                    cancel(t!("automations-cancel"), cx),
                ];
                parts.extend(error.clone().map(|why| {
                    ui::text(Type::Label, theme::attention().into(), why)
                        .w_full()
                        .into_any_element()
                }));
                note(
                    "git-pull-request",
                    theme::text_muted(),
                    t!("automations-pull-ask"),
                    Some(t!("automations-pull-body")),
                    parts,
                )
            }
            Question::NotRun(why) => note(
                "alert-circle",
                theme::attention().into(),
                t!("automations-not-run"),
                Some(why.clone().into()),
                vec![
                    ui::button(
                        "automations-no",
                        t!("automations-close"),
                        ButtonKind::Outline,
                        true,
                    )
                    // action: none, it puts a note of this tab away.
                    .on_click(cx.listener(|this, _, window, cx| this.close_question(window, cx)))
                    .into_any_element(),
                ],
            ),
            Question::Drop(then) => {
                let then = *then;
                note(
                    "pencil-edit02",
                    theme::attention().into(),
                    t!("automations-drop-ask"),
                    Some(t!("automations-drop-body")),
                    vec![
                        ui::button(
                            "automations-drop",
                            t!("automations-drop"),
                            ButtonKind::Danger,
                            true,
                        )
                        // action: none, it closes the form of this tab.
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.drop_changes(then, window, cx)
                        }))
                        .into_any_element(),
                        cancel(t!("automations-keep-editing"), cx),
                    ],
                )
            }
        };
        let which = match self.question.as_ref()? {
            Question::Delete => "automations-ask-delete",
            Question::Pull { .. } => "automations-ask-pull",
            Question::Merge(_) => "automations-ask-merge",
            Question::Drop(_) => "automations-ask-drop",
            Question::NotRun(_) => "automations-not-run",
        };
        Some(
            ui::motion::enter(card, which, ui::motion::From::Above, 6., ui::motion::FAST)
                .into_any_element(),
        )
    }

    fn facts(&self, row: &Row, cx: &mut Context<Self>) -> gpui::Div {
        let entry = &row.entry;
        let a = &entry.automation;
        let now = now();
        let mut facts: Vec<(SharedString, AnyElement)> = Vec::new();
        let plain = |text: String| {
            ui::text(Type::Label, theme::content(), text)
                .min_w_0()
                .into_any_element()
        };
        if let Some(place) = self.place_line(a.project.as_deref(), &a.runs_in) {
            facts.push((t!("automations-runs-in"), plain(place)));
        }
        if !self.around.servers.is_empty() {
            let on = self.computer(&a.place).to_string();
            facts.push((t!("automations-runs-on"), plain(on)));
        }
        if a.on {
            if let Some(at) = row.next(now) {
                facts.push((t!("automations-fact-next"), plain(schedule::when(at, now))));
            } else if !entry.memory.note.is_empty() && !self.around.need_github.contains(&a.id) {
                facts.push((t!("automations-fact-now"), plain(entry.memory.note.clone())));
            }
            if let Some(at) = a.ends {
                facts.push((t!("automations-stops"), plain(schedule::when(at, now))));
            }
        }
        if a.made > 0 {
            let when = schedule::when(a.made, now);
            let made = match &a.made_by {
                MadeBy::You => plain(t!("automations-made-by-you", when = when).to_string()),
                MadeBy::Session(id) => self.made_by_session(id.clone(), when, cx),
            };
            facts.push((t!("automations-made-by"), made));
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .children(facts.into_iter().map(|(name, value)| {
                div()
                    .flex()
                    .items_start()
                    .gap(ui::sp(12.))
                    .child(
                        ui::text(Type::Label, theme::text_subtle(), name)
                            .w(px(92.))
                            .flex_none(),
                    )
                    .child(div().flex_1().min_w_0().child(value))
            }))
    }

    fn made_by_session(&self, session: String, when: String, cx: &mut Context<Self>) -> AnyElement {
        let title = self
            .around
            .sessions
            .iter()
            .find(|(s, _)| *s == session)
            .map(|(_, title)| title.clone());
        let Some(title) = title else {
            // Its session was deleted: only that one made it is known.
            return ui::text(
                Type::Label,
                theme::content(),
                t!("automations-made-by-session", when = when),
            )
            .into_any_element();
        };
        div()
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .child(
                div()
                    .id("automation-made-by")
                    .map(|d| ui::labelled(d, Role::Link, title.clone()))
                    .min_w_0()
                    .truncate()
                    .rounded(ui::rad(ui::RADIUS_SM))
                    .ty(Type::Label)
                    .text_color(theme::link())
                    .cursor_pointer()
                    .map(ui::focusable)
                    .child(title)
                    // action: none, it goes to a session as `arakun action` can.
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(AutomationsEvent::OpenSession(session.clone()));
                    })),
            )
            .child(ui::text(Type::Label, theme::text_subtle(), when).flex_none())
            .into_any_element()
    }

    /// `arakun · main checkout`.
    pub(super) fn place_line(
        &self,
        project: Option<&std::path::Path>,
        runs_in: &RunsIn,
    ) -> Option<String> {
        let path = project?;
        let known = self.project(Some(path));
        let name = known.map_or_else(|| rows::folder_name(path), |p| p.name.to_string());
        let environment = match runs_in {
            RunsIn::Environment(path) => Some(
                known
                    .and_then(|p| p.envs.iter().find(|e| &e.path == path))
                    .map_or_else(|| rows::folder_name(path), |e| e.name.to_string()),
            ),
            _ => None,
        };
        Some(approval::runs_in(runs_in, &name, environment.as_deref()))
    }

    // ---- History ----

    fn history(&mut self, id: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let runs: Vec<(SharedString, Run)> = self
            .history
            .iter()
            .map(|r| (SharedString::from(format!("run-{}", r.id)), r.clone()))
            .collect();
        if runs.is_empty() {
            return None;
        }
        let width = self.width.get() - if self.narrow() { 0. } else { LIST_W };
        let slim = width < SLIM;
        let list = SharedString::from(format!("history-{id}"));
        let rows: Vec<AnyElement> = self
            .history_rows
            .track(list, runs)
            .into_iter()
            .map(|at| {
                let row = self.run_row(&at.row, slim, cx);
                at.draw(0., vec![row])
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .child(
                    ui::text(Type::Heading, theme::content(), t!("automations-history"))
                        .mb(ui::sp(8.)),
                )
                .child(
                    div()
                        .id("automation-history")
                        .role(Role::List)
                        .aria_label(t!("automations-history"))
                        .flex()
                        .flex_col()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    fn run_row(&self, run: &Run, slim: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self.is_open(run.automation);
        let quiet = matches!(run.state, RunState::Skipped(_));
        let word = rows::state_word(&run.state);
        let when = schedule::when(run.started, now());
        let cause = rows::cause_line(run);
        let took = rows::took(run, now());
        let failure = rows::failure(run);
        let color = match &run.state {
            RunState::Failed(_) => theme::error().into(),
            RunState::WaitingOnYou => theme::needs_you(),
            RunState::Skipped(_) | RunState::Stopped | RunState::Queued => theme::text_subtle(),
            RunState::Running | RunState::Done => theme::content(),
        };
        let faded = if quiet {
            theme::text_subtle()
        } else {
            theme::text_muted()
        };
        let label = |color, text: String| ui::text(Type::Label, color, text);
        // The mark and the buttons center on the first line of text.
        let line_h = px(Type::Label.metrics().1);
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .w(px(10.))
            .h(line_h)
            .child(super::list::run_mark(&run.state, self.active && open));
        let goes_on = open
            && matches!(
                run.state,
                RunState::Queued | RunState::Running | RunState::WaitingOnYou
            );
        let run_id = run.id;
        let stop = goes_on.then(|| {
            icon_button(
                ("automation-stop", run_id),
                "square",
                12.,
                t!("automations-stop-run"),
            )
            // action: none, stopping its session or closing its terminal does it.
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AutomationsEvent::Stop(run_id))))
        });
        let open = rows::started(run)
            .filter(|to| self.is_there(run_id, to))
            .map(|to| {
                let name = match to {
                    Started::Session(_) => t!("automations-open-session"),
                    Started::Terminal(_) => t!("automations-open-terminal"),
                };
                ui::button(("automation-open", run_id), name, ButtonKind::Ghost, true)
                    .h(px(24.))
                    // action: none, it goes to a session or terminal as `arakun action` can.
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(match &to {
                            Started::Session(id) => AutomationsEvent::OpenSession(id.clone()),
                            Started::Terminal(number) => AutomationsEvent::OpenTerminal {
                                run: run_id,
                                number: *number,
                            },
                        })
                    }))
            });
        let buttons = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .h(line_h)
            .children(stop)
            .children(open);
        let why = failure.map(|why| label(theme::error().into(), why));
        let heard = [Some(word.clone()), Some(when.clone()), Some(cause.clone())];
        let heard: Vec<String> = heard
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect();
        let text = if slim {
            let line = match (cause.is_empty(), took) {
                (true, took) => took.unwrap_or_default(),
                (false, Some(took)) => format!("{cause} · {took}"),
                (false, None) => cause,
            };
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(8.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(ui::sp(2.))
                        .child(
                            div()
                                .flex()
                                .gap(ui::sp(4.))
                                .child(label(color, word))
                                .child(label(theme::text_subtle(), format!("· {when}"))),
                        )
                        .child(label(faded, line))
                        .children(why),
                )
                .child(buttons)
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(2.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(ui::sp(12.))
                        .child(label(color, word).w(px(96.)).flex_none())
                        .child(label(theme::text_subtle(), when).w(px(116.)).flex_none())
                        .child(label(faded, cause).flex_1().min_w_0())
                        .children(took.map(|t| label(theme::text_subtle(), t).flex_none()))
                        .child(buttons.min_w(px(104.))),
                )
                .children(why)
        };
        div()
            .id(("automation-run-row", run_id))
            .role(Role::ListItem)
            .aria_label(heard.join(", "))
            .flex()
            .flex_none()
            .gap(ui::sp(8.))
            .py(ui::sp(8.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(mark)
            .child(text)
            .into_any_element()
    }

    /// Whether what run `run` started is still open, to offer the way to it.
    fn is_there(&self, run: u64, to: &Started) -> bool {
        match to {
            Started::Session(session) => self.around.sessions.iter().any(|(s, _)| s == session),
            // Of a run before the last restart nothing is known, so a new
            // terminal with its number is not taken for its own.
            Started::Terminal(number) => self.around.terminals.contains(&(run, *number)),
        }
    }
}

/// How many lines a prompt or a command takes at most; the editor has it all.
const STEP_LINES: usize = 3;

/// WHEN, DO and THEN, as on the card that asks for an automation.
fn well(a: &Automation) -> gpui::Div {
    let lines = approval::lines(a).into_iter();
    ui::rule_box(lines.map(|(word, icon, text)| {
        let text = div().line_clamp(STEP_LINES).child(on_one_line(&text));
        (word, icon, text)
    }))
}

/// A prompt may have many lines, and blank ones.
fn on_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_one_line() {
        assert_eq!(
            on_one_line("Look for bugs.\n\n- List them."),
            "Look for bugs. - List them."
        );
    }
}
