//! Everything a person signs in to or sets up for Arakun: an agent, git, the
//! GitHub CLI, a service. Each is a [`Connection`] that says how it stands and
//! what fixes it, so Settings, onboarding and `arakun doctor` show them the
//! same way (ADR 0010).

pub mod agents;
pub mod cli;
pub mod credentials;
pub mod git;
pub mod github;
mod registry;
mod watch;

use gpui::SharedString;

pub use registry::Registry;
pub use watch::{POLL, WAIT, Waited, Watch};

/// The connections core has, in the order they are listed. The app adds the
/// account and the services, whose code is in `src/`; `arakun-server` uses
/// these as they are.
pub fn registry() -> Registry {
    let mut r = Registry::default();
    for agent in agents::all() {
        r.register(std::sync::Arc::new(agent));
    }
    r.register(std::sync::Arc::new(git::Git::default()));
    r.register(std::sync::Arc::new(github::GitHubCli::new()));
    r
}

/// Where a connection is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Agents,
    /// git, the GitHub CLI, the Arakun account.
    Code,
    Services,
}

/// How a connection stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Works. `who` is the account or workspace, when the connection can tell.
    Ready {
        who: Option<String>,
    },
    NeedsSignIn,
    /// Was signed in; the sign-in ran out or was taken back.
    Expired,
    /// Not installed.
    Missing {
        install: Install,
    },
    /// Installed and signed in, and still not usable: `what` says what is left.
    NeedsSetup {
        what: SharedString,
    },
    /// It could not be asked. Never shown as signed out: being offline is not
    /// a reason to sign in again.
    Offline,
    /// The connection can't tell; `why` says what it saw.
    Unknown {
        why: SharedString,
    },
    /// Not used. Not counted as a problem.
    Off,
}

impl Status {
    pub fn is_ready(&self) -> bool {
        matches!(self, Status::Ready { .. })
    }

    /// Whether the person has something to do. Offline, Unknown and Off are
    /// not theirs to fix from here.
    pub fn needs_person(&self) -> bool {
        matches!(
            self,
            Status::NeedsSignIn
                | Status::Expired
                | Status::Missing { .. }
                | Status::NeedsSetup { .. }
        )
    }
}

/// How to install what is missing.
#[derive(Clone, Debug, PartialEq)]
pub enum Install {
    /// A page that says how.
    Page(String),
    /// A command that installs it, run in a terminal.
    Command { program: String, args: Vec<String> },
}

/// How a sign-in, or a fix, is done.
#[derive(Clone, Debug, PartialEq)]
pub enum SignIn {
    /// A CLI's own sign-in, run in a terminal.
    Terminal { program: String, args: Vec<String> },
    /// A page in the browser, such as an OAuth sign-in.
    Browser { url: String },
    /// Values the person types; [`Connection::submit`] keeps them.
    Form(Form),
    /// GitHub's device flow, which the app runs: the Arakun account.
    DeviceCode,
    /// The ways an agent from the ACP registry says it signs in, to pick from.
    Acp {
        methods: Vec<crate::agent::auth::Method>,
    },
}

/// How signing out is done.
#[derive(Clone, Debug, PartialEq)]
pub enum SignOut {
    Terminal {
        program: String,
        args: Vec<String>,
    },
    /// Arakun forgets what it keeps for the connection.
    Forget,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// What [`Connection::submit`] finds the value by.
    pub key: &'static str,
    pub label: SharedString,
    /// Typed into a field that hides it, and never shown again.
    pub secret: bool,
    /// What the field starts with, such as the name git already has.
    pub value: String,
}

/// A failure a connection recognized: how it leaves the connection and what
/// fixes it. Errors carry one, so a view never reads its own words back.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// The [`Connection::id`] it is about.
    pub connection: String,
    pub status: Status,
    pub fix: Option<SignIn>,
}

pub trait Connection: Send + Sync {
    /// Stable, for settings and links: "agent:claude", "git", "github-cli".
    fn id(&self) -> &str;
    fn group(&self) -> Group;
    fn label(&self) -> SharedString;
    /// What a search finds it by: its label, and the name it had before.
    fn search_text(&self) -> SharedString {
        self.label()
    }
    /// Asks how it stands. It may start a process or reach the network, so it
    /// runs off the UI thread; [`Registry::check_all`] bounds how long it takes.
    fn check(&self) -> Status;
    fn sign_in(&self) -> Option<SignIn> {
        None
    }
    fn sign_out(&self) -> Option<SignOut> {
        None
    }
    /// Does [`SignOut::Forget`]: drops what Arakun keeps for the connection.
    fn forget(&self) {}
    /// Keeps what the person typed into the [`SignIn::Form`]. The error says,
    /// in the person's language, what was wrong with it.
    fn submit(&self, _values: &[(&str, &str)]) -> Result<(), SharedString> {
        Err(crate::t!("connection-no-form"))
    }
    /// Recognizes a failure from this connection's own tool or service.
    fn classify(&self, _error: &str) -> Option<Problem> {
        None
    }
}
