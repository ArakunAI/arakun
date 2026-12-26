//! A swarm in the window: a captain session and the workers it started. The
//! rules that need no window are in `crate::agent::swarm`.

use std::path::Path;

use gpui::Context;

use super::Shell;
use crate::actions::Refusal;

impl Shell {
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

    /// `lead-swarm`: the session in front starts or stops leading.
    pub(super) fn toggle_lead_here(&mut self, cx: &mut Context<Self>) -> Result<(), Refusal> {
        let Some(id) = self.active_session_id() else {
            // l10n: CLI reply to `arakun action`, printed in a terminal.
            return Err(Refusal::NotNow("no session is in front".into()));
        };
        let on = !self.leads_here();
        let env = self.env();
        let path = env.path.clone();
        if on && let Some(why) = cant_lead(env.remote.is_some(), &path) {
            return Err(Refusal::NotNow(why.into()));
        }
        self.lead_swarm(&path, &id, on, cx);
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
