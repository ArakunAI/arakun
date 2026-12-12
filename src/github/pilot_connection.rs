//! arakun-pilot as a connection: Off until its settings are saved, then
//! signed in while the Worker takes the read token.

use gpui::SharedString;

use super::pilot::{self, Config};
use super::pilot_setup::{self, Draft};
use crate::connection::{Connection, Field, Form, Group, SignIn, Status};
use crate::connections::sessions::{self, Probe};
use crate::t;

pub const ID: &str = "arakun-pilot";

pub struct Pilot;

impl Connection for Pilot {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Services
    }

    fn label(&self) -> SharedString {
        t!("connection-pilot")
    }

    fn check(&self) -> Status {
        status(pilot::read_config(), |cfg| {
            pilot::get(cfg, "/items", 8 * 1024 * 1024).map(|(status, _)| status)
        })
    }

    fn sign_in(&self) -> Option<SignIn> {
        Some(SignIn::Form(Form {
            fields: vec![
                Field {
                    key: "url",
                    label: t!("github-connect-address"),
                    secret: false,
                    value: String::new(),
                },
                Field {
                    key: "token",
                    label: t!("connection-pilot-token"),
                    secret: true,
                    value: String::new(),
                },
            ],
        }))
    }

    /// Checks the address and token with the Worker and saves them, as the
    /// connect form does. An admin token saved for the same address stays.
    /// Not on the UI thread: it reaches the Worker and the keyring.
    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString> {
        let draft = Draft {
            url: sessions::field(values, "url").to_string(),
            token: sessions::field(values, "token").into(),
            admin_token: None,
        };
        let saved = pilot::load_config();
        let cfg = pilot_setup::settings(&draft, saved.as_ref())?;
        pilot_setup::check(&cfg)?;
        pilot_setup::save(&cfg)
            .map(drop)
            .map_err(|e| t!("github-connect-save-failed", error = e.to_string()))
    }
}

/// How pilot stands from its settings and the Worker's answer to a read:
/// its status, or Err when it was not reached.
fn status(
    config: Result<Option<Config>, String>,
    read: impl FnOnce(&Config) -> Result<u16, String>,
) -> Status {
    let cfg = match config {
        Ok(Some(cfg)) => cfg,
        Ok(None) => return Status::Off,
        // A file that can't be used, or no token for it: saving the form
        // again fixes both.
        Err(what) => return Status::NeedsSetup { what: what.into() },
    };
    let probe = match read(&cfg) {
        Ok(200) => Probe::Works(Some(host(&cfg.url).to_string())),
        Ok(401 | 403) => Probe::Refused,
        Ok(status) => Probe::Failed(pilot_setup::refused(status)),
        Err(_) => Probe::Unreachable,
    };
    sessions::status(&[probe], Probe::clone)
}

/// `https://pilot.example.workers.dev/` → `pilot.example.workers.dev`.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Result<Option<Config>, String> {
        Ok(Some(Config {
            url: "https://pilot.example.workers.dev".into(),
            token: "t".into(),
            admin_token: None,
        }))
    }

    #[test]
    fn without_settings_pilot_is_off() {
        let never = |_: &Config| -> Result<u16, String> { panic!("asked the Worker") };
        assert_eq!(status(Ok(None), never), Status::Off);
        assert!(matches!(
            status(Err("broken".into()), never),
            Status::NeedsSetup { .. }
        ));
    }

    #[test]
    fn a_token_the_worker_takes_is_ready_with_its_host() {
        assert_eq!(
            status(saved(), |_| Ok(200)),
            Status::Ready {
                who: Some("pilot.example.workers.dev".into())
            }
        );
    }

    #[test]
    fn a_refused_token_has_expired() {
        assert_eq!(status(saved(), |_| Ok(401)), Status::Expired);
        assert!(matches!(
            status(saved(), |_| Ok(500)),
            Status::Unknown { .. }
        ));
    }

    #[test]
    fn a_worker_out_of_reach_is_offline() {
        assert_eq!(
            status(saved(), |_| Err("could not reach".into())),
            Status::Offline
        );
    }
}
