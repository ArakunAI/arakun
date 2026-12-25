//! What this crate asks of the app it is built into: its session, the window to
//! talk to, and where a Doop key may go. The app answers once, first thing in `main`.

use std::sync::OnceLock;

use arakun_core::control_message::{Reply, Request};
use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;

pub struct Host {
    /// What requests call themselves, so a server's logs can tell versions apart.
    pub user_agent: &'static str,
    /// Whether an Arakun window is running and listening for commands.
    pub app_running: fn() -> bool,
    /// Sends that window a command.
    pub send: fn(&Request) -> std::io::Result<Reply>,
    /// The signed-in session. Err when the keyring could not say, so a locked
    /// keyring is not "signed out".
    pub session: fn() -> Result<Option<String>, String>,
    /// The hosted Doop.
    pub doop_host: &'static str,
    /// The Doop instances the user signed in to.
    pub doop_signed_in: fn() -> Vec<String>,
}

impl Default for Host {
    fn default() -> Self {
        Host {
            user_agent: "arakun",
            app_running: || false,
            send: |_| Err(std::io::ErrorKind::NotFound.into()),
            session: || Ok(None),
            doop_host: "https://doop.design",
            doop_signed_in: Vec::new,
        }
    }
}

static HOST: OnceLock<Host> = OnceLock::new();

/// Sets the answers once. A second call is ignored.
pub fn set(host: Host) {
    let _ = HOST.set(host);
}

pub(crate) fn get() -> &'static Host {
    HOST.get_or_init(Host::default)
}

/// The settings every HTTP client here starts from.
pub(crate) fn http() -> ConfigBuilder<AgentScope> {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(get().user_agent)
}
