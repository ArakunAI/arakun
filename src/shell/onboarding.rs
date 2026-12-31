//! The setup shown before the first project, and again from the palette.
//! Someone new first sees the raccoon while Arakun checks the machine; then
//! four steps sit under a bar along the top: the questions on the left, and
//! on the right the window itself, small and live, changing as they pick
//! (`crate::onboarding` holds the steps and what they look for).

use super::*;
use crate::connection::{Install, Status};
use crate::onboarding::{self, AgentRow, Readiness, Step};
use crate::sidebar::Preset;
use crate::t;
use crate::ui::ButtonKind;
use gpui::ElementId;

/// How wide the questions are: a column to read, not a page.
const FORM_W: f32 = 540.;
/// Below this window width the live preview gives its room to the questions.
const PREVIEW_MIN_W: f32 = 1080.;
/// The raccoon on the welcome, against the start screen's.
const FACE_SCALE: f32 = 0.6;
const FACE_W: f32 = 240.;
/// The welcome's column.
const WELCOME_W: f32 = 420.;
/// The step bar holds each step's answer from this window width, and its
/// own name from `BAR_TITLE_MIN_W`; below, they give way to the steps.
const BAR_ANSWERS_MIN_W: f32 = 1280.;
const BAR_TITLE_MIN_W: f32 = 1000.;
/// The longest an answer in the step bar gets before it is cut.
const BAR_ANSWER_MAX_W: f32 = 160.;
/// Palettes and sidebar layouts per row on the Look step.
const PALETTES_PER_ROW: usize = 4;
const PRESETS_PER_ROW: usize = 3;
/// The height of the GitHub CLI's sign-in on Connect: its questions and the
/// one-time code fit without scrolling.
const GH_SIGN_IN_H: f32 = 220.;

pub(super) struct Onboarding {
    steps: Vec<Step>,
    at: usize,
    /// No project yet when it opened. Otherwise it was opened again from the
    /// palette, and can simply be closed.
    fresh: bool,
    /// None while the disk is searched.
    agents: Option<Vec<AgentRow>>,
    /// None while `gh` is asked.
    github: Option<Status>,
    /// The GitHub CLI's sign-in, running in a terminal on Connect.
    gh_sign_in: Option<(Entity<TerminalView>, Subscription)>,
    /// Open the Phone tab once there is a project to hold it.
    pair_phone: bool,
    /// The crash reports switch on Connect.
    reports: bool,
    /// The colors as picked here, kept so quick picks build on each other
    /// while earlier ones are still being saved, and so drawing reads no file.
    look: crate::palettes::Saved,
    /// Connect has shown, so its switch is the answer about reports.
    reports_seen: bool,
    /// Connect asks where the person heard about Arakun: a first setup the
    /// download's note does not explain (`install_source::ask`).
    ask_heard: bool,
    /// Their answer, sent when the setup closes.
    heard: Option<crate::install_source::Heard>,
    /// The Project step's repository picker, made when the step first shows.
    picker: Option<(Entity<FolderPicker>, Subscription)>,
    face: Entity<crate::ascii_face::AsciiFace>,
    focus: FocusHandle,
}

impl Onboarding {
    fn step(&self) -> Step {
        self.steps[self.at]
    }

    /// The steps the bar counts: all but the welcome.
    fn questions(&self) -> impl Iterator<Item = (usize, Step)> + '_ {
        self.steps
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, s)| *s != Step::Welcome)
    }
}

impl Shell {
    /// Opens the setup at launch for someone new (`onboarding::opens_at_launch`).
    pub fn onboard_if_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if onboarding::opens_at_launch(self.has_projects(), onboarding::done()) {
            self.start_onboarding(window, cx);
        }
    }

    pub(super) fn start_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.onboarding.is_some() {
            return;
        }
        self.menu = None;
        self.env_menu_open = false;
        self.setup_tips = false;
        // An earlier "Pair after setup" still waiting for a project shows as
        // this setup's answer, which then replaces it.
        let pair_phone = std::mem::take(&mut self.phone_after_project);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let fresh = !self.has_projects();
        let reports =
            crate::telemetry::consent().is_some_and(|c| c != crate::telemetry::Consent::NONE);
        self.onboarding = Some(Onboarding {
            steps: onboarding::steps(fresh),
            at: 0,
            fresh,
            agents: None,
            github: None,
            gh_sign_in: None,
            pair_phone,
            reports,
            look: crate::palettes::load(),
            reports_seen: false,
            ask_heard: fresh && crate::install_source::ask(),
            heard: None,
            picker: None,
            face: cx.new(|cx| crate::ascii_face::AsciiFace::new(cx).scaled(FACE_SCALE)),
            focus,
        });
        self.onboarding_check_agents(cx);
        self.onboarding_check_github(cx);
        cx.notify();
    }

    fn onboarding_check_agents(&mut self, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        o.agents = None;
        cx.spawn(async move |this, cx| {
            let rows = cx
                .background_spawn(crate::guard::task(async { onboarding::find_agents() }))
                .await;
            let _ = this.update(cx, |this, cx| this.onboarding_found_agents(rows, cx));
        })
        .detach();
        cx.notify();
    }

    fn onboarding_found_agents(&mut self, rows: Vec<AgentRow>, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        // Someone new has picked nothing yet: start them on an agent that
        // can run here. A returning user's default is theirs.
        let pick = o
            .fresh
            .then(|| onboarding::pick(&rows, crate::model::default_agent()))
            .flatten();
        o.agents = Some(rows);
        if let Some(agent) = pick {
            self.onboarding_pick_agent(agent, cx);
        }
        cx.notify();
    }

    fn onboarding_pick_agent(&mut self, agent: AgentKind, cx: &mut Context<Self>) {
        if crate::model::default_agent() != agent {
            crate::model::set_default_agent(agent);
            self.save(cx);
        }
        cx.notify();
    }

    fn onboarding_check_github(&mut self, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        o.github = None;
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task_or(
                    async { onboarding::find_github() },
                    // The step then offers the sign-in and Check again.
                    |e| Status::Unknown {
                        why: e.to_string().into(),
                    },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(o) = this.onboarding.as_mut() {
                    o.github = Some(found);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs the GitHub CLI's sign-in in a terminal on Connect, the way the
    /// GitHub tab does, and asks `gh` again when it ends.
    fn onboarding_sign_in_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cmd) = self.github_sign_in(cx) else {
            return;
        };
        let home = crate::platform::home();
        let terminal = match Terminal::spawn(home.clone(), Some(cmd), cx) {
            Ok(t) => t,
            Err(e) => {
                eprintln!(
                    "arakun: could not start a shell in {}: {e:#}",
                    home.display()
                );
                return;
            }
        };
        let view = cx.new(|cx| TerminalView::new(terminal.clone(), window, cx));
        let events = cx.subscribe_in(&terminal, window, |this, _, ev: &TerminalEvent, _, cx| {
            if matches!(ev, TerminalEvent::Exited) {
                if let Some(o) = this.onboarding.as_mut() {
                    o.gh_sign_in = None;
                }
                this.onboarding_check_github(cx);
            }
        });
        window.focus(&view.focus_handle(cx), cx);
        if let Some(o) = self.onboarding.as_mut() {
            o.gh_sign_in = Some((view, events));
        }
        cx.notify();
    }

    fn onboarding_move(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_ref() else {
            return;
        };
        let to = o.at.saturating_add_signed(by).min(o.steps.len() - 1);
        self.onboarding_go(to, window, cx);
    }

    /// Shows step `to`. The Project step holds the repository picker, which
    /// takes the keys while it shows.
    fn onboarding_go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        o.at = to.min(o.steps.len() - 1);
        if o.step() == Step::Connect {
            o.reports_seen = true;
        }
        if o.step() != Step::Project {
            window.focus(&o.focus, cx);
        } else if let Some((picker, _)) = &o.picker {
            let field = picker.focus_handle(cx);
            window.focus(&field, cx);
        } else {
            let existing = self.projects.iter().map(|p| p.path.clone()).collect();
            let picker = cx.new(|cx| FolderPicker::new(existing, window, cx).inline());
            let sub =
                cx.subscribe_in(
                    &picker,
                    window,
                    |this, _, ev: &PickerEvent, window, cx| match ev {
                        PickerEvent::Picked(path, kind) => {
                            this.add_folder(path.clone(), *kind, window, cx)
                        }
                        // Esc in its field steps back, as it does on the other steps.
                        PickerEvent::Dismissed => this.onboarding_back(window, cx),
                        // The setup's picker is given no servers to offer.
                        PickerEvent::CloneOnServer { .. } => {}
                    },
                );
            if let Some(o) = self.onboarding.as_mut() {
                o.picker = Some((picker, sub));
            }
        }
        cx.notify();
    }

    /// Esc: the step before, or out of a setup opened again.
    fn onboarding_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_ref() else {
            return;
        };
        // The welcome is not a step to go back to, as Back doesn't offer it.
        if o.at > 0 && o.steps[o.at - 1] != Step::Welcome {
            self.onboarding_move(-1, window, cx);
        } else if !o.fresh {
            self.finish_onboarding(window, cx);
        }
    }

    /// A project was added. On the Project step that answers it, and the
    /// setup goes on; added any other way, the setup has done its job. After
    /// the setup, the first project opens the Phone tab it was asked for.
    pub(super) fn onboarding_project_added(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_ref() else {
            if std::mem::take(&mut self.phone_after_project) {
                self.open_phone_tab(window, cx);
            }
            return;
        };
        if o.step() == Step::Project && o.at + 1 < o.steps.len() {
            self.onboarding_move(1, window, cx);
        } else {
            self.finish_onboarding(window, cx);
        }
    }

    /// A change to the colors, applied at once and kept with the palettes.
    fn onboarding_change_look(
        &mut self,
        change: impl FnOnce(&mut crate::palettes::Saved),
        cx: &mut Context<Self>,
    ) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        let before = o.look.clone();
        change(&mut o.look);
        if o.look == before {
            return;
        }
        let saved = o.look.clone();
        crate::palettes::apply(&saved);
        let version = crate::palettes::next_version();
        cx.background_spawn(crate::guard::task(async move {
            crate::palettes::store_version(&saved, version);
        }))
        .detach();
        cx.refresh_windows();
        cx.notify();
    }

    /// The crash reports switch, answered as the dialog answers it: followed
    /// for this run either way; unsaved, the question comes back next launch.
    fn onboarding_toggle_reports(&mut self, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        o.reports = !o.reports;
        set_reports(o.reports);
        cx.notify();
    }

    /// Picks an answer to where they heard about Arakun, or takes it back.
    fn onboarding_pick_heard(
        &mut self,
        heard: crate::install_source::Heard,
        cx: &mut Context<Self>,
    ) {
        let Some(o) = self.onboarding.as_mut() else {
            return;
        };
        o.heard = (o.heard != Some(heard)).then_some(heard);
        cx.notify();
    }

    /// Adds what the Project step's picker has highlighted.
    fn onboarding_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((picker, _)) = self.onboarding.as_ref().and_then(|o| o.picker.as_ref()) {
            picker.clone().update(cx, |p, cx| p.add_target(window, cx));
        }
    }

    /// What Enter does on the step in view, when no field has the keys.
    fn onboarding_advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.as_ref() else {
            return;
        };
        match o.step() {
            // As in the picker's field: Enter adds what it has highlighted.
            Step::Project => self.onboarding_add(window, cx),
            _ if o.at + 1 == o.steps.len() => self.finish_onboarding(window, cx),
            _ => self.onboarding_move(1, window, cx),
        }
    }

    /// Closes the setup for good: finished, or skipped. Someone who saw the
    /// crash reports switch and left it off has answered no; the question is
    /// still asked when the step was passed over.
    pub(super) fn finish_onboarding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.onboarding.take() else {
            return;
        };
        let outcome = match (o.fresh, self.has_projects()) {
            (false, _) => "reopened",
            // l10n: a telemetry value, not shown.
            (true, true) => "project added",
            (true, false) => "skipped",
        };
        // The step it ended on shows where people who skip leave.
        crate::telemetry::capture(
            crate::telemetry::events::ONBOARDING_FINISHED,
            &[("outcome", outcome), ("step", o.step().label())],
        );
        // Before the reports answer below, so it waits for it as the rest do.
        if let Some(heard) = o.heard {
            crate::install_source::send_answer(heard);
        }
        if o.reports_seen
            && crate::telemetry::should_ask()
            && crate::telemetry::env_override().is_none()
        {
            set_reports(o.reports);
        }
        cx.background_spawn(crate::guard::task(async { onboarding::set_done() }))
            .detach();
        for view in onboarding::views_set_up(o.fresh, o.github.as_ref(), o.pair_phone) {
            self.views
                .extensions
                .update(cx, |v, cx| v.set_view(view, true, cx));
        }
        if self.has_projects() {
            // Someone new lands on the start screen with a few keys to know.
            self.setup_tips = o.fresh;
            self.phone_after_project = false;
            self.focus_composer(window, cx);
            if o.pair_phone {
                self.open_phone_tab(window, cx);
            }
        } else {
            // Pairing needs a project; it waits for the first one.
            self.phone_after_project = o.pair_phone;
            window.focus(&self.focus, cx);
        }
        self.ask_telemetry(window, cx);
        self.open_pending_survey(window, cx);
        cx.notify();
    }

    /// Where the keys go while the setup shows, for a dialog that closes over it.
    pub(super) fn onboarding_focus(&self) -> Option<&FocusHandle> {
        self.onboarding.as_ref().map(|o| &o.focus)
    }

    // -----------------------------------------------------------------------
    // Drawing

    pub(super) fn render_onboarding(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let o = self.onboarding.as_ref()?;
        let page = if o.step() == Step::Welcome {
            self.onboarding_welcome(o, window, cx)
        } else {
            self.onboarding_page(o, window, cx)
        };
        Some(
            div()
                .id("onboarding")
                .map(crate::ui::stop_window_move)
                .track_focus(&o.focus)
                .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                    // The picker's field has its own Enter and Esc.
                    if !this
                        .onboarding
                        .as_ref()
                        .is_some_and(|o| o.focus.is_focused(window))
                    {
                        return;
                    }
                    match ev.keystroke.key.as_str() {
                        "enter" => this.onboarding_advance(window, cx),
                        "escape" => this.onboarding_back(window, cx),
                        _ => {}
                    }
                }))
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(page)
                .into_any_element(),
        )
    }

    /// The bar along the top: the window moves by it, the traffic lights sit
    /// in it on macOS, and it holds the steps and the way out.
    fn onboarding_bar(
        &self,
        o: &Onboarding,
        steps: Option<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let leave = ui::button(
            "onboarding-skip",
            if o.fresh {
                t!("onboarding-skip")
            } else {
                t!("onboarding-close")
            },
            ButtonKind::Ghost,
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| this.finish_onboarding(window, cx)));
        let stop = |d: gpui::Div| {
            // A press on a step or a button isn't a drag of the window.
            d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ui::BAR_H))
            .pl(ui::icon_inset().max(crate::ui::traffic_lights_inset(window)))
            .gap(ui::sp(16.))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                crate::ui::drag_window(ev, window)
            })
            .when(cfg!(windows), |d| {
                d.window_control_area(WindowControlArea::Drag)
            })
            .when_some(steps, |d, steps| {
                d.when(window.viewport_size().width >= px(BAR_TITLE_MIN_W), |d| {
                    d.child(
                        ui::text(ui::Type::Label, theme::text(), t!("onboarding-bar-title"))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_none(),
                    )
                })
                .child(stop(div().flex().min_w_0().overflow_hidden().child(steps)))
            })
            .child(div().flex_1())
            .child(stop(div().flex().child(leave)))
            .when(cfg!(not(target_os = "macos")), |d| {
                d.child(
                    caption_buttons()
                        .child(
                            window_button("win-min", "minus-sign", 14., false)
                                .on_click(|_, window, _| window.minimize_window()),
                        )
                        .child(max_button(window.is_maximized()))
                        .child(
                            window_button("win-close", "cancel01", 14., true)
                                .on_click(|_, window, cx| crate::background::close(window, cx)),
                        ),
                )
            })
    }

    /// The steps in a row, each with the answer it recorded once done. A
    /// step already seen can be gone back to; ahead goes through Next.
    fn onboarding_steps(
        &self,
        o: &Onboarding,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let answers = window.viewport_size().width >= px(BAR_ANSWERS_MIN_W);
        let mut row = div().flex().items_center().gap(ui::sp(4.));
        for (n, (i, step)) in o.questions().enumerate() {
            let (now, done) = (i == o.at, i < o.at);
            if n > 0 {
                row = row.child(ui::icon("arrow-right01", 12.).text_color(theme::text_faint()));
            }
            let mark = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded_full()
                .ty(ui::Type::Caption)
                .font_family(theme::FONT_MONO);
            let mark = if done {
                mark.border_1()
                    .border_color(theme::border_subtle())
                    .child(ui::icon("tick02", 12.).text_color(theme::success()))
            } else if now {
                mark.bg(theme::content())
                    .text_color(theme::background())
                    .child((n + 1).to_string())
            } else {
                mark.border_1()
                    .border_color(theme::border())
                    .text_color(theme::text_faint())
                    .child((n + 1).to_string())
            };
            let value = (done && answers)
                .then(|| self.onboarding_answer(o, step))
                .flatten();
            row = row.child(
                div()
                    .id(("onboarding-to", i))
                    .flex()
                    .flex_none()
                    .whitespace_nowrap()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(ui::BUTTON_H))
                    .pl(ui::sp(4.))
                    .pr(ui::sp(12.))
                    .rounded_full()
                    .ty(ui::Type::Label)
                    .text_color(if done {
                        theme::text_muted()
                    } else {
                        theme::text_subtle()
                    })
                    .when(now, |d| {
                        d.bg(theme::fill_selected())
                            .text_color(theme::text())
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(done, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(theme::fill_hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.onboarding_go(i, window, cx)
                            }))
                    })
                    .child(mark)
                    .child(step.name())
                    .when_some(value, |d, v| {
                        d.child(
                            ui::text(ui::Type::Caption, theme::text_faint(), v)
                                .max_w(px(BAR_ANSWER_MAX_W))
                                .truncate(),
                        )
                    }),
            );
        }
        row.into_any_element()
    }

    /// What a step recorded, for the bar and the preview's label.
    fn onboarding_answer(&self, o: &Onboarding, step: Step) -> Option<SharedString> {
        match step {
            Step::Welcome | Step::Connect => None,
            Step::Agents => Some(crate::model::default_agent().label().into()),
            Step::Project => Some(if self.has_projects() {
                self.project().name.clone()
            } else {
                t!("onboarding-answer-project-later")
            }),
            Step::Look => {
                let palette = o.look.active().name;
                let palette = palette.trim_start_matches("Arakun ").to_string();
                Some(match self.sidebar_preset() {
                    Some(p) => t!(
                        "onboarding-answer-look",
                        palette = palette,
                        layout = p.label().to_string()
                    ),
                    None => palette.into(),
                })
            }
        }
    }

    /// The first thing someone new sees: the raccoon, one line, and what
    /// Arakun found on the machine as it looks.
    fn onboarding_welcome(
        &self,
        o: &Onboarding,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut found = ui::surface_card()
            .gap(ui::sp(2.))
            .p(ui::sp(12.))
            .child(ui::overline(&t!("onboarding-welcome-checking")).pb(ui::sp(8.)));
        match &o.agents {
            None => {
                found = found.child(scan_row(
                    None,
                    t!("onboarding-welcome-agents"),
                    t!("onboarding-welcome-looking"),
                ))
            }
            Some(rows) => {
                for row in rows {
                    let says = match row.state {
                        Readiness::Ready => t!("onboarding-welcome-agent-ready"),
                        Readiness::OnFirstUse => t!("onboarding-welcome-agent-first-use"),
                        Readiness::Missing => t!("onboarding-welcome-agent-missing"),
                    };
                    found = found.child(scan_row(
                        Some(row.state != Readiness::Missing),
                        row.agent.label(),
                        says,
                    ));
                }
            }
        }
        let (gh_found, gh_says) = match o.github.as_ref().map(gh_state) {
            None => (None, t!("onboarding-welcome-github-asking")),
            Some(Gh::Ready) => (Some(true), t!("onboarding-welcome-github-signed-in")),
            Some(Gh::SignIn) => (Some(false), t!("onboarding-welcome-github-signed-out")),
            Some(Gh::Missing(_)) => (Some(false), t!("onboarding-github-no-gh")),
            Some(Gh::Offline) => (Some(false), t!("onboarding-welcome-github-offline")),
        };
        found = found.child(scan_row(gh_found, "GitHub", gh_says));
        let start = ui::button(
            "onboarding-start",
            t!("onboarding-start"),
            ButtonKind::Primary,
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| this.onboarding_move(1, window, cx)));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.onboarding_bar(o, None, window, cx))
            .child(
                div()
                    .id("onboarding-welcome")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .items_center()
                    .px(ui::sp(24.))
                    .pb(ui::sp(24.))
                    .child(div().flex_shrink(1.).flex_basis(px(64.)).min_h(px(16.)))
                    .child(div().flex_none().w(px(FACE_W)).child(o.face.clone()))
                    .child(
                        ui::text(ui::Type::Display, theme::text(), Step::Welcome.title())
                            .mt(ui::sp(16.))
                            .text_center(),
                    )
                    .child(
                        ui::text(
                            ui::Type::Body,
                            theme::text_subtle(),
                            t!("onboarding-welcome-intro"),
                        )
                        .mt(ui::sp(8.))
                        .max_w(px(WELCOME_W))
                        .text_center(),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(WELCOME_W))
                            .mt(ui::sp(32.))
                            .child(found),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(16.))
                            .mt(ui::sp(24.))
                            .child(keys_hint(&["Enter"], t!("onboarding-welcome-enter-hint")))
                            .child(start),
                    ),
            )
            .into_any_element()
    }

    /// A step: the bar, then the questions beside the live preview.
    fn onboarding_page(
        &self,
        o: &Onboarding,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step = o.step();
        let title = match step {
            Step::Project if !o.fresh => t!("onboarding-project-title-again"),
            step => step.title(),
        };
        let body = match step {
            Step::Welcome => div().into_any_element(),
            Step::Agents => self.onboarding_agents(o, cx),
            Step::Project => match &o.picker {
                Some((picker, _)) => picker.clone().into_any_element(),
                None => div().into_any_element(),
            },
            Step::Look => self.onboarding_look(o, cx),
            Step::Connect => self.onboarding_connect(o, cx),
        };
        let wide = window.viewport_size().width >= px(PREVIEW_MIN_W);
        let form = div()
            .flex()
            .flex_col()
            .min_h_0()
            .when(wide, |d| d.flex_none().w(px(FORM_W)))
            .when(!wide, |d| d.flex_1().min_w_0())
            .child(
                div()
                    .id("onboarding-step")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(ui::sp(24.))
                    .px(ui::sp(40.))
                    .pt(ui::sp(48.))
                    .pb(ui::sp(24.))
                    // Not `ui::page_title`, which cuts a long title: a translated
                    // question can be longer than the English and has to wrap.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(ui::sp(4.))
                            .child(ui::text(ui::Type::Title, theme::content(), title))
                            .child(ui::text(ui::Type::Body, theme::text_subtle(), step.blurb())),
                    )
                    .child(body),
            )
            .child(self.onboarding_footer(o, cx));
        let sheet = ui::card()
            .flex()
            .flex_1()
            .min_h_0()
            .bg(theme::sheet())
            .child(form)
            .when(wide, |d| d.child(self.onboarding_preview(o, window, cx)));
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.onboarding_bar(o, Some(self.onboarding_steps(o, window, cx)), window, cx))
            .child(sheet)
            .into_any_element()
    }

    /// The window as it will look, drawn small: the real sidebar, and the
    /// start screen beside it. It only shows; clicks don't reach it.
    fn onboarding_preview(
        &self,
        o: &Onboarding,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agent = crate::model::default_agent();
        let project = self.has_projects().then(|| self.project().name.clone());
        let note: SharedString = match o.step() {
            Step::Welcome | Step::Agents => {
                t!("onboarding-preview-agent", agent = agent.label())
            }
            Step::Project => match &project {
                Some(name) => t!("onboarding-preview-project", project = name.to_string()),
                None => t!("onboarding-preview-no-project"),
            },
            Step::Look => self.onboarding_answer(o, Step::Look).unwrap_or_default(),
            Step::Connect => match &o.github {
                Some(s) if s.is_ready() => t!("onboarding-preview-github"),
                _ => t!("onboarding-preview-nothing-connected"),
            },
        };
        let heading = match &project {
            Some(name) => t!(
                "onboarding-preview-heading-project",
                project = name.to_string()
            ),
            None => t!("onboarding-preview-heading"),
        };
        let composer = div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .child(ui::text(
                ui::Type::Body,
                theme::text_faint(),
                super::composer::placeholder(agent, None, false, None),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .ty(ui::Type::Label)
                    .text_color(theme::text_muted())
                    .child(agent.icon(14.))
                    .child(agent.label()),
            );
        let tab = div()
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .h(px(ui::BUTTON_H))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS))
            .bg(theme::fill_selected())
            .ty(ui::Type::Label)
            .child(agent.icon(14.))
            .child(t!("onboarding-preview-new-session"));
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(ui::BAR_H))
                    .child(tab),
            )
            .child(
                ui::card()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .justify_center()
                    .px(ui::sp(24.))
                    .pb(ui::sp(48.))
                    .bg(theme::sheet())
                    .child(
                        ui::text(ui::Type::Title, theme::text(), heading)
                            .px(ui::sp(8.))
                            .mb(ui::sp(12.)),
                    )
                    .child(composer),
            );
        let rail_right = self.sidebar.style.side == crate::sidebar::Side::Right;
        let app = div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(crate::ui::window_gap_px())
            .p(crate::ui::window_gap_px())
            .rounded(ui::rad(ui::RADIUS_XL))
            .border_1()
            .border_color(theme::border())
            .bg(theme::window_bg())
            .overflow_hidden()
            .when(!rail_right, |d| d.child(self.render_rail(window, cx)))
            .child(main)
            .when(rail_right, |d| d.child(self.render_rail(window, cx)));
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ui::sp(16.))
            .m(ui::sp(8.))
            .p(ui::sp(24.))
            .rounded(ui::nested(ui::RADIUS_XL, 8.))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::background())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(div().size(px(6.)).rounded_full().bg(theme::success()))
                    .child(ui::text(
                        ui::Type::Overline,
                        theme::text_subtle(),
                        t!("onboarding-preview-caption", note = note.to_string()).to_uppercase(),
                    )),
            )
            .child(app)
            .child(
                div()
                    .id("onboarding-preview-cover")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude(),
            )
            .into_any_element()
    }

    /// The keys, then Back and the step's main button, which names where it
    /// goes.
    fn onboarding_footer(&self, o: &Onboarding, cx: &mut Context<Self>) -> gpui::Div {
        let step = o.step();
        let mut actions = div().flex().items_center().gap(ui::sp(8.));
        if o.at > 0 && o.steps[o.at - 1] != Step::Welcome {
            actions = actions.child(
                ui::button(
                    "onboarding-back",
                    t!("onboarding-back"),
                    ButtonKind::Ghost,
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| this.onboarding_move(-1, window, cx))),
            );
        }
        let next_label = o.steps.get(o.at + 1).map(|next| next.next());
        let next = |label: SharedString, kind: ButtonKind| {
            ui::button("onboarding-next", label, kind, true)
                .on_click(cx.listener(|this, _, window, cx| this.onboarding_move(1, window, cx)))
        };
        actions = match (step, next_label) {
            (Step::Project, Some(next_label)) => {
                let target = o
                    .picker
                    .as_ref()
                    .and_then(|(p, _)| p.read(cx).target_name());
                let label = match &target {
                    Some(name) => t!("onboarding-add-named", project = name.to_string()),
                    None => t!("onboarding-add-project"),
                };
                let can = target.is_some();
                let add = ui::button_with(
                    "onboarding-add",
                    Some("folder-add"),
                    label,
                    ButtonKind::Primary,
                    can,
                )
                .max_w(px(240.))
                .when(can, |d| {
                    d.on_click(cx.listener(|this, _, window, cx| this.onboarding_add(window, cx)))
                });
                let skip = if self.has_projects() {
                    next_label
                } else {
                    t!("onboarding-not-now")
                };
                actions.child(next(skip, ButtonKind::Ghost)).child(add)
            }
            (_, Some(next_label)) => actions.child(next(next_label, ButtonKind::Primary)),
            (_, None) => {
                let label = match (o.fresh, self.has_projects()) {
                    (true, true) => t!(
                        "onboarding-open-project",
                        project = self.project().name.to_string()
                    ),
                    _ => t!("onboarding-done"),
                };
                actions.child(
                    ui::button("onboarding-done", label, ButtonKind::Primary, true)
                        .max_w(px(240.))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.finish_onboarding(window, cx)),
                        ),
                )
            }
        };
        let hints = match step {
            Step::Project => div(),
            _ => div()
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .child(keys_hint(
                    &["Enter"],
                    match (o.at + 1 == o.steps.len(), o.fresh && self.has_projects()) {
                        (true, true) => t!("onboarding-hint-open"),
                        (true, false) => t!("onboarding-hint-done"),
                        (false, _) => t!("onboarding-hint-next"),
                    },
                ))
                .child(keys_hint(&["Esc"], t!("onboarding-hint-back"))),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(12.))
            .h(px(64.))
            .px(ui::sp(40.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(hints.flex_1())
            .child(actions)
    }

    fn onboarding_agents(&self, o: &Onboarding, cx: &mut Context<Self>) -> AnyElement {
        let Some(rows) = &o.agents else {
            return ui::loading(t!("onboarding-agents-looking")).into_any_element();
        };
        let picked = crate::model::default_agent();
        let usable = rows
            .iter()
            .filter(|r| r.state != Readiness::Missing)
            .count();
        let summary = div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .child(ui::icon("checkmark-circle02", 12.).text_color(theme::success()))
            .child(
                ui::text(
                    ui::Type::Mono,
                    theme::text_faint(),
                    t!(
                        "onboarding-agents-found",
                        found = usable,
                        total = rows.len()
                    ),
                )
                .flex_1()
                .min_w_0(),
            )
            .child(
                ui::button(
                    "onboarding-agents-again",
                    t!("onboarding-check-again"),
                    ButtonKind::Ghost,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.onboarding_check_agents(cx))),
            );
        let mut list = ui::surface_card().p(ui::sp(4.)).gap(ui::sp(2.));
        for (i, row) in rows.iter().enumerate() {
            let agent = row.agent;
            let usable = row.state != Readiness::Missing;
            let on = usable && picked == agent;
            let says = match row.state {
                Readiness::Ready => t!("onboarding-agent-ready"),
                Readiness::OnFirstUse => t!("onboarding-agent-first-use"),
                Readiness::Missing => t!("onboarding-agent-missing"),
            };
            let says = match agent.formerly() {
                Some(formerly) => format!("{says} · {formerly}").into(),
                None => says,
            };
            let line = pick_row(
                ("onboarding-agent", i),
                agent.icon(16.),
                agent.label(),
                says,
                on,
            );
            list = list.child(if usable {
                let tag = (row.state == Readiness::OnFirstUse)
                    .then(|| ui::tag(t!("onboarding-agent-first-use-badge"), ui::Tone::Neutral));
                line.cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.onboarding_pick_agent(agent, cx)),
                    )
                    .when_some(tag, |d, tag| d.child(tag))
                    .child(ui::radio(on))
            } else {
                // Nothing to pick, only where to get it.
                let (_, url) = onboarding::install_link(agent);
                let label = onboarding::install_label(agent);
                line.text_color(theme::text_subtle()).child(
                    link(("onboarding-agent-get", i), label).on_click(|_, _, cx| cx.open_url(url)),
                )
            });
        }
        let also = o.github.as_ref().is_some_and(Status::is_ready).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .ty(ui::Type::Body)
                .text_color(theme::text_muted())
                .child(ui::overline(&t!("onboarding-agents-also-found")).pl(ui::sp(4.)))
                .child(found_point("github", t!("onboarding-agents-also-github")))
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(summary)
            .child(list)
            .when_some(also, |d, also| d.child(also))
            .child(note(t!("onboarding-agents-sign-in-note")))
            .into_any_element()
    }

    fn onboarding_look(&self, o: &Onboarding, cx: &mut Context<Self>) -> AnyElement {
        let light = theme::mode() == theme::Mode::Light;
        let mode =
            |id: &'static str, label: SharedString, on: bool| {
                ui::segment(id, None, label, on == light).on_click(cx.listener(
                    move |this, _, _, cx| this.onboarding_change_look(|s| s.light = on, cx),
                ))
            };
        let scheme = ui::segmented()
            .child(mode("onboarding-dark", t!("onboarding-look-dark"), false))
            .child(mode("onboarding-light", t!("onboarding-look-light"), true))
            .into_any_element();
        let active = o.look.active().id;
        let palettes: Vec<AnyElement> = theme::Palette::built_in()
            .into_iter()
            .enumerate()
            .map(|(i, p)| palette_tile(i, &p, p.id == active, cx))
            .collect();
        let current = self.sidebar_preset();
        let presets: Vec<AnyElement> = Preset::ALL
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let on = current == Some(p);
                div()
                    .id(("onboarding-preset", i))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(2.))
                    .py(ui::sp(8.))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(if on {
                        theme::active().opacity(0.55)
                    } else {
                        theme::border_subtle()
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fill_hover()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(4.))
                            .child(
                                ui::text(ui::Type::Label, theme::text(), p.label())
                                    .font_weight(FontWeight::MEDIUM)
                                    .flex_1(),
                            )
                            .when(on, |d| {
                                d.child(ui::icon("tick02", 12.).text_color(theme::active()))
                            }),
                    )
                    .child(ui::text(
                        ui::Type::Caption,
                        theme::text_subtle(),
                        preset_blurb(p),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| this.apply_sidebar_preset(p, cx)))
                    .into_any_element()
            })
            .collect();
        let group = |name: SharedString, end: AnyElement, rows: gpui::Div| {
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .min_h(px(ui::BUTTON_H))
                        .child(ui::overline(&name).pl(ui::sp(4.)))
                        .child(end),
                )
                .child(rows)
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(24.))
            .child(group(
                t!("onboarding-look-color-scheme"),
                scheme,
                grid(palettes, PALETTES_PER_ROW),
            ))
            .child(group(
                t!("onboarding-look-sidebar"),
                ui::text(
                    ui::Type::Caption,
                    theme::text_faint(),
                    t!("onboarding-look-sidebar-hint"),
                )
                .into_any_element(),
                grid(presets, PRESETS_PER_ROW),
            ))
            .into_any_element()
    }

    fn onboarding_connect(&self, o: &Onboarding, cx: &mut Context<Self>) -> AnyElement {
        use crate::telemetry_dialog::{DETAILS_URL, POINTS, point};
        let gh = o.github.as_ref().map(gh_state);
        let github = match &gh {
            None => ui::spinner(14., theme::text_faint()).into_any_element(),
            Some(Gh::Ready) => {
                ui::tag(t!("onboarding-github-connected"), ui::Tone::Success).into_any_element()
            }
            Some(found) => {
                let again = ui::button(
                    "onboarding-gh-again",
                    t!("onboarding-check-again"),
                    ButtonKind::Ghost,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.onboarding_check_github(cx)));
                let fix = match found {
                    // Its terminal shows below while it runs.
                    _ if o.gh_sign_in.is_some() => None,
                    Gh::SignIn => Some(
                        ui::button_with(
                            "onboarding-gh-sign-in",
                            Some("github"),
                            t!("onboarding-github-sign-in"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.onboarding_sign_in_github(window, cx)
                        })),
                    ),
                    Gh::Missing(url) => {
                        let url = url.clone();
                        Some(
                            ui::button_with(
                                "onboarding-gh-get",
                                Some("link-square02"),
                                t!("onboarding-github-get-gh"),
                                ButtonKind::Outline,
                                true,
                            )
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }
                    Gh::Offline | Gh::Ready => None,
                };
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(again)
                    .children(fix)
                    .into_any_element()
            }
        };
        let github_says = match &gh {
            Some(Gh::SignIn) => t!("onboarding-github-needs-sign-in"),
            Some(Gh::Missing(_)) => t!("onboarding-github-no-gh"),
            Some(Gh::Offline) => t!("onboarding-github-offline"),
            _ => t!("onboarding-github-about"),
        };
        let gh_terminal = o.gh_sign_in.as_ref().map(|(view, _)| {
            div()
                .h(px(GH_SIGN_IN_H))
                .mx(ui::sp(8.))
                .mb(ui::sp(8.))
                .overflow_hidden()
                .rounded(ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border_subtle())
                .child(view.clone())
        });
        let phone = if o.fresh {
            div()
                .id("onboarding-phone")
                .map(|d| ui::as_switch(d, t!("onboarding-phone-pair-later"), o.pair_phone))
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .cursor_pointer()
                .child(ui::text(
                    ui::Type::Label,
                    theme::text_muted(),
                    t!("onboarding-phone-pair-later"),
                ))
                .child(ui::switch(o.pair_phone))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(o) = this.onboarding.as_mut() {
                        o.pair_phone = !o.pair_phone;
                        cx.notify();
                    }
                }))
                .into_any_element()
        } else {
            ui::button(
                "onboarding-phone",
                t!("onboarding-phone-open-tab"),
                ButtonKind::Outline,
                true,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                if let Some(o) = this.onboarding.as_mut() {
                    o.pair_phone = true;
                }
                this.finish_onboarding(window, cx);
            }))
            .into_any_element()
        };
        // An environment variable decides for the user: show what it decided,
        // which can be on as well as off, and leave the switch where it is.
        let forced = crate::telemetry::env_override();
        let forced_on = crate::telemetry::effective() != crate::telemetry::Consent::NONE;
        // Crashes without usage counts, or the other way round, was chosen in
        // Settings: one switch can't say that, and a click would overwrite it.
        let split = crate::telemetry::consent().is_some_and(|c| {
            c != crate::telemetry::Consent::ALL && c != crate::telemetry::Consent::NONE
        });
        let reports_says: SharedString = match (forced, o.reports) {
            // The variable wins over the saved answer, split or not.
            (Some(var), _) if forced_on => t!("onboarding-reports-forced-on", variable = var),
            (Some(var), _) => t!("onboarding-reports-forced-off", variable = var),
            (None, _) if split => t!("onboarding-reports-split"),
            (None, true) => t!("onboarding-reports-on"),
            (None, false) => t!("onboarding-reports-off"),
        };
        let fixed = forced.is_some() || split;
        let shown_on = if forced.is_some() {
            forced_on
        } else if split {
            true
        } else {
            o.reports
        };
        let reports = div()
            .id("onboarding-reports")
            .map(|d| ui::as_switch(d, t!("onboarding-reports-title"), shown_on))
            .flex()
            .child(ui::switch(shown_on))
            .when(fixed, |d| d.opacity(0.5))
            .when(!fixed, |d| {
                d.cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.onboarding_toggle_reports(cx)))
            })
            .into_any_element();
        let row = |id: &'static str,
                   icon_name: &'static str,
                   name: SharedString,
                   says: SharedString,
                   end: AnyElement| {
            let lead = ui::icon(icon_name, 16.).text_color(theme::text_muted());
            pick_row(id, lead.into_any_element(), name, says, false).child(end)
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(24.))
            .child(
                ui::surface_card()
                    .p(ui::sp(4.))
                    .gap(ui::sp(2.))
                    .child(row(
                        "onboarding-gh",
                        "github",
                        "GitHub".into(),
                        github_says,
                        github,
                    ))
                    .children(gh_terminal)
                    .child(row(
                        "onboarding-phone-row",
                        "signal-full02",
                        t!("onboarding-phone-title"),
                        if o.fresh && !self.has_projects() {
                            t!("onboarding-phone-about-later")
                        } else {
                            t!("onboarding-phone-about")
                        },
                        phone,
                    ))
                    .child(row(
                        "onboarding-reports-row",
                        "shield-alert",
                        t!("onboarding-reports-title"),
                        reports_says,
                        reports,
                    )),
            )
            .when(o.ask_heard, |d| d.child(self.onboarding_heard(o.heard, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(8.))
                    .ty(ui::Type::Body)
                    .text_color(theme::text_muted())
                    .child(ui::overline(&t!("onboarding-reports-holds")).pl(ui::sp(4.)))
                    .children(POINTS.map(|(icon_name, text)| point(icon_name, text.get())))
                    .child(
                        // In line with the sentences, past their icons.
                        div().flex().pl(ui::sp(24.)).child(
                            link(
                                "onboarding-reports-details",
                                t!("onboarding-reports-details"),
                            )
                            .on_click(|_, _, cx| cx.open_url(DETAILS_URL)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl Shell {
    /// The optional question about where the person heard about Arakun.
    fn onboarding_heard(
        &self,
        picked: Option<crate::install_source::Heard>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::install_source::Heard;
        div()
            .id("onboarding-heard")
            .map(|d| ui::labelled(d, gpui::Role::Group, t!("onboarding-heard-title")))
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .px(ui::sp(4.))
            .child(
                div()
                    .ty(ui::Type::Body)
                    .text_color(theme::text())
                    .child(t!("onboarding-heard-title")),
            )
            .child(div().flex().flex_wrap().gap(ui::sp(6.)).children(
                Heard::ALL.into_iter().enumerate().map(|(i, heard)| {
                    ui::chip(
                        ("onboarding-heard", i),
                        heard.label(),
                        picked == Some(heard),
                    )
                    // action: none, a pick inside the setup, sent when it closes
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.onboarding_pick_heard(heard, cx)),
                    )
                }),
            ))
            .child(
                div()
                    .ty(ui::Type::Label)
                    .text_color(theme::text_muted())
                    .child(t!("onboarding-heard-about")),
            )
            .into_any_element()
    }
}

/// What the GitHub CLI's status asks of the person during setup.
#[derive(Clone, Debug, PartialEq)]
enum Gh {
    Ready,
    /// Not installed: the page that says how.
    Missing(String),
    /// GitHub did not answer: signing in again would not help.
    Offline,
    SignIn,
}

fn gh_state(status: &Status) -> Gh {
    match status {
        Status::Ready { .. } => Gh::Ready,
        Status::Missing {
            install: Install::Page(url),
        } => Gh::Missing(url.clone()),
        Status::Missing { .. } => Gh::Missing(crate::connection::github::INSTALL_URL.into()),
        Status::Offline => Gh::Offline,
        // Signed out, expired, or a status `gh` gave that it can't tell from
        // one: its sign-in is what the person can try.
        _ => Gh::SignIn,
    }
}

/// The answer to the question about reports, as the dialog records it.
fn set_reports(yes: bool) {
    use crate::telemetry::Consent;
    let choice = if yes { Consent::ALL } else { Consent::NONE };
    if let Err(e) = crate::telemetry::set_consent(choice) {
        eprintln!("arakun: {e}");
    }
}

/// A layout in a few words, for its tile.
fn preset_blurb(p: Preset) -> SharedString {
    match p {
        Preset::NeedsYou => t!("onboarding-preset-needs-you"),
        Preset::Switcher => t!("onboarding-preset-switcher"),
        Preset::ViewStrip => t!("onboarding-preset-view-strip"),
        Preset::Profiles => t!("onboarding-preset-profiles"),
    }
}

/// Tiles in rows of `per_row`, the last row kept to the same widths.
fn grid(tiles: Vec<AnyElement>, per_row: usize) -> gpui::Div {
    let mut rows = div().flex().flex_col().gap(ui::sp(8.));
    let mut tiles = tiles.into_iter().peekable();
    while tiles.peek().is_some() {
        let mut row = div().flex().gap(ui::sp(8.));
        for _ in 0..per_row {
            row = match tiles.next() {
                Some(tile) => row.child(tile),
                None => row.child(div().flex_1().min_w_0()),
            };
        }
        rows = rows.child(row);
    }
    rows
}

/// One palette as a small window drawn in it, as Settings shows them.
fn palette_tile(i: usize, p: &theme::Palette, on: bool, cx: &mut Context<Shell>) -> AnyElement {
    let id = p.id.clone();
    let bar = |w: f32, c: gpui::Hsla| div().h(px(3.)).w(gpui::relative(w)).rounded_full().bg(c);
    // 5 px (padding and border) inside the tile's 12 px corner.
    let preview = div()
        .flex()
        .h(px(40.))
        .rounded(ui::nested(ui::RADIUS_LG, 5.))
        .overflow_hidden()
        .bg(p.background())
        .child(
            div()
                .w(gpui::relative(0.34))
                .h_full()
                .flex()
                .flex_col()
                .gap(ui::sp(4.))
                .p(ui::sp(6.))
                .bg(p.surface(0.07))
                .child(bar(0.7, p.accent()))
                .child(bar(0.9, p.content().opacity(0.22))),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(ui::sp(4.))
                .p(ui::sp(6.))
                .child(bar(0.8, p.content().opacity(0.8)))
                .child(bar(0.55, p.content().opacity(0.25)))
                .child(div().size(px(6.)).rounded_full().bg(p.accent())),
        );
    let name = p.name.trim_start_matches("Arakun ").to_string();
    div()
        .id(("onboarding-palette", i))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui::sp(6.))
        .p(ui::sp(4.))
        .rounded(ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(if on {
            theme::active().opacity(0.55)
        } else {
            theme::border_subtle()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::fill_hover()))
        .child(preview)
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(4.))
                .px(ui::sp(2.))
                .child(
                    ui::text(
                        ui::Type::Caption,
                        if on {
                            theme::text()
                        } else {
                            theme::text_muted()
                        },
                        name,
                    )
                    .font_weight(FontWeight::MEDIUM)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
                .when(on, |d| {
                    d.child(ui::icon("tick02", 12.).text_color(theme::active()))
                }),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let id = id.clone();
            this.onboarding_change_look(|s| s.current = id, cx)
        }))
        .into_any_element()
}

/// One line of the welcome's check: a tick, a spinner or an empty ring,
/// what was looked for, and what was found.
fn scan_row(
    found: Option<bool>,
    name: impl Into<SharedString>,
    says: impl Into<SharedString>,
) -> gpui::Div {
    let mark = match found {
        None => ui::spinner(14., theme::text_faint()).into_any_element(),
        Some(true) => ui::icon("checkmark-circle02", 14.)
            .text_color(theme::success())
            .into_any_element(),
        Some(false) => ui::icon("circle-dashed", 14.)
            .text_color(theme::text_faint())
            .into_any_element(),
    };
    div()
        .flex()
        .items_center()
        .gap(ui::sp(8.))
        .min_h(px(28.))
        .px(ui::sp(4.))
        .child(div().flex().flex_none().child(mark))
        .child(
            ui::text(
                ui::Type::Body,
                if found == Some(false) {
                    theme::text_subtle()
                } else {
                    theme::text()
                },
                name,
            )
            .flex_1(),
        )
        .child(ui::text(ui::Type::Mono, theme::text_faint(), says))
}

/// Keys and what they do, for a footer.
fn keys_hint(keys: &[&str], what: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .child(ui::shortcut(keys))
        .child(ui::text(ui::Type::Label, theme::text_faint(), what))
}

/// A name with a line under it, at the start of a row.
fn titled(name: impl Into<SharedString>, says: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(ui::sp(4.))
        .child(
            ui::text(ui::Type::Body, theme::text(), name)
                .font_weight(FontWeight::MEDIUM)
                .truncate(),
        )
        .child(ui::text(ui::Type::Caption, theme::text_subtle(), says))
}

/// A row of a step's card, as the Add project list draws its own: something
/// in a tile, a name with a line under it, and room at the end for the
/// caller's state or control.
fn pick_row(
    id: impl Into<ElementId>,
    lead: AnyElement,
    name: impl Into<SharedString>,
    says: impl Into<SharedString>,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(ui::sp(12.))
        .min_h(px(48.))
        .py(ui::sp(6.))
        .px(ui::sp(8.))
        .rounded(ui::nested(ui::RADIUS_XL, 5.))
        .when(on, |d| d.bg(theme::fill_selected()))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(ui::BUTTON_H))
                .rounded(ui::rad(ui::RADIUS))
                .bg(theme::fill_hover())
                .child(lead),
        )
        .child(titled(name, says))
}

/// A quiet line under a step's card.
fn note(content: impl Into<SharedString>) -> gpui::Div {
    ui::text(ui::Type::Caption, theme::text_subtle(), content)
}

/// Text that opens a page outside the app.
fn link(id: impl Into<ElementId>, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(ui::sp(4.))
        .ty(ui::Type::Label)
        .text_color(theme::accent())
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(label.into())
        .child(ui::icon("link-square02", 12.).text_color(theme::accent()))
}

/// An icon and a sentence, as the crash report points are drawn
/// (`telemetry_dialog::point`), for text that is looked up.
fn found_point(icon_name: &str, text: SharedString) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(8.))
        .child(
            div()
                .pt(ui::sp(2.))
                .child(ui::icon(icon_name, 14.).text_color(theme::text_subtle())),
        )
        .child(div().flex_1().min_w_0().child(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_is_not_signed_out() {
        assert_eq!(gh_state(&Status::Offline), Gh::Offline);
        assert_eq!(gh_state(&Status::NeedsSignIn), Gh::SignIn);
        assert_eq!(gh_state(&Status::Expired), Gh::SignIn);
        assert_eq!(gh_state(&Status::Ready { who: None }), Gh::Ready);
        let missing = Status::Missing {
            install: Install::Page("https://cli.github.com".into()),
        };
        assert_eq!(
            gh_state(&missing),
            Gh::Missing("https://cli.github.com".into())
        );
    }
}
