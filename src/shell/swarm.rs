//! A swarm in the window: a captain session and the workers it started. The
//! rules that need no window are in `crate::agent::swarm`.

use std::path::Path;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Role, SharedString, Window, div, px};

use super::Shell;
use super::agent_cli::cli_status;
use crate::actions::Refusal;
use crate::agent::swarm::StoppedBy;
use crate::model::{Session, Status};
use crate::ui::{self, Type, Typography, icon};
use crate::{t, theme};

/// What a session is in a swarm, as its empty composer says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Captain,
    Worker,
}

impl Shell {
    /// The session that started session `id`, when it is still there, and
    /// where it is.
    fn opener_of(&self, id: &str) -> Option<(usize, usize, &Session)> {
        let all = self.all_sessions();
        let (_, _, s) = all.iter().find(|(_, _, s)| s.id.as_ref() == id)?;
        let opener = s.opened_by.as_deref()?;
        all.iter()
            .find(|(_, _, s)| s.id.as_ref() == opener)
            .copied()
    }

    /// What session `id` is in a swarm: a worker when the session that
    /// started it is still there, else a captain when Swarm is on for it or
    /// it started a session.
    pub(super) fn part_of(&self, id: &str) -> Option<Part> {
        if self.opener_of(id).is_some() {
            return Some(Part::Worker);
        }
        (self.all_sessions().iter())
            .any(|(_, _, s)| {
                (s.id.as_ref() == id && s.captain) || s.opened_by.as_deref() == Some(id)
            })
            .then_some(Part::Captain)
    }

    /// Opens session `id` in whichever environment holds it.
    pub(super) fn open_session_anywhere(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((path, id)) = self.find_session(id) else {
            return;
        };
        if let Some((pi, ei)) = self.env_position(&path) {
            self.open_session_at(pi, ei, id, window, cx);
        }
    }

    /// The bar above a worker's transcript: one button that opens the
    /// session that started it. `None` for a session nothing started.
    pub(super) fn render_worker_bar(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (pi, ei, opener) = self.opener_of(id)?;
        let (open, name) = (opener.id.clone(), opener.title.clone());
        // An icon takes no color from the text around it.
        let mark = |name| icon(name, 12.).flex_none().text_color(theme::text_subtle());
        let button = ui::labelled(
            div().id("swarm-worker-bar"),
            Role::Button,
            t!("swarm-open-captain", name = name.as_ref()),
        );
        let button = ui::focusable(button)
            .flex()
            .items_center()
            .gap(ui::sp(6.))
            .min_w_0()
            .h(px(ui::CONTROL_H))
            .px(ui::sp(6.))
            .rounded(ui::rad(ui::RADIUS_SM))
            .cursor_pointer()
            .text_color(theme::text_muted())
            .hover(|d| d.bg(theme::fill_hover()).text_color(theme::text()))
            .child(mark("arrow-left01"))
            .child(mark("steering"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Label)
                    .child(t!("swarm-worker-of", name = name.as_ref())),
            )
            // action: none, opens the session that started this one.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_session_at(pi, ei, open.clone(), window, cx);
            }));
        Some(
            div()
                .flex()
                .flex_none()
                .px(ui::sp(8.))
                .py(ui::sp(4.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(button)
                .into_any_element(),
        )
    }

    /// Whether the session in front leads a swarm.
    pub(super) fn leads_here(&self) -> bool {
        let Some(id) = self.active_session_id() else {
            return false;
        };
        self.env().sessions.iter().any(|s| s.id == id && s.captain)
    }

    /// Has session `id` lead a swarm, or stop leading. Its agent hears it
    /// with its next prompt.
    pub(super) fn lead_swarm(
        &mut self,
        env_path: &Path,
        id: &str,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session_mut(env_path, id) else {
            return;
        };
        s.captain = on;
        if let Some(live) = &s.live {
            live.thread.update(cx, |t, _| t.lead_swarm(on));
        }
        self.save(cx);
        cx.notify();
    }

    /// Whether Swarm is on in the composer: its session leads one, or the
    /// session it starts next will.
    pub(super) fn swarm_on(&self) -> bool {
        if !self.has_projects() {
            return false;
        }
        let env = self.env();
        match self.composer_session_id() {
            Some(id) => env.sessions.iter().any(|s| s.id == id && s.captain),
            None => env.captain_next,
        }
    }

    /// `lead-swarm`: the composer's session starts or stops leading. Before
    /// the first prompt the pick waits for the session the composer starts.
    pub(super) fn toggle_lead_here(&mut self, cx: &mut Context<Self>) -> Result<(), Refusal> {
        if !self.has_projects() {
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            return Err(Refusal::NotNow("no session is in front".into()));
        }
        let on = !self.swarm_on();
        let env = self.env();
        let path = env.path.clone();
        if on && let Some(why) = cant_lead(env.remote.is_some(), &path) {
            return Err(Refusal::NotNow(why.into()));
        }
        match self.composer_session_id() {
            Some(id) => self.lead_swarm(&path, &id, on, cx),
            None => {
                self.env_mut().captain_next = on;
                self.save(cx);
                cx.notify();
            }
        }
        Ok(())
    }

    /// Stops session `id` when it works or waits on an answer: its turn, or
    /// the first prompt its agent has not seen, which then waits in its
    /// queue. `by` did it, as its row in the Swarm section says. Whether
    /// there was something to stop.
    pub(super) fn stop_session(
        &mut self,
        env_path: &Path,
        id: &SharedString,
        by: StoppedBy,
        cx: &mut Context<Self>,
    ) -> bool {
        let live = self.session_mut(env_path, id).and_then(|s| s.live.as_ref());
        let Some(thread) = live.map(|l| l.thread.clone()) else {
            return false;
        };
        if !matches!(
            cli_status(thread.read(cx)),
            Status::Working | Status::NeedsInput
        ) {
            return false;
        }
        let ends_a_turn = thread.update(cx, |t, cx| {
            let running = t.is_busy() || t.in_background();
            if !t.hold_opening(cx) {
                t.cancel(cx);
                // A prompt that only waited for the agent to connect.
                t.hold(cx);
            }
            running
        });
        if ends_a_turn {
            self.stops.insert(id.clone(), by);
        } else if let Some(s) = self.session_mut(env_path, id) {
            // No turn ends to say so.
            s.stopped = Some(by);
        }
        true
    }

    /// Stop all: stops the swarm session `captain` leads. The starts that
    /// wait go first, so that no stop starts one; then the turn of each
    /// worker that works or asks, then the captain's own. The captain is
    /// held: no report wakes it until the person writes to it.
    pub(super) fn stop_swarm(&mut self, captain: &str, cx: &mut Context<Self>) {
        let plan = {
            let members = self.swarm_members(cx);
            self.start_queue.stop_plan(&members, captain)
        };
        let Some(plan) = plan else {
            return;
        };
        self.start_queue.stop_starts(&plan, captain);
        for id in plan.stop {
            if let Ok((path, id)) = self.find_session(&id) {
                self.stop_session(&path, &id, StoppedBy::You, cx);
            }
        }
        let Ok((path, id)) = self.find_session(captain) else {
            return;
        };
        if let Some(s) = self.session_mut(&path, &id) {
            match &s.live {
                Some(live) => live.thread.update(cx, |t, cx| t.hold(cx)),
                // Its thread takes the hold when its agent comes back.
                None => s.held = true,
            }
        }
        self.save(cx);
        cx.notify();
    }

    /// `stop-swarm`: Stop all for the swarm the session in front leads.
    pub(super) fn stop_swarm_here(&mut self, cx: &mut Context<Self>) -> Result<(), Refusal> {
        let Some(id) = self.active_session_id() else {
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            return Err(Refusal::NotNow("no session is in front".into()));
        };
        self.stop_swarm(&id, cx);
        Ok(())
    }
}

/// Why a session in this folder can't lead a swarm: its agent has no way to
/// run `arakun agent` there. On a server nothing keeps who started whom,
/// and a sandboxed agent's socket refuses the command.
pub(super) fn cant_lead(on_server: bool, folder: &Path) -> Option<&'static str> {
    if on_server {
        // l10n: CLI reply to `arakun action` and `arakun agent`, printed in a terminal.
        return Some("a session on a server can't lead a swarm yet");
    }
    // A folder whose sandbox can't be read is treated as sandboxed.
    if crate::agent::sandbox::wanted(folder).unwrap_or(true) {
        // l10n: CLI reply to `arakun action` and `arakun agent`, printed in a terminal.
        return Some("a session in a sandboxed project can't lead a swarm yet");
    }
    None
}
