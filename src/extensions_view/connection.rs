//! MCP servers as one connection: the ones Claude Code lists for every
//! folder (yours, plugins', claude.ai's), as `claude mcp list` reports them.
//! One row, not one per server: the servers change as they are added, while
//! the registry is built once, and one `claude mcp list` checks them all.
//! The Extensions tab shows each server, and those of one folder.

use std::sync::Mutex;
use std::time::Duration;

use gpui::SharedString;

use crate::agent::claude_ext::{self, Health};
use crate::connection::{Connection, Group, Problem, SignIn, Status};
use crate::t;

pub const ID: &str = "mcp";

/// `claude mcp list` starts every stdio server to check it.
const LIMIT: Duration = Duration::from_secs(45);

pub struct McpServers {
    /// `claude`, found on the agents' PATH; the tests run another.
    program: String,
    list: Vec<String>,
    limit: Duration,
    /// The servers the last check found waiting for a sign-in, in order.
    waiting: Mutex<Vec<String>>,
}

impl Default for McpServers {
    fn default() -> Self {
        Self {
            program: "claude".into(),
            list: vec!["mcp".into(), "list".into()],
            limit: LIMIT,
            waiting: Mutex::default(),
        }
    }
}

impl McpServers {
    fn login(&self, server: &str) -> SignIn {
        SignIn::Terminal {
            program: self.program.clone(),
            args: vec!["mcp".into(), "login".into(), server.into()],
        }
    }
}

impl Connection for McpServers {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Services
    }

    fn label(&self) -> SharedString {
        t!("connection-mcp")
    }

    fn check(&self) -> Status {
        // MCP servers come through Claude Code: without it there are none.
        let Some(claude) = crate::agent::which(&self.program) else {
            return Status::Off;
        };
        let mut cmd = crate::platform::command(claude);
        cmd.args(&self.list)
            .current_dir(crate::platform::home())
            .env("PATH", crate::agent::child_path_env())
            .env("NO_COLOR", "1");
        let out = match crate::platform::output_within(&mut cmd, None, self.limit) {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => return Status::Offline,
            Err(e) => {
                return Status::Unknown {
                    why: e.to_string().into(),
                };
            }
        };
        let (status, waiting) = status_of(&String::from_utf8_lossy(&out.stdout));
        *self.waiting.lock().unwrap_or_else(|e| e.into_inner()) = waiting;
        status
    }

    /// Signs in to the first server the last check found waiting; the
    /// next check offers the one after it.
    fn sign_in(&self) -> Option<SignIn> {
        let waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        waiting.first().map(|s| self.login(s))
    }

    /// Knows a `claude mcp list` line of a server that waits for a sign-in.
    fn classify(&self, error: &str) -> Option<Problem> {
        let server = waiting(&claude_ext::listed_health(error))
            .into_iter()
            .next()?;
        Some(Problem {
            connection: ID.into(),
            status: Status::NeedsSignIn,
            fix: Some(self.login(&server)),
        })
    }
}

/// How the servers stand from what `claude mcp list` printed, and the ones
/// waiting for a sign-in.
fn status_of(list: &str) -> (Status, Vec<String>) {
    let listed: Vec<(String, Health)> = claude_ext::listed_health(list)
        .into_iter()
        .filter(|(name, health)| !unused_connector(name, health))
        .collect();
    let waiting = waiting(&listed);
    let status = if listed.is_empty() {
        Status::Off
    } else if waiting.is_empty() {
        Status::Ready { who: None }
    } else {
        Status::NeedsSignIn
    };
    (status, waiting)
}

fn waiting(listed: &[(String, Health)]) -> Vec<String> {
    listed
        .iter()
        .filter(|(name, health)| *health == Health::NeedsAuth && !unused_connector(name, health))
        .map(|(name, _)| name.clone())
        .collect()
}

/// A claude.ai connector nobody signed in to: offered, not set up, as the
/// Extensions tab counts it.
fn unused_connector(name: &str, health: &Health) -> bool {
    name.starts_with("claude.ai ") && *health == Health::NeedsAuth
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "Checking MCP server health...

linear: https://mcp.linear.app/mcp (HTTP) - ! Needs authentication
sentry: https://mcp.sentry.dev/mcp (HTTP) - ✔ Connected
claude.ai Gmail: https://gmail.mcp.claude.com/mcp - ! Needs authentication
";

    #[test]
    fn a_server_waiting_for_a_sign_in_needs_one_and_offers_it() {
        let (status, waiting) = status_of(LIST);
        assert_eq!(status, Status::NeedsSignIn);
        assert_eq!(waiting, ["linear"]);
        let c = McpServers::default();
        *c.waiting.lock().unwrap() = waiting;
        assert_eq!(
            c.sign_in(),
            Some(SignIn::Terminal {
                program: "claude".into(),
                args: vec!["mcp".into(), "login".into(), "linear".into()],
            })
        );
    }

    #[test]
    fn servers_all_signed_in_are_ready_and_none_is_off() {
        let ready = "sentry: https://mcp.sentry.dev/mcp (HTTP) - ✔ Connected\n\
                     claude.ai Gmail: https://gmail.mcp.claude.com/mcp - ! Needs authentication\n";
        assert_eq!(status_of(ready).0, Status::Ready { who: None });
        assert_eq!(status_of("No MCP servers configured.").0, Status::Off);
        assert_eq!(McpServers::default().sign_in(), None);
    }

    #[test]
    fn a_line_from_claude_names_the_server_to_sign_in_to() {
        let c = McpServers::default();
        let p = c.classify(LIST).unwrap();
        assert_eq!(p.status, Status::NeedsSignIn);
        assert!(matches!(p.fix, Some(SignIn::Terminal { args, .. }) if args[2] == "linear"));
        assert_eq!(c.classify("disk full"), None);
    }

    fn claude(program: &str, list: &[&str]) -> McpServers {
        McpServers {
            program: program.into(),
            list: list.iter().map(|a| a.to_string()).collect(),
            ..McpServers::default()
        }
    }

    #[test]
    fn without_claude_there_are_none() {
        assert_eq!(claude("arakun-no-such-claude", &[]).check(), Status::Off);
    }

    #[cfg(unix)]
    #[test]
    fn a_list_that_hangs_is_offline() {
        let mut hangs = claude("sh", &["-c", "sleep 5"]);
        hangs.limit = Duration::from_millis(200);
        assert_eq!(hangs.check(), Status::Offline);
    }
}
