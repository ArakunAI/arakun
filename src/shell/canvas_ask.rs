//! The Canvas tab's requests: an agent turn about an element of a frame.

use gpui::{Context, Window};

use super::*;
use crate::canvas_view::CanvasEvent;
use crate::island::AlertKind;

impl Shell {
    pub(super) fn on_canvas_event(
        &mut self,
        ev: &CanvasEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            CanvasEvent::Ask { title, prompt } => {
                if !self.has_projects() {
                    self.notify(
                        AlertKind::Info,
                        "Add a project first",
                        "An agent works in a project. Add one, then ask again from the canvas.",
                        None,
                        cx,
                    );
                    return;
                }
                // the environment's latest session takes it, and the canvas stays in
                // front to show its edit; a new session starts when there is none
                let env = self.env();
                let latest = env
                    .sessions
                    .iter()
                    .filter(|s| !s.settled)
                    .max_by_key(|s| s.updated)
                    .map(|s| (s.id.clone(), s.title.clone()));
                if env.remote.is_none()
                    && let Some((id, session_title)) = latest
                {
                    let path = env.path.clone();
                    if self.send_to_session(&path, &id, prompt.clone(), window, cx) {
                        self.notify(
                            AlertKind::Info,
                            "Sent to the agent",
                            &format!("“{session_title}” is on it."),
                            None,
                            cx,
                        );
                        return;
                    }
                }
                self.ask_agent(title.clone().into(), prompt.clone(), window, cx);
            }
        }
    }
}
