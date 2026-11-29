//! One MCP server's sign-in as it goes. Claude's login runs in a terminal and
//! opens the browser; each read of `claude mcp list` after it says whether the
//! sign-in came back. The details show it as a card of three steps.

use std::time::{Duration, Instant};

use crate::agent::claude_ext::{self, Health, Server};

/// Where a sign-in stands.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum State {
    /// The browser page is open and Claude has no sign-in yet.
    Waiting,
    /// Claude connects to the server now.
    Done,
    /// It ended without a sign-in; the words say why.
    Failed(String),
}

/// How a step of the card is marked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mark {
    Done,
    Running,
    Waiting,
    Failed,
}

pub(super) struct SignIn {
    /// As Claude names the server.
    pub server: String,
    /// The host the browser page is on, or the server's name for a command.
    pub site: String,
    /// When to stop waiting.
    pub until: Instant,
    pub state: State,
}

impl SignIn {
    pub fn new(server: &str, target: &str, now: Instant, wait: Duration) -> Self {
        Self {
            server: server.to_string(),
            site: site(server, target),
            until: now + wait,
            state: State::Waiting,
        }
    }

    pub fn waiting(&self) -> bool {
        self.state == State::Waiting
    }

    /// Takes what a read of the servers says. True when the sign-in ended.
    pub fn update(&mut self, servers: &[Server], now: Instant) -> bool {
        if !self.waiting() {
            return false;
        }
        let found = servers.iter().find(|s| s.name == self.server);
        if found.is_some_and(|s| s.health == Health::Connected) {
            self.state = State::Done;
            return true;
        }
        if now < self.until {
            return false;
        }
        self.state = State::Failed(match found {
            None => "It is no longer installed here.".into(),
            Some(s) => why_failed(s),
        });
        true
    }

    /// Whether an ended sign-in no longer says how the server is: it signed
    /// in and lost it since, or it came back after the wait ran out.
    pub fn outdated(&self, servers: &[Server]) -> bool {
        let connected = servers
            .iter()
            .any(|s| s.name == self.server && s.health == Health::Connected);
        match self.state {
            State::Waiting => false,
            State::Done => !connected,
            State::Failed(_) => connected,
        }
    }

    /// The card's three lines, each with its mark.
    pub fn steps(&self) -> [(String, Mark); 3] {
        let (browser, claude) = match self.state {
            State::Waiting => (Mark::Running, Mark::Waiting),
            State::Done => (Mark::Done, Mark::Done),
            State::Failed(_) => (Mark::Failed, Mark::Waiting),
        };
        [
            (format!("Opened {} in your browser", self.site), Mark::Done),
            ("Waiting for you in the browser".into(), browser),
            ("Claude Code gets the sign-in".into(), claude),
        ]
    }
}

/// Why a server still has no sign-in once the wait is over.
fn why_failed(s: &Server) -> String {
    match (&s.health, &s.diagnosis) {
        (Health::Failed(_), Some(d)) if matches!(d.status, 401 | 403) => {
            "The server refused the sign-in. Sign in again with the right account.".into()
        }
        (Health::Failed(_), Some(d)) if d.status == 0 => {
            "The server can't be reached. Check your connection, then try again.".into()
        }
        (Health::Failed(state), _) => format!("Claude still can't connect: {state}."),
        _ => {
            let mins = super::WATCH_FOR.as_secs() / 60;
            format!(
                "No sign-in came back in {mins} minutes. Was the browser page closed? Try again."
            )
        }
    }
}

/// `https://mcp.sentry.dev/mcp` → `mcp.sentry.dev`; a command → the server's name.
fn site(server: &str, target: &str) -> String {
    match claude_ext::host(target) {
        host if target.contains("://") && !host.is_empty() => host.to_string(),
        _ => format!("{server}'s sign-in page"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::claude_ext::{Diagnosis, Scope};

    fn server(health: Health) -> Server {
        Server {
            name: "sentry".into(),
            scope: Scope::User,
            transport: "http".into(),
            target: "https://mcp.sentry.dev/mcp".into(),
            headers: Vec::new(),
            env: Vec::new(),
            health,
            rules: Vec::new(),
            diagnosis: None,
        }
    }

    const WAIT: Duration = Duration::from_secs(240);

    #[test]
    fn the_card_names_the_site_the_browser_opens() {
        let now = Instant::now();
        let s = SignIn::new("sentry", "https://mcp.sentry.dev/mcp?x=1", now, WAIT);
        assert_eq!(s.site, "mcp.sentry.dev");
        let s = SignIn::new("box", "http://box.example:8443/mcp", now, WAIT);
        assert_eq!(s.site, "box.example");
        let s = SignIn::new("local", "npx some-mcp", now, WAIT);
        assert_eq!(s.site, "local's sign-in page");
    }

    #[test]
    fn a_connected_server_ends_the_wait() {
        let now = Instant::now();
        let mut s = SignIn::new("sentry", "https://mcp.sentry.dev/mcp", now, WAIT);
        assert!(!s.update(&[server(Health::NeedsAuth)], now));
        assert!(s.waiting());
        let marks: Vec<Mark> = s.steps().iter().map(|(_, m)| *m).collect();
        assert_eq!(marks, [Mark::Done, Mark::Running, Mark::Waiting]);

        assert!(s.update(&[server(Health::Connected)], now));
        assert_eq!(s.state, State::Done);
        assert!(s.steps().iter().all(|(_, m)| *m == Mark::Done));
        // An ended sign-in stays as it ended, until the server says otherwise.
        assert!(!s.outdated(&[server(Health::Connected)]));
        assert!(!s.update(&[server(Health::NeedsAuth)], now + WAIT));
        assert_eq!(s.state, State::Done);
        assert!(s.outdated(&[server(Health::NeedsAuth)]));
    }

    #[test]
    fn a_wait_that_runs_out_says_why() {
        let now = Instant::now();
        let later = now + WAIT;
        let mut s = SignIn::new("sentry", "https://mcp.sentry.dev/mcp", now, WAIT);
        assert!(s.update(&[server(Health::NeedsAuth)], later));
        assert!(matches!(&s.state, State::Failed(w) if w.starts_with("No sign-in came back")));
        assert_eq!(s.steps()[1].1, Mark::Failed);
        // The sign-in came back after all.
        assert!(!s.outdated(&[server(Health::NeedsAuth)]));
        assert!(s.outdated(&[server(Health::Connected)]));

        let mut refused = server(Health::Failed("Failed to connect".into()));
        refused.diagnosis = Some(Diagnosis {
            status: 401,
            message: String::new(),
            oauth: true,
        });
        let mut s = SignIn::new("sentry", "https://mcp.sentry.dev/mcp", now, WAIT);
        assert!(s.update(&[refused], later));
        assert!(matches!(&s.state, State::Failed(w) if w.contains("refused")));

        let mut s = SignIn::new("sentry", "https://mcp.sentry.dev/mcp", now, WAIT);
        assert!(!s.update(&[], now));
        assert!(s.update(&[], later));
        assert!(matches!(&s.state, State::Failed(w) if w.contains("no longer installed")));
    }
}
