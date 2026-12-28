//! The paired servers in the tab: which of them can take an automation, and
//! what stands in the way of changing one there.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled, div, px,
};

use std::path::PathBuf;

use crate::automation::Place;
use crate::schedule;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type};

use super::form::Form;
use super::{AutomationsEvent, AutomationsTab, Row, note, now};

/// A paired server.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerInfo {
    pub id: String,
    pub name: SharedString,
    pub state: ServerState,
    /// Its list is not here yet, and takes long enough to say so.
    pub slow: bool,
    /// When its list was last known to be right, in unix seconds; 0 if never.
    pub at: u64,
    /// It could not save its automations, and runs none until it can.
    pub unsaved: bool,
    pub no_github: bool,
    /// The projects here that have a folder on it.
    pub projects: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    Ready,
    /// Not connected yet, or its list is on its way.
    Reading,
    Away {
        /// The person asked to try again, and that try goes on.
        trying: bool,
    },
    /// It is from before servers ran automations.
    TooOld,
}

impl ServerInfo {
    /// Why nothing on it can be changed now.
    pub fn closed(&self) -> Option<SharedString> {
        let server = self.name.to_string();
        match self.state {
            ServerState::Ready => None,
            ServerState::Reading => Some(t!("automations-server-connecting", server = server)),
            ServerState::Away { .. } => Some(t!("automations-server-away", server = server)),
            ServerState::TooOld => Some(t!("automations-server-old", server = server)),
        }
    }

    /// Why what `form` says can't go on it.
    pub fn why_not(&self, form: &Form) -> Option<SharedString> {
        if let Err(why) = form.fits_server() {
            return Some(why.describe().into());
        }
        self.closed().or_else(|| {
            let has = |p| self.projects.contains(p);
            let missing = form.project.as_ref().is_some_and(|p| !has(p));
            missing.then(|| t!("automations-server-no-project"))
        })
    }
}

impl AutomationsTab {
    pub(super) fn server(&self, id: &str) -> Option<&ServerInfo> {
        self.around.servers.iter().find(|s| s.id == id)
    }

    /// The server `row` is on.
    pub(super) fn server_of(&self, row: &Row) -> Option<&ServerInfo> {
        self.server(&row.server.as_ref()?.id)
    }

    /// Whether automation `id` can be changed and run now: one on a server
    /// only while that is connected.
    pub(super) fn is_open(&self, id: u64) -> bool {
        self.row(id).is_some_and(|row| {
            let ready = |s: &ServerInfo| s.state == ServerState::Ready;
            row.server.is_none() || self.server_of(row).is_some_and(ready)
        })
    }

    /// What `place` is called.
    pub(super) fn computer(&self, place: &Place) -> SharedString {
        match place {
            Place::ThisComputer => t!("automations-this-computer"),
            Place::Server(id) => self
                .server(id)
                .map_or_else(|| t!("servers-the-server"), |s| s.name.clone()),
        }
    }

    /// Why the editor's automation can't be saved where it goes, or leave
    /// where it is.
    pub(super) fn server_in_the_way(&self, form: &Form) -> Option<SharedString> {
        let gone = |place: &Place| {
            let name = self.computer(place).to_string();
            t!("automations-server-away", server = name)
        };
        let was = form.was_at();
        if let Place::Server(id) = was
            && *was != form.place
        {
            let closed = self.server(id).map(ServerInfo::closed);
            if let Some(why) = closed.unwrap_or_else(|| Some(gone(was))) {
                return Some(why);
            }
        }
        let Place::Server(id) = &form.place else {
            return None;
        };
        let found = self.server(id).map(|s| s.why_not(form));
        found.unwrap_or_else(|| Some(gone(&form.place)))
    }

    /// Above an automation of a server: that it can't be reached or can't
    /// save, and what to do.
    pub(super) fn server_note(&self, row: &Row, cx: &mut Context<Self>) -> Option<AnyElement> {
        let server = self.server_of(row)?;
        let name = server.name.to_string();
        let card = match server.state {
            ServerState::Away { trying } => {
                let id = server.id.clone();
                let body = (server.at > 0).then(|| {
                    let when = schedule::when(server.at, now());
                    t!("automations-away-body", when = when)
                });
                let label = match trying {
                    true => t!("automations-trying"),
                    false => t!("automations-try-again"),
                };
                note(
                    "alert-circle",
                    theme::attention().into(),
                    t!("automations-server-away", server = name),
                    body,
                    vec![
                        ui::button("automations-try-again", label, ButtonKind::Outline, !trying)
                            // action: none, a server is dialed again by itself too.
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if !trying {
                                    cx.emit(AutomationsEvent::TryAgain(id.clone()));
                                }
                            }))
                            .into_any_element(),
                    ],
                )
            }
            ServerState::TooOld => note(
                "alert-circle",
                theme::attention().into(),
                t!("automations-server-old", server = name),
                None,
                Vec::new(),
            ),
            ServerState::Ready if server.unsaved => note(
                "alert-circle",
                theme::attention().into(),
                t!("automations-server-unsaved", server = name),
                None,
                Vec::new(),
            ),
            ServerState::Ready | ServerState::Reading => return None,
        };
        let key = SharedString::from(format!("automations-server-note-{}", server.id));
        Some(
            ui::motion::enter(card, key, ui::motion::From::Above, 6., ui::motion::FAST)
                .into_any_element(),
        )
    }

    /// The servers whose list is still being read, each under its name.
    pub(super) fn reading_rows(&self) -> Vec<AnyElement> {
        let slow = self.around.servers.iter().filter(|s| s.slow);
        slow.map(|s| {
            let row = div()
                .flex()
                .flex_col()
                .flex_none()
                .px(ui::sp(8.))
                .pt(ui::sp(6.))
                .gap(ui::sp(4.))
                .child(
                    ui::text(Type::Caption, theme::text_subtle(), s.name.clone())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .truncate(),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .h(px(32.))
                        .child(ui::spinner(12., theme::text_faint()))
                        .child(ui::text(
                            Type::Label,
                            theme::text_subtle(),
                            t!("automations-server-reading"),
                        )),
                );
            let key = SharedString::from(format!("automations-reading-{}", s.id));
            ui::motion::fade_in(row, key, ui::motion::FAST).into_any_element()
        })
        .collect()
    }

    /// `d`, greyed while the server `row` is on is away.
    pub(super) fn greyed<E: Styled + FluentBuilder>(&self, row: &Row, d: E) -> E {
        let away = |s: &ServerInfo| matches!(s.state, ServerState::Away { .. });
        d.when(self.server_of(row).is_some_and(away), |d| d.opacity(0.5))
    }
}

#[cfg(test)]
mod tests {
    use super::super::form::{Happening, Kind, When};
    use super::*;

    fn server(state: ServerState) -> ServerInfo {
        ServerInfo {
            id: "s1".into(),
            name: "build-box".into(),
            state,
            slow: false,
            at: 0,
            unsaved: false,
            no_github: false,
            projects: vec!["/code/shop".into()],
        }
    }

    fn form(project: &str) -> Form {
        Form::empty(Some(project.as_ref()), 1_800_000_000)
    }

    #[test]
    fn a_server_is_offered_with_the_reason_it_can_not_take_one() {
        let why = |s: &ServerInfo, f: &Form| s.why_not(f).map(|w| w.to_string());
        let ready = server(ServerState::Ready);
        assert_eq!(why(&ready, &form("/code/shop")), None);
        let elsewhere = why(&ready, &form("/code/other"));
        assert_eq!(
            elsewhere.as_deref(),
            Some("This project has no folder on that server")
        );
        for (state, said) in [
            (
                ServerState::Away { trying: false },
                "build-box can't be reached",
            ),
            (
                ServerState::TooOld,
                "build-box needs an Arakun update to run automations",
            ),
            (ServerState::Reading, "Connecting to build-box…"),
        ] {
            let why = why(&server(state), &form("/code/shop"));
            assert_eq!(why.as_deref(), Some(said));
        }
    }

    #[test]
    fn what_a_server_can_not_do_is_said_before_the_rest() {
        let ready = server(ServerState::Ready);
        let mut ci = form("/code/shop");
        ci.set_when(When::Event);
        ci.set_event(Happening::CiFails);
        let why = ready.why_not(&ci).unwrap();
        assert!(why.contains("CI"), "{why}");
        let mut merges = form("/code/shop");
        merges.set_when(When::Event);
        merges.set_event(Happening::ChecksPass);
        let key = merges.steps[0].key;
        merges.set_kind(key, Kind::Merge);
        let why = ready.why_not(&merges).unwrap();
        assert!(why.contains("merge"), "{why}");
    }
}
