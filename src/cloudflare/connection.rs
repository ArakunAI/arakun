//! Cloudflare as a connection: the `cf` CLI's own sign-in, as
//! `cf auth whoami` reports it. Arakun keeps no token for it.

use std::time::Duration;

use gpui::SharedString;

use super::LoadError;
use crate::connection::{Connection, Group, Install, Problem, SignIn, Status};
use crate::t;

pub const ID: &str = "cloudflare";

/// `cf auth whoami` starts Node, and refreshes a token that ran out.
const LIMIT: Duration = Duration::from_secs(20);

pub struct Cloudflare {
    /// `cf`, found on the agents' PATH; the tests run another.
    program: String,
    whoami: Vec<String>,
    limit: Duration,
}

impl Default for Cloudflare {
    fn default() -> Self {
        Self {
            program: "cf".into(),
            whoami: vec!["auth".into(), "whoami".into()],
            limit: LIMIT,
        }
    }
}

impl Connection for Cloudflare {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Services
    }

    fn label(&self) -> SharedString {
        t!("connection-cloudflare")
    }

    fn check(&self) -> Status {
        let Some(cf) = crate::agent::which(&self.program) else {
            return Status::Missing { install: install() };
        };
        let mut cmd = crate::platform::command(cf);
        cmd.args(&self.whoami).stdin(std::process::Stdio::null());
        match crate::platform::output_within(&mut cmd, None, self.limit) {
            Ok(out) => status_of(super::whoami_answer(&out.stdout, &out.stderr)),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Status::Offline,
            Err(e) => Status::Unknown {
                why: e.to_string().into(),
            },
        }
    }

    /// The tab's own sign-in: it asks for every permission the tab reads.
    fn sign_in(&self) -> Option<SignIn> {
        let mut args: Vec<String> = ["auth", "login", "--scopes"].map(String::from).into();
        args.extend(super::SCOPES.split_whitespace().map(String::from));
        Some(SignIn::Terminal {
            program: self.program.clone(),
            args,
        })
    }
}

/// `cf` comes from npm, as the tab installs it.
fn install() -> Install {
    Install::Command {
        program: "npm".into(),
        args: ["install", "-g", "cf"].map(String::from).into(),
    }
}

/// How Cloudflare stands from what `cf auth whoami` printed.
fn status_of(answer: Result<serde_json::Value, LoadError>) -> Status {
    match answer {
        Ok(v) => {
            let who = [&v["accounts"][0]["name"], &v["email"]]
                .into_iter()
                .filter_map(|w| w.as_str())
                .find(|w| !w.is_empty())
                .map(String::from);
            Status::Ready { who }
        }
        Err(LoadError::Failed(why)) => Status::Unknown { why: why.into() },
        Err(e) => problem(&e).map_or(Status::NeedsSignIn, |p| p.status),
    }
}

/// The problem a failed load is, when it is one the row can fix.
pub fn problem(e: &LoadError) -> Option<Problem> {
    let (status, fix) = match e {
        LoadError::NoCli => (Status::Missing { install: install() }, None),
        LoadError::SignedOut(_) => (Status::NeedsSignIn, Cloudflare::default().sign_in()),
        LoadError::Failed(_) => return None,
    };
    Some(Problem {
        connection: ID.into(),
        status,
        fix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed(stdout: &str) -> Status {
        status_of(super::super::whoami_answer(stdout.as_bytes(), b""))
    }

    fn cf(program: &str, whoami: &[&str]) -> Cloudflare {
        Cloudflare {
            program: program.into(),
            whoami: whoami.iter().map(|a| a.to_string()).collect(),
            limit: LIMIT,
        }
    }

    #[test]
    fn a_cf_sign_in_is_ready_with_its_account() {
        let out = r#"Using profile me
{"authenticated": true, "email": "rik@x.dev", "accounts": [{"id": "a1", "name": "Arakun"}]}"#;
        assert_eq!(
            printed(out),
            Status::Ready {
                who: Some("Arakun".into())
            }
        );
        assert_eq!(
            printed(r#"{"authenticated": true, "email": "rik@x.dev"}"#),
            Status::Ready {
                who: Some("rik@x.dev".into())
            }
        );
    }

    #[test]
    fn no_cf_sign_in_needs_one() {
        assert_eq!(
            printed(r#"{"authenticated": false, "error": "Not logged in"}"#),
            Status::NeedsSignIn
        );
        let p = problem(&LoadError::SignedOut("no".into())).unwrap();
        assert!(matches!(p.fix, Some(SignIn::Terminal { program, .. }) if program == "cf"));
        assert!(matches!(
            problem(&LoadError::NoCli).unwrap().status,
            Status::Missing { .. }
        ));
        assert!(problem(&LoadError::Failed("x".into())).is_none());
        assert!(matches!(printed("odd"), Status::Unknown { .. }));
    }

    #[test]
    fn without_cf_it_is_missing() {
        assert_eq!(
            cf("arakun-no-such-cf", &[]).check(),
            Status::Missing { install: install() }
        );
    }

    #[cfg(unix)]
    #[test]
    fn what_cf_prints_decides_and_a_hang_is_offline() {
        let signed_out = cf("sh", &["-c", r#"echo '{"authenticated": false}'"#]);
        assert_eq!(signed_out.check(), Status::NeedsSignIn);
        let mut hangs = cf("sh", &["-c", "sleep 5"]);
        hangs.limit = Duration::from_millis(200);
        assert_eq!(hangs.check(), Status::Offline);
    }

    #[test]
    fn the_sign_in_asks_for_every_permission_the_tab_reads() {
        let Some(SignIn::Terminal { args, .. }) = Cloudflare::default().sign_in() else {
            panic!("not a terminal sign-in");
        };
        assert_eq!(&args[..3], ["auth", "login", "--scopes"]);
        assert!(args.iter().any(|a| a == "workers:read"));
    }
}
