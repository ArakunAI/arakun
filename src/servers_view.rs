//! The Computers tab: every computer this app runs sessions on, in one list.
//! This computer comes first, then the servers: machines running
//! `arakun server`, paired with the link one prints or signed in to the same
//! account, which join the list by themselves. The computer picked in the
//! list fills the side beside it: how it is reached, its environments and
//! their sessions, and its settings. A server's folders and sessions live in
//! the projects, as the app's own (`shell::servers`): a session picked here
//! opens there.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable as _, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use serde_json::Value;

use crate::cloud::CloudSize;
use crate::input::{InputEvent, TextInput};
use crate::model::Status;
use crate::servers::balance::{Balance, Preference};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Tone, Type, Typography as _, icon, motion};

/// A setting of a cloud environment that its owner chooses, with the choice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CloudSetting {
    /// How long one task may run, in minutes, or `None` for no limit.
    RunLimit(Option<u32>),
    /// What it runs on from its next start.
    Size(CloudSize),
}

pub enum ServersEvent {
    /// Ask the operator for access to cloud environments, with what for.
    CloudAsk(String),
    /// Make another cloud environment.
    CloudMake,
    /// Wake, stop or remove a cloud environment, by its label.
    Cloud {
        label: String,
        act: crate::cloud::CloudAct,
    },
    /// Change a setting of a cloud environment.
    CloudSet { label: String, to: CloudSetting },
    /// Preview, a checkpoint or the allowed hosts of a cloud environment.
    CloudDo { label: String, what: CloudDo },
    /// What the Keychain card of a cloud environment asks for.
    CloudKeychain {
        label: String,
        act: crate::keychain::Act,
    },
    /// Open Settings › Keychain, at the form for a new secret with `add`.
    OpenKeychain { add: bool },
    /// Make a cloud environment with the files of a checkpoint of the one
    /// with this label.
    CloudFork { label: String, checkpoint: String },
    /// Try again to connect to a cloud environment being set up.
    CloudReconnect,
    /// Open a terminal on a cloud environment that signs `agent` in there.
    CloudSignIn { label: String, agent: SignInAgent },
    /// Open the page on GitHub that gives cloud environments access to
    /// repositories, from the setup of the one with this label.
    CloudConnectGitHub { label: String },
    /// Go on with a cloud environment's setup without GitHub.
    CloudSkipGitHub { label: String },
    /// End a cloud environment's setup without signing an agent in.
    CloudSkipSignIn { label: String },
    /// Pair with the server this link is for, copying the MCP sign-ins
    /// there or not.
    Pair { link: String, sign_ins: bool },
    /// Copy the MCP sign-ins to a server, or take them off it.
    SignIns { server: String, on: bool },
    /// Give up the pairing under way.
    CancelPairing,
    /// Remove a server: it is told to forget this app, and one on the
    /// account is taken off the account too.
    Remove(String),
    /// Makes a folder already on the server one sessions can start in.
    AddPlace { server: String, path: String },
    /// Clones a repository on the server, into a folder sessions can start in.
    Clone { server: String, url: String },
    /// Open one of a server's sessions in its project.
    Open { server: String, session: String },
    /// Open one of this computer's sessions, in the environment at `env`.
    OpenHere { env: PathBuf, session: String },
    /// Spread new environments across the computers, or not.
    Spread(bool),
    /// How much a server, or this computer for `None`, is wanted for new environments.
    Prefer {
        server: Option<String>,
        preference: Preference,
    },
    /// Sign in, so the servers on the account show up.
    SignIn,
    /// Link a GitHub account, which cloud access needs.
    LinkGitHub,
}

/// How the connection to a server stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    Connecting,
    Connected,
    /// Not reachable for now, and why; it is tried again by itself.
    Away(String),
    /// The server will not have this app; pairing again is the way back.
    Refused(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub status: Status,
    /// Unix seconds of its last activity.
    pub updated: u64,
    /// The folder it runs in, as its place's path. Empty from a server that
    /// does not say: `env`, the folder's name, is all there is then.
    pub place: String,
    pub env: String,
    /// Archived on its server: the sidebar leaves it out.
    pub settled: bool,
}

impl SessionRow {
    /// Whether the session runs in `place`.
    pub fn in_place(&self, place: &PlaceRow) -> bool {
        if self.place.is_empty() {
            !self.env.is_empty() && self.env == place.project
        } else {
            self.place == place.path
        }
    }
}

/// A folder on the server where a session can start.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceRow {
    pub path: String,
    pub project: String,
    pub branch: String,
    /// The key of the agent sessions start with there.
    pub agent: String,
    /// The repository's main folder there, which its worktrees share.
    pub repo: String,
    /// Its `origin`, by which the same project is found here. Empty when
    /// the server does not say (an older one) or it has none.
    pub origin: String,
    /// Whether its agents run sandboxed. None from a server that doesn't let
    /// a device change it (an older one).
    pub sandbox: Option<bool>,
}

/// How the app gets to a server, as the detail says it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Via {
    /// Its own socket, sealed end to end. `clear`: over plain http, and paired
    /// before the socket was sealed, so the server's key is not checked yet.
    Direct { clear: bool },
    /// Through the relay with the account's sign-in.
    Account,
    /// Paired through the relay by link, before accounts.
    OldRelay,
}

/// An agent signed in on a computer, from its `usage` message: its plan and
/// the limits that are running.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentRow {
    pub name: String,
    pub plan: String,
    /// Each running window, how full it is in percent, and when it starts over.
    pub limits: Vec<(String, u64, Option<String>)>,
    /// What is wrong with its account, when something is.
    pub problem: Option<String>,
}

/// The agents signed in, from a `usage` message (`wire::plan_usage`): those
/// with limits to show, then the others by name.
pub fn agents_of(usage: &Value) -> Vec<AgentRow> {
    let cards = || {
        let all = usage["agents"].as_array().into_iter().flatten();
        all.filter(|c| c["signed_in"] == true)
    };
    let mut rows: Vec<AgentRow> = cards()
        .map(|c| AgentRow {
            name: c["name"].as_str().unwrap_or("").to_string(),
            plan: c["plan"].as_str().unwrap_or("").to_string(),
            limits: c["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| {
                    Some((
                        r["label"].as_str()?.to_string(),
                        r["percent"].as_u64()?,
                        r["detail"].as_str().map(str::to_string),
                    ))
                })
                .collect(),
            problem: (c["tone"] == "danger")
                .then(|| c["note"].as_str().map(str::to_string))
                .flatten(),
        })
        .filter(|a| !a.name.is_empty())
        .collect();
    for agent in signed_in_of(usage).unwrap_or_default() {
        if !cards().any(|c| c["agent"] == agent.id()) {
            rows.push(AgentRow {
                name: agent.name().to_string(),
                plan: String::new(),
                limits: Vec::new(),
                problem: None,
            });
        }
    }
    rows
}

/// The agents a `usage` message says have a sign-in on that server. `None`
/// from a server that does not say, or has not read it yet.
pub fn signed_in_of(usage: &Value) -> Option<Vec<SignInAgent>> {
    let ids = usage["signed_in"].as_array()?;
    let has = |a: &SignInAgent| ids.iter().any(|i| i == a.id());
    Some(SignInAgent::ALL.into_iter().filter(has).collect())
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerRow {
    pub id: String,
    pub name: String,
    pub origin: String,
    pub reach: Reach,
    pub sessions: Vec<SessionRow>,
    pub places: Vec<PlaceRow>,
    pub via: Via,
    /// Its label on the relay, when it is reached through it.
    pub label: Option<String>,
    /// Unix seconds it connected at, while it is connected.
    pub since: Option<u64>,
    /// Unix seconds it was last heard from, when that is known.
    pub seen: Option<u64>,
    /// Its agents, from its last `usage` message.
    pub agents: Vec<AgentRow>,
    /// The agents with a sign-in there. `None` until it says so, which an
    /// older server never does.
    pub signed_in: Option<Vec<SignInAgent>>,
    /// This app copies its MCP sign-ins there.
    pub sign_ins: bool,
    /// The server last said it holds some this app copied.
    pub holds_sign_ins: bool,
    /// One of the account's cloud environments: Remove deletes it, files and all.
    pub cloud: bool,
}

/// A server signed in to the same account, as the account lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineRow {
    pub label: String,
    pub name: String,
    pub online: bool,
    /// Unix seconds the relay last saw it.
    pub last_seen: u64,
}

/// The account's servers, as far as the account has said.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum YourServers {
    #[default]
    SignedOut,
    Loading,
    Listed(Vec<MachineRow>),
    /// The account could not be asked, and why.
    Failed(String),
}

/// The account's cloud environments, as far as the account has said.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum CloudState {
    /// Signed out, not asked yet, or not set up on this service.
    #[default]
    Hidden,
    /// No access yet: where the request stands.
    Ask(crate::cloud::CloudAccess),
    /// Access: the environments made so far, in the order they were made,
    /// and this month's hours, which they share.
    Ready {
        machines: Vec<crate::cloud::CloudMachine>,
        usage: Option<crate::cloud::CloudUsage>,
    },
}

/// A call to the service under way in the Cloud section.
#[derive(Clone, Debug, PartialEq)]
pub enum CloudCall {
    Ask,
    Make,
    /// The link that connects GitHub.
    GitHub,
    /// A wake, stop or removal of the environment with this label. A wake or
    /// a stop lasts until the account shows it done, which can be after the
    /// call itself gave up.
    Act {
        label: String,
        act: crate::cloud::CloudAct,
    },
    /// A change of a setting of the environment with this label.
    Set(String),
    Do {
        label: String,
        what: CloudDo,
    },
}

/// What the cards on a cloud environment's page ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum CloudDo {
    /// Open the web server on this port in the browser.
    Preview(u16),
    /// Keep the files as they are now, under this name.
    Save(String),
    /// Go back to the checkpoint with this ID.
    Restore(String),
    RemoveCheckpoint(String),
    /// Allow only these hosts, or any with `None`.
    Hosts(Option<Vec<String>>),
}

/// A card on a cloud environment's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudCard {
    Preview,
    Checkpoints,
    Network,
}

impl CloudDo {
    /// The card that asks for it, which also says why it failed.
    pub fn card(&self) -> CloudCard {
        match self {
            CloudDo::Preview(_) => CloudCard::Preview,
            CloudDo::Save(_) | CloudDo::Restore(_) | CloudDo::RemoveCheckpoint(_) => {
                CloudCard::Checkpoints
            }
            CloudDo::Hosts(_) => CloudCard::Network,
        }
    }
}

/// What a cloud environment's page shows of it besides its state. `None`
/// from a service that does not have it: its card is not shown.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CloudMore {
    pub checkpoints: Option<crate::cloud::CloudCheckpoints>,
    pub hosts: Option<crate::cloud::CloudHosts>,
    pub keychain: Option<crate::cloud::CloudKeychain>,
}

/// The Keychain card of a cloud environment.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys {
    pub state: KeysState,
    /// It has secrets now, whoever gave them.
    pub unlocked: bool,
    pub rows: Vec<KeyRow>,
    /// A call is under way.
    pub busy: bool,
    /// The keychain shown is the last copy, which cannot be changed now.
    pub offline: bool,
    pub failed: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysState {
    Unlocked,
    /// One of the person's, which gets its secrets once it runs.
    Locked,
    /// Not made or unlocked by the person before: it asks.
    New,
    /// This computer cannot open the keychain.
    Shut,
    /// Its server is too old.
    Update,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyRow {
    /// The secret's id, on a computer that can open the keychain.
    pub id: Option<String>,
    pub name: String,
    /// The environment variable agents get it in.
    pub variable: String,
    pub hosts: String,
    pub taken_back: bool,
}

impl Keys {
    /// Whether the environment has a key `agent` runs on in place of a sign-in.
    fn cover(&self, agent: SignInAgent) -> bool {
        let covers = |r: &KeyRow| !r.taken_back && agent.keys().contains(&r.variable.as_str());
        self.unlocked && self.rows.iter().any(covers)
    }
}

/// Why the last thing a card asked for failed.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudFailed {
    pub label: String,
    pub card: CloudCard,
    pub why: String,
}

/// The Cloud section: the state, the calls under way, and what went wrong
/// last.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CloudRow {
    pub state: CloudState,
    pub calls: Vec<CloudCall>,
    pub error: Option<String>,
    /// The environments made in this app session, followed through their
    /// setup. A restart forgets them, and their cards show one line again.
    pub setups: Vec<Setup>,
    /// Whether GitHub is connected for the account, asked during a setup.
    /// `None` while not known, and from a service that cannot connect it: a
    /// setup then has no step for it.
    pub github: Option<bool>,
    /// The rest of each environment, by its label.
    pub more: BTreeMap<String, CloudMore>,
    pub keys: BTreeMap<String, Keys>,
    pub failed: Option<CloudFailed>,
}

/// One step of making a cloud environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupStep {
    /// The service starts the container.
    Start,
    /// The container installs `arakun-server` and the agents' adapters on its
    /// empty disk, then starts the server, which dials the relay.
    Install,
    /// This app connects to that server.
    Connect,
    /// This app gives it its secrets. It runs beside the others, which do
    /// not wait for it.
    Keychain,
    /// The person installs the GitHub App git and `gh` work through there, or
    /// skips it. Only where the service has the app.
    GitHub,
    /// The person signs an agent in there, in a terminal, or skips it.
    SignIn,
}

impl SetupStep {
    /// The steps that follow one another.
    pub const ALL: [SetupStep; 4] = [
        SetupStep::Start,
        SetupStep::Install,
        SetupStep::Connect,
        SetupStep::SignIn,
    ];

    pub fn name(self) -> SharedString {
        match self {
            SetupStep::Start => t!("computers-cloud-step-start"),
            SetupStep::Install => t!("computers-cloud-step-install"),
            SetupStep::Connect => t!("computers-cloud-step-connect"),
            SetupStep::Keychain => t!("computers-cloud-step-keychain"),
            SetupStep::GitHub => t!("computers-cloud-step-github"),
            SetupStep::SignIn => t!("computers-cloud-step-sign-in"),
        }
    }

    /// How long the step takes at most as a rule; past it the card says it
    /// is taking longer than usual. Not measured yet: the install's own
    /// limit is 2 minutes (`UPDATE_SECONDS` in the cloud Worker).
    pub fn usual(self) -> Duration {
        match self {
            SetupStep::Start | SetupStep::Connect | SetupStep::Keychain => Duration::from_secs(60),
            SetupStep::Install => Duration::from_secs(150),
            // They wait on the person, who takes the time they need.
            SetupStep::GitHub | SetupStep::SignIn => Duration::MAX,
        }
    }
}

/// Where one step of a setup stands.
#[derive(Clone, Debug, PartialEq)]
pub enum StepState {
    Waiting,
    Running,
    /// It waits on the person.
    Asking,
    Done,
    /// It failed, and why, in words to show.
    Failed(String),
}

/// An agent the sign-in step signs in, in a terminal on the environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInAgent {
    Claude,
    Codex,
}

impl SignInAgent {
    pub const ALL: [SignInAgent; 2] = [SignInAgent::Claude, SignInAgent::Codex];

    /// What a server calls it.
    fn id(self) -> &'static str {
        match self {
            SignInAgent::Claude => "claude",
            SignInAgent::Codex => "codex",
        }
    }

    /// The variables that hold a key it runs on.
    fn keys(self) -> &'static [&'static str] {
        match self {
            SignInAgent::Claude => &["ANTHROPIC_API_KEY"],
            SignInAgent::Codex => &["OPENAI_API_KEY", "CODEX_API_KEY"],
        }
    }

    /// What the terminal runs. The bare name: a session's sign-in uses the
    /// full path its server found, which is not known before a session.
    pub fn line(self) -> &'static str {
        match self {
            SignInAgent::Claude => "claude /login", // l10n: a shell command
            SignInAgent::Codex => "codex login",    // l10n: a shell command
        }
    }

    /// Its name, as the buttons and the closing line say it.
    pub fn name(self) -> &'static str {
        match self {
            SignInAgent::Claude => "Claude", // l10n: a product name
            SignInAgent::Codex => "Codex",   // l10n: a product name
        }
    }
}

/// How long GitHub is asked about after its page was opened: a person may
/// stop there, and opens it again to go on.
pub const GITHUB_WAIT: Duration = Duration::from_secs(15 * 60);

/// The folder a cloud environment adds for sessions on its first start
/// (`cloud/machine/entrypoint.sh`), where the sign-in terminal opens.
pub const CLOUD_WORK: &str = "/work";

/// A cloud environment made in this app session, followed through its setup.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Setup {
    /// Its label, once the service answered the request to make it.
    pub label: Option<String>,
    /// Why the request to make it failed.
    pub error: Option<String>,
    /// When each step, in the order of `SetupStep::ALL`, was first seen
    /// running.
    pub since: [Option<Instant>; 4],
    /// When the page that connects GitHub was last opened from it.
    pub github_opened: Option<Instant>,
    /// The person skipped connecting GitHub.
    pub github_skipped: bool,
    /// The agents a sign-in terminal was opened for, last one last.
    pub opened: Vec<SignInAgent>,
    /// The person skipped the sign-in.
    pub skipped: bool,
    /// Every step was done: the card shows its usual line again, with the
    /// sign-in's closing line.
    pub over: bool,
    /// The label of the environment whose checkpoint it is made from.
    pub from: Option<String>,
}

impl Setup {
    /// A request to make an environment, sent at `now`.
    pub fn making(now: Instant) -> Setup {
        Setup {
            since: [Some(now), None, None, None],
            ..Setup::default()
        }
    }

    /// Whether the person was sent to GitHub a short while ago, so the
    /// account is asked whether it is connected.
    pub fn at_github(&self, now: Instant) -> bool {
        !self.over
            && !self.github_skipped
            && self
                .github_opened
                .is_some_and(|t| now.saturating_duration_since(t) < GITHUB_WAIT)
    }
}

/// What the app knows of a cloud environment's server, for its setup.
#[derive(Clone, Copy, Debug, Default)]
pub struct SetupSeen<'a> {
    /// The environment as the account lists it, once it does.
    pub machine: Option<&'a crate::cloud::CloudMachine>,
    /// The account lists its server as online at the relay. A server not
    /// listed yet, which has never dialed it, is not.
    pub online: bool,
    /// How this app's connection to that server stands, once there is one.
    pub reach: Option<&'a Reach>,
    /// A wake is under way: a failed start is being tried again.
    pub waking: bool,
    /// The server has the folder the sign-in terminal opens in.
    pub work: bool,
    /// The agents with a sign-in there.
    pub signed_in: &'a [SignInAgent],
    /// What it has from the keychain.
    pub keys: Option<&'a Keys>,
    /// `CloudRow::github`.
    pub github: Option<bool>,
}

impl SetupSeen<'_> {
    /// Whether sessions with `agent` answer there without signing it in.
    fn ready(&self, agent: SignInAgent) -> bool {
        self.signed_in.contains(&agent) || self.keys.is_some_and(|k| k.cover(agent))
    }
}

/// What a failed start's reason code from the service says.
fn start_failed_line(reason: &str) -> String {
    match reason {
        "not_up" => t!("computers-cloud-failed-not-up"),
        "exited" => t!("computers-cloud-failed-exited"),
        "allowance_used" => t!("computers-cloud-stopped-hours-used"),
        "stopped_all" | "held" => t!("computers-cloud-stopped-by-arakun"),
        _ => t!("computers-cloud-failed-start"),
    }
    .to_string()
}

/// Where each step of a setup stands, from what the app knows now. A step
/// runs only once the one before is done, and a failed step ends the list.
pub fn setup_steps(setup: &Setup, seen: SetupSeen) -> [StepState; 4] {
    use StepState::*;
    let failed = |at: usize, why: String| -> [StepState; 4] {
        std::array::from_fn(|i| match i.cmp(&at) {
            std::cmp::Ordering::Less => Done,
            std::cmp::Ordering::Equal => Failed(why.clone()),
            std::cmp::Ordering::Greater => Waiting,
        })
    };
    let running = |at: usize| -> [StepState; 4] {
        std::array::from_fn(|i| match i.cmp(&at) {
            std::cmp::Ordering::Less => Done,
            std::cmp::Ordering::Equal => Running,
            std::cmp::Ordering::Greater => Waiting,
        })
    };
    if let Some(e) = &setup.error {
        return failed(0, e.clone());
    }
    // Asked for, and not in the list yet.
    let Some(m) = seen.machine else {
        return running(0);
    };
    if !m.running {
        // What the service kept of the last start is about to be replaced.
        if seen.waking {
            return running(0);
        }
        if let Some(f) = &m.start_failed {
            let at = if f.step == "install" { 1 } else { 0 };
            return failed(at, start_failed_line(&f.reason));
        }
        if let Some(limit) = &m.stopped {
            return failed(0, start_failed_line(limit));
        }
        // It ran, and stopped before its server did.
        if setup.since[1].is_some() {
            return failed(1, t!("computers-cloud-failed-stopped").to_string());
        }
        return running(0);
    }
    // Read once the server answers, so an error is the install's result.
    if let Some(e) = &m.update_error {
        return failed(1, e.clone());
    }
    // Its server can be online before the service has read the install's
    // result: the step stays open until it has, so a late error shows.
    if !seen.online || m.installing {
        return running(1);
    }
    match seen.reach {
        // GitHub comes first; an agent's sign-in waits for it.
        Some(Reach::Connected) if seen.github == Some(false) && !setup.github_skipped => {
            [Done, Done, Done, Waiting]
        }
        Some(Reach::Connected)
            if setup.skipped
                || !setup.opened.is_empty()
                || SignInAgent::ALL.iter().any(|a| seen.ready(*a)) =>
        {
            [Done, Done, Done, Done]
        }
        Some(Reach::Connected) => [Done, Done, Done, Asking],
        Some(Reach::Away(why) | Reach::Refused(why)) => failed(2, why.clone()),
        Some(Reach::Connecting) | None => running(2),
    }
}

/// What the app knows of the environment `setup` follows, from the state
/// the Computers tab shows.
pub fn setup_seen<'a>(state: &'a ServersState, setup: &Setup) -> SetupSeen<'a> {
    let Some(label) = setup.label.as_deref() else {
        return SetupSeen::default();
    };
    let machine = match &state.cloud.state {
        CloudState::Ready { machines, .. } => machines.iter().find(|m| m.label == label),
        _ => None,
    };
    let online = match &state.yours {
        YourServers::Listed(rows) => rows.iter().any(|m| m.label == label && m.online),
        _ => false,
    };
    let server = state
        .servers
        .iter()
        .find(|s| s.label.as_deref() == Some(label));
    SetupSeen {
        machine,
        online,
        reach: server.map(|s| &s.reach),
        waking: state.cloud.acting_on(label) == Some(crate::cloud::CloudAct::Wake),
        work: server.is_some_and(|s| s.places.iter().any(|p| p.path == CLOUD_WORK)),
        signed_in: server
            .and_then(|s| s.signed_in.as_deref())
            .unwrap_or_default(),
        keys: state.cloud.keys.get(label),
        github: state.cloud.github,
    }
}

/// Stamps when each step of each setup was first seen running, and ends the
/// setups whose every step is done. Returns whether a step still runs or the
/// person is at GitHub, so the account is asked again soon.
pub fn track_setups(state: &mut ServersState, now: Instant) -> bool {
    let mut setups = std::mem::take(&mut state.cloud.setups);
    let mut running = false;
    for setup in setups.iter_mut().filter(|s| !s.over) {
        let steps = setup_steps(setup, setup_seen(state, setup));
        for (since, step) in setup.since.iter_mut().zip(&steps) {
            if *step == StepState::Running {
                since.get_or_insert(now);
                running = true;
            }
        }
        setup.over = steps.iter().all(|s| *s == StepState::Done);
        running |= state.cloud.github == Some(false) && setup.at_github(now);
    }
    state.cloud.setups = setups;
    running
}

/// What a failed step offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupAction {
    /// Make the environment again, when the request to make it failed.
    MakeAgain,
    /// Wake it: it starts over from the image.
    Wake,
    /// List the account's servers again, which dials a refused one.
    Reconnect,
}

/// The one action a failed setup offers, if any. A start or an install
/// that failed on an environment that still runs has none: a wake does
/// nothing there, and Stop and Remove stay on the card.
pub fn setup_action(setup: &Setup, seen: SetupSeen, steps: &[StepState; 4]) -> Option<SetupAction> {
    let at = steps
        .iter()
        .position(|s| matches!(s, StepState::Failed(_)))?;
    match (at, seen.machine) {
        (2, _) => Some(SetupAction::Reconnect),
        (_, None) if setup.label.is_none() => Some(SetupAction::MakeAgain),
        (_, Some(m)) if !m.running => Some(SetupAction::Wake),
        _ => None,
    }
}

/// One step as a setup card shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct StepLine {
    pub step: SetupStep,
    pub state: StepState,
    /// How long it has run, while it runs.
    pub elapsed: Option<Duration>,
    /// It runs past its usual time.
    pub slow: bool,
    /// What it did, under it.
    pub note: Option<String>,
}

/// The line of the keychain in a setup card, for an environment that gets
/// its secrets by itself.
pub fn keychain_line(steps: &[StepState; 4], keys: Option<&Keys>) -> Option<StepLine> {
    let keys = keys.filter(|k| matches!(k.state, KeysState::Unlocked | KeysState::Locked))?;
    let names: Vec<&str> = keys
        .rows
        .iter()
        .filter(|r| !r.taken_back)
        .map(|r| r.name.as_str())
        .collect();
    let state = match (keys.state, &keys.failed) {
        (KeysState::Unlocked, _) => StepState::Done,
        (_, Some(why)) => StepState::Failed(why.clone()),
        _ if keys.busy || steps[2] == StepState::Done => StepState::Running,
        _ => StepState::Waiting,
    };
    Some(StepLine {
        step: SetupStep::Keychain,
        note: (state == StepState::Done && !names.is_empty()).then(|| names.join(", ")),
        state,
        elapsed: None,
        slow: false,
    })
}

/// The line of GitHub in a setup card, where the service can connect it. It
/// asks once this app is connected to the environment.
pub fn github_line(
    setup: &Setup,
    steps: &[StepState; 4],
    connected: Option<bool>,
) -> Option<StepLine> {
    let skipped = setup.github_skipped;
    let state = match connected? {
        true => StepState::Done,
        false if steps[2] == StepState::Done && !skipped => StepState::Asking,
        false => StepState::Waiting,
    };
    Some(StepLine {
        step: SetupStep::GitHub,
        note: (skipped && state == StepState::Waiting)
            .then(|| t!("computers-cloud-github-skipped").to_string()),
        state,
        elapsed: None,
        slow: false,
    })
}

/// The lines of a setup card at `now`.
pub fn setup_lines(setup: &Setup, steps: &[StepState; 4], now: Instant) -> Vec<StepLine> {
    SetupStep::ALL
        .iter()
        .zip(steps)
        .zip(&setup.since)
        .map(|((step, state), since)| {
            let elapsed = (*state == StepState::Running)
                .then(|| since.map(|t| now.saturating_duration_since(t)))
                .flatten();
            StepLine {
                step: *step,
                state: state.clone(),
                elapsed,
                slow: elapsed.is_some_and(|e| e > step.usual()),
                note: None,
            }
        })
        .collect()
}

/// How often a running setup step's time is drawn again.
const SETUP_CLOCK: Duration = Duration::from_secs(1);

/// Whether a setup that has not ended has a step running now.
pub fn setup_running(state: &ServersState) -> bool {
    state
        .cloud
        .setups
        .iter()
        .filter(|s| !s.over)
        .any(|s| setup_steps(s, setup_seen(state, s)).contains(&StepState::Running))
}

/// What the sign-in step offers now: the agents not signed in yet, or why it
/// cannot, or nothing. It is offered while the step asks, and after setup
/// for the rest of this app session, so the other agent can be signed in,
/// or one after a skip. Only while this app is connected to the server.
#[derive(Clone, Debug, PartialEq)]
pub enum SignInOffer {
    Agents(Vec<SignInAgent>),
    /// The server has no folder for sessions yet, so no terminal opens.
    NoFolder,
}

pub fn sign_in_offer(steps: &[StepState; 4], seen: SetupSeen) -> Option<SignInOffer> {
    if !matches!(steps[3], StepState::Asking | StepState::Done) {
        return None;
    }
    if seen.reach != Some(&Reach::Connected) {
        return None;
    }
    let mut left = SignInAgent::ALL.to_vec();
    left.retain(|a| !seen.ready(*a));
    match (left.is_empty(), seen.work) {
        (true, _) => None,
        (_, true) => Some(SignInOffer::Agents(left)),
        (_, false) => Some(SignInOffer::NoFolder),
    }
}

/// The line under a finished setup: which agent to finish signing in, else
/// which one is ready, or that none is and a session will ask.
pub fn sign_in_closing_line(setup: &Setup, seen: SetupSeen) -> Option<String> {
    if !setup.over {
        return None;
    }
    if let Some(agent) = setup.opened.last().filter(|a| !seen.ready(**a)) {
        return Some(t!("computers-cloud-sign-in-finish", agent = agent.name()).to_string());
    }
    let keyed = |a: &SignInAgent| seen.keys.is_some_and(|k| k.cover(*a));
    let line = match seen.signed_in {
        [first, second, ..] => t!(
            "computers-cloud-sign-in-both",
            first = first.name(),
            second = second.name()
        ),
        [agent] => t!("computers-cloud-sign-in-done", agent = agent.name()),
        [] => match SignInAgent::ALL.into_iter().find(keyed) {
            Some(agent) => t!("computers-cloud-sign-in-key", agent = agent.name()),
            None if setup.skipped => t!("computers-cloud-sign-in-skipped"),
            None => return None,
        },
    };
    Some(line.to_string())
}

/// A step's running time as a clock: "0:42", "2:05".
pub fn step_clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

impl CloudRow {
    pub fn asking(&self) -> bool {
        self.calls.contains(&CloudCall::Ask)
    }

    pub fn making(&self) -> bool {
        self.calls.contains(&CloudCall::Make)
    }

    /// Whether a call on the environment with this label is under way: its
    /// card takes no other until it is done.
    pub fn busy_on(&self, label: &str) -> bool {
        self.calls.iter().any(|c| match c {
            CloudCall::Act { label: l, .. } | CloudCall::Set(l) => l == label,
            // A preview changes nothing there.
            CloudCall::Do {
                what: CloudDo::Preview(_),
                ..
            } => false,
            CloudCall::Do { label: l, .. } => l == label,
            CloudCall::Ask | CloudCall::Make | CloudCall::GitHub => false,
        })
    }

    /// What a card asked for on this environment and is under way.
    fn doing(&self, label: &str, card: CloudCard) -> Option<&CloudDo> {
        self.calls.iter().find_map(|c| match c {
            CloudCall::Do { label: l, what } if l == label && what.card() == card => Some(what),
            _ => None,
        })
    }

    fn failed_on(&self, label: &str, card: CloudCard) -> Option<&str> {
        self.failed
            .as_ref()
            .filter(|f| f.label == label && f.card == card)
            .map(|f| f.why.as_str())
    }

    /// The wake, stop or removal under way on this environment.
    pub fn acting_on(&self, label: &str) -> Option<crate::cloud::CloudAct> {
        self.calls.iter().find_map(|c| match c {
            CloudCall::Act { label: l, act } if l == label => Some(*act),
            _ => None,
        })
    }

    /// Whether `call` would wait on one of the same kind already under way.
    pub fn taken(&self, call: &CloudCall) -> bool {
        match call {
            CloudCall::Do {
                label,
                what: CloudDo::Preview(_),
            } => self.doing(label, CloudCard::Preview).is_some(),
            CloudCall::Act { label, .. } | CloudCall::Set(label) | CloudCall::Do { label, .. } => {
                self.busy_on(label)
            }
            other => self.calls.contains(other),
        }
    }
}

/// The port typed for a preview. Ports under 1024 and the server's own are
/// refused by the service, which says so.
fn preview_port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|p| *p > 0)
}

/// The host in what was typed or pasted, which may be a whole address.
fn host_typed(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
    let host = rest.split(['/', ':', '?', '#']).next().unwrap_or_default();
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// How many of the plan's checkpoints are kept. The files from before the
/// last restore have no name and do not count.
fn kept(list: &crate::cloud::CloudCheckpoints) -> usize {
    list.checkpoints.iter().filter(|c| c.name.is_some()).count()
}

/// A length of time as the service says it: whole minutes under an hour,
/// else hours to a tenth.
pub fn hours(ms: u64) -> String {
    if ms < 3_600_000 {
        let m = (ms as f64 / 60_000.).round() as u64;
        return t!("computers-minutes", count = m).to_string();
    }
    let h = (ms as f64 / 3_600_000. * 10.).round() / 10.;
    t!("computers-hours", count = h).to_string()
}

/// What is left of this month's hours.
pub fn usage_line(u: &crate::cloud::CloudUsage) -> String {
    t!(
        "computers-cloud-hours-left",
        left = hours(u.left_ms),
        allowance = hours(u.allowance_ms)
    )
    .to_string()
}

/// How many cloud environments the plan gives: one from a service from
/// before the count.
fn max_machines(usage: Option<&crate::cloud::CloudUsage>) -> usize {
    usage.and_then(|u| u.max_machines).unwrap_or(1) as usize
}

/// Whether the account may make another cloud environment: it has fewer
/// than its plan gives.
pub fn can_make(
    machines: &[crate::cloud::CloudMachine],
    usage: Option<&crate::cloud::CloudUsage>,
) -> bool {
    machines.len() < max_machines(usage)
}

/// Over New cloud environment: what one is, then how many of the plan's
/// count are made.
pub fn make_line(
    machines: &[crate::cloud::CloudMachine],
    usage: Option<&crate::cloud::CloudUsage>,
) -> String {
    if machines.is_empty() {
        return t!("computers-cloud-intro").to_string();
    }
    t!(
        "computers-cloud-made-of",
        made = machines.len(),
        max = max_machines(usage)
    )
    .to_string()
}

/// The server of a fork that just joined the list, when the page of the
/// environment it was made from is still the one shown.
fn fork_to_pick(old: &ServersState, new: &ServersState, pick: &Pick) -> Option<String> {
    let Pick::Server(shown) = pick else {
        return None;
    };
    let from = old
        .servers
        .iter()
        .find(|s| s.id == *shown)?
        .label
        .as_ref()?;
    new.servers
        .iter()
        .filter(|s| !old.servers.iter().any(|o| o.id == s.id))
        .find(|s| {
            new.cloud
                .setups
                .iter()
                .any(|f| f.from.as_ref() == Some(from) && f.label.is_some() && f.label == s.label)
        })
        .map(|s| s.id.clone())
}

/// Whether the account may ask for access now: never did, or was declined
/// long enough ago.
pub fn can_ask(a: &crate::cloud::CloudAccess, now: u64) -> bool {
    match a.status.as_str() {
        "none" => true,
        "declined" => a.retry_at.is_none_or(|t| t <= now),
        _ => false,
    }
}

/// Where the account's request for access stands.
pub fn access_line(a: &crate::cloud::CloudAccess, now: u64) -> String {
    match a.status.as_str() {
        "pending" => t!("computers-cloud-access-pending").to_string(),
        "granted" => t!("computers-cloud-access-granted").to_string(),
        "declined" => match a.retry_at.filter(|t| *t > now) {
            Some(t) => {
                let days = (t - now).div_ceil(86_400);
                t!("computers-cloud-access-declined-wait", days = days).to_string()
            }
            None => t!("computers-cloud-access-declined").to_string(),
        },
        _ => t!("computers-cloud-access-none").to_string(),
    }
}

/// What the environment's row says: awake, asleep, or why it stopped.
pub fn machine_line(
    m: &crate::cloud::CloudMachine,
    usage: Option<&crate::cloud::CloudUsage>,
) -> String {
    if m.running {
        return t!("computers-cloud-awake").to_string();
    }
    let at_cap = |ms: u64| t!("computers-cloud-stopped-at-cap", time = hours(ms)).to_string();
    match m.stopped.as_deref() {
        None if m.snapshot || m.disk_gone => t!("computers-cloud-asleep").to_string(),
        None => t!("computers-cloud-starting").to_string(),
        // The environment's own run limit; the plan's from a service that
        // does not say it.
        Some("task_cap") => match m.run_limit_minutes {
            Some(Some(min)) if m.run_limit_default => at_cap(u64::from(min) * 60_000),
            Some(Some(min)) => t!(
                "computers-cloud-stopped-run-limit",
                time = hours(u64::from(min) * 60_000)
            )
            .to_string(),
            // No limit now, but it stopped at one chosen before.
            Some(None) => t!("computers-cloud-stopped-chosen-limit").to_string(),
            None => match usage {
                Some(u) => at_cap(u.task_cap_ms),
                None => t!("computers-cloud-stopped-cap").to_string(),
            },
        },
        // The service's own words, when it gives them.
        Some(limit) => match usage.and_then(|u| u.message.clone()) {
            Some(message) => message,
            None if limit == "allowance_used" => {
                t!("computers-cloud-stopped-hours-used").to_string()
            }
            None => t!("computers-cloud-stopped-by-arakun").to_string(),
        },
    }
}

/// Under a sleeping environment's state: how long its disk is kept, or that
/// it was removed. Cloudflare keeps a sleeping disk 30 days from the last
/// sleep or wake, so the owner learns it before the notice comes.
pub fn disk_line(m: &crate::cloud::CloudMachine) -> Option<String> {
    if m.running {
        None
    } else if m.snapshot {
        Some(t!("computers-cloud-disk-kept").to_string())
    } else if m.disk_gone {
        Some(t!("computers-cloud-disk-gone").to_string())
    } else {
        None
    }
}

/// What a size is called.
pub fn size_name(size: CloudSize) -> String {
    match size {
        CloudSize::Standard => t!("computers-cloud-size-standard"),
        CloudSize::Large => t!("computers-cloud-size-large"),
        CloudSize::Xlarge => t!("computers-cloud-size-xlarge"),
        CloudSize::Other => t!("computers-cloud-size-other"),
    }
    .to_string()
}

/// Under the "Size" choice: what the size has, and how fast it uses the
/// month's hours when that is faster than the standard one.
pub fn size_line(size: CloudSize) -> Option<String> {
    let (cpus, memory, rate) = size.has()?;
    Some(if rate == 1 {
        t!("computers-cloud-size-note", cpus = cpus, memory = memory).to_string()
    } else {
        t!(
            "computers-cloud-size-note-rate",
            cpus = cpus,
            memory = memory,
            rate = rate
        )
        .to_string()
    })
}

/// While an environment runs at another size than the one chosen: when the
/// choice starts to count.
pub fn size_later(m: &crate::cloud::CloudMachine) -> Option<String> {
    let (next, now) = (m.size?, m.running_size?);
    (next != now).then(|| {
        t!(
            "computers-cloud-size-later",
            now = size_name(now),
            next = size_name(next)
        )
        .to_string()
    })
}

/// What a run limit is called in the "Sleep after" choice.
pub fn run_limit_label(minutes: Option<u32>) -> String {
    match minutes {
        Some(m) => t!("computers-cloud-run-limit-hours", hours = m / 60).to_string(),
        None => t!("computers-cloud-run-limit-none").to_string(),
    }
}

/// Under the "Sleep after" choice: what it does, and the plan's run limit,
/// which the environment has until its owner chooses. Without a choice the
/// machine's limit is the plan's; after one, `/cloud/usage` still says it.
pub fn run_limit_line(
    m: &crate::cloud::CloudMachine,
    usage: Option<&crate::cloud::CloudUsage>,
) -> String {
    let plan = if m.run_limit_default {
        m.run_limit_minutes
            .flatten()
            .map(|min| u64::from(min) * 60_000)
    } else {
        usage.map(|u| u.task_cap_ms).filter(|ms| *ms > 0)
    };
    match plan {
        Some(ms) => t!("computers-cloud-run-limit-note-plan", time = hours(ms)).to_string(),
        None => t!("computers-cloud-run-limit-note").to_string(),
    }
}

/// The name of a cloud card's button for `act`: what it does, or, while
/// that is under way on the card, that it is happening.
pub fn cloud_act_label(
    act: crate::cloud::CloudAct,
    doing: Option<crate::cloud::CloudAct>,
) -> SharedString {
    use crate::cloud::CloudAct;
    let now = doing == Some(act);
    match (act, now) {
        (CloudAct::Wake, false) => t!("computers-cloud-wake"),
        (CloudAct::Wake, true) => t!("computers-cloud-waking"),
        (CloudAct::Sleep, false) => t!("computers-cloud-stop"),
        (CloudAct::Sleep, true) => t!("computers-cloud-stopping"),
        (CloudAct::Remove, false) => t!("computers-remove"),
        (CloudAct::Remove, true) => t!("computers-cloud-removing"),
    }
}

/// Whether a wake can lift the stop: not one the operator or the month made.
pub fn can_wake(m: &crate::cloud::CloudMachine) -> bool {
    !m.running && matches!(m.stopped.as_deref(), None | Some("task_cap"))
}

/// An environment and its sessions, on any computer.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct EnvRow {
    pub project: String,
    pub branch: String,
    /// Where it is, as shown: `~` for the home folder.
    pub path: String,
    /// This computer's environment, which a session here opens in. `None`
    /// on a server, whose sessions open by their id.
    pub here: Option<PathBuf>,
    /// The latest sessions, newest first.
    pub sessions: Vec<SessionRow>,
    /// How many more there are in the project.
    pub more: usize,
}

/// What the app knows of the computer it runs on.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ThisComputer {
    pub name: String,
    pub envs: Vec<EnvRow>,
    pub agents: Vec<AgentRow>,
}

#[derive(Clone, PartialEq, Default)]
pub struct ServersState {
    pub servers: Vec<ServerRow>,
    /// The servers of the account this app is signed in to.
    pub yours: YourServers,
    /// The account's cloud environments, or the request for access.
    pub cloud: CloudRow,
    /// A pairing is under way.
    pub pairing: bool,
    /// Servers a folder is being added to or cloned on, until they are done.
    pub adding: HashSet<String>,
    /// What went wrong last, until something else happens.
    pub error: Option<String>,
    /// Where new environments go.
    pub balance: Balance,
}

/// Where a server's MCP sign-ins stand, under their switch.
pub fn sign_ins_note(server: &ServerRow) -> SharedString {
    let clear = server.via == (Via::Direct { clear: true });
    match (server.sign_ins && !clear, server.holds_sign_ins) {
        (true, true) => t!("computers-sign-ins-held-on"),
        (true, false) => t!("computers-sign-ins-on"),
        (false, true) => t!("computers-sign-ins-held-off"),
        (false, false) if clear => t!("computers-sign-ins-plain-http"),
        (false, false) => t!("computers-sign-ins-off"),
    }
}

/// How a computer is doing, as a dot and a word. Only what is live gets a
/// color; a computer that is away is gray, whatever the reason.
pub fn presence(reach: &Reach) -> (Tone, SharedString) {
    match reach {
        Reach::Connected => (Tone::Success, t!("computers-online")),
        Reach::Connecting => (Tone::Neutral, t!("computers-connecting")),
        Reach::Away(_) => (Tone::Neutral, t!("computers-offline")),
        Reach::Refused(_) => (Tone::Neutral, t!("computers-not-connected")),
    }
}

/// How many sessions are at work and how many wait on the user.
pub fn counts(sessions: &[SessionRow]) -> (usize, usize) {
    sessions.iter().fold((0, 0), |(w, n), s| match s.status {
        Status::Working => (w + 1, n),
        Status::NeedsInput => (w, n + 1),
        _ => (w, n),
    })
}

/// "3 working · 1 needs you", or nothing when nothing is going on.
pub fn activity(working: usize, needs: usize) -> Option<String> {
    let line = match (working, needs) {
        (0, 0) => return None,
        (_, 0) => t!("computers-activity-working", working = working),
        (0, _) => t!("computers-activity-needs", needs = needs),
        _ => t!("computers-activity-both", working = working, needs = needs),
    };
    Some(line.to_string())
}

/// "4m", "3h": how long ago, short.
fn short_age(t: u64, now: u64) -> String {
    crate::branch_history::short_ago(t, now)
}

/// "just now", "2h ago": when a computer was last seen.
pub fn ago(t: u64, now: u64) -> String {
    match short_age(t, now).as_str() {
        "now" => t!("computers-just-now").to_string(),
        age => t!("computers-ago", age = age).to_string(),
    }
}

/// The line under a server's name in the list: what its sessions are doing
/// while it is connected, and otherwise how it stands and when it was seen.
pub fn row_line(server: &ServerRow, now: u64) -> String {
    let (_, word) = presence(&server.reach);
    match &server.reach {
        Reach::Connected => {
            let (working, needs) = counts(&server.sessions);
            activity(working, needs).unwrap_or_else(|| word.to_string())
        }
        Reach::Away(_) | Reach::Refused(_) => match server.seen {
            Some(t) if t > 0 => {
                t!("computers-row-seen", state = &*word, ago = ago(t, now)).to_string()
            }
            _ => word.to_string(),
        },
        Reach::Connecting => word.to_string(),
    }
}

/// How a server is reached, and for how long, for the detail's header.
pub fn reached(server: &ServerRow, now: u64) -> String {
    let line = match server.via {
        Via::Account => t!("computers-reached-account"),
        Via::Direct { clear: false } => t!("computers-reached-direct"),
        Via::Direct { clear: true } => t!("computers-reached-direct-unchecked"),
        Via::OldRelay => t!("computers-reached-old-relay"),
    };
    let line = match (&server.reach, server.since) {
        (Reach::Connected, Some(since)) => match short_age(since, now).as_str() {
            "now" => t!("computers-reached-just-connected", way = &*line),
            age => t!("computers-reached-connected-for", way = &*line, age = age),
        },
        _ => line,
    };
    line.to_string()
}

/// The servers in the order the list shows them: by name, so a row stays
/// where it is when its server comes and goes.
pub fn ordered(servers: &[ServerRow]) -> Vec<&ServerRow> {
    let mut list: Vec<&ServerRow> = servers.iter().collect();
    list.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    list
}

/// How many sessions of an environment the detail shows.
const SESSIONS_SHOWN: usize = 4;

/// A server's folders as environments, each with its latest sessions.
pub fn server_envs(server: &ServerRow) -> Vec<EnvRow> {
    server
        .places
        .iter()
        .map(|place| {
            let mut sessions: Vec<SessionRow> = server
                .sessions
                .iter()
                .filter(|s| s.in_place(place))
                .cloned()
                .collect();
            sessions.sort_by_key(|s| std::cmp::Reverse(s.updated));
            let more = sessions.len().saturating_sub(SESSIONS_SHOWN);
            sessions.truncate(SESSIONS_SHOWN);
            EnvRow {
                project: place.project.clone(),
                branch: place.branch.clone(),
                path: tilde(&place.path),
                here: None,
                sessions,
                more,
            }
        })
        .collect()
}

/// `path` with a home folder (`/home/<user>`, `/Users/<user>`, `/root`)
/// written `~`, as a server's paths are shown.
pub fn tilde(path: &str) -> String {
    let rest = if let Some(r) = path.strip_prefix("/root") {
        Some(r)
    } else {
        ["/home/", "/Users/"].iter().find_map(|home| {
            let after = path.strip_prefix(home)?;
            let user_end = after.find('/').unwrap_or(after.len());
            (user_end > 0).then(|| &after[user_end..])
        })
    };
    match rest {
        Some(r) if r.is_empty() || r.starts_with('/') => format!("~{r}"),
        _ => path.to_string(),
    }
}

/// A relay label shortened for a row: its first and last four characters.
pub fn short_label(label: &str) -> String {
    if label.chars().count() <= 10 {
        return label.to_string();
    }
    let head: String = label.chars().take(4).collect();
    let tail: String = label.chars().skip(label.chars().count() - 4).collect();
    format!("{head}…{tail}")
}

/// A session's state as a word, and its tone: live states only take a color.
pub fn session_word(status: Status) -> (Tone, SharedString) {
    match status {
        Status::Working => (Tone::Info, t!("computers-session-working")),
        Status::NeedsInput => (Tone::Warning, t!("computers-session-needs-you")),
        Status::Error => (Tone::Danger, t!("computers-session-failed")),
        Status::Idle => (Tone::Neutral, t!("computers-session-idle")),
    }
}

/// "4 environments in 2 projects".
fn projects_of(envs: &[EnvRow]) -> usize {
    envs.iter()
        .map(|e| e.project.as_str())
        .collect::<BTreeSet<_>>()
        .len()
}

/// The computer picked in the list.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    This,
    Server(String),
}

/// What "Add a computer" shows.
#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    /// A server of your own, signed in to your account.
    Account,
    /// A pairing link from a server reached directly.
    Link,
}

/// The list of computers, as wide as a sidebar.
const LIST_W: f32 = 300.;
/// As narrow as the list gets in a narrow pane, and as narrow as the detail
/// gets before the list gives way.
const LIST_MIN_W: f32 = 220.;
const DETAIL_MIN_W: f32 = 320.;
/// The column of the detail with the Computer card and the settings.
const SIDE_W: f32 = 320.;

/// What a server is installed with.
const INSTALL: &str = "curl -fsSL https://arakun.ai/install-server | sh"; // l10n: a shell command

/// The port a preview offers first.
const FIRST_PORT: &str = "5173";

/// What was typed and pressed on the page of one cloud environment.
struct CloudDraft {
    /// The environment it is for: another one's page starts empty.
    label: Option<String>,
    port: Entity<TextInput>,
    checkpoint: Entity<TextInput>,
    host: Entity<TextInput>,
    /// Restore or Remove was pressed once on a checkpoint; the next press counts.
    confirm: Option<CloudDo>,
    /// The hosts allowed before the limit was turned off, for when it is
    /// turned on again.
    hosts: Vec<String>,
}

pub struct ServersView {
    state: ServersState,
    this: ThisComputer,
    pick: Pick,
    /// "Add a computer" is open, on this way.
    sheet: Option<Sheet>,
    /// The form to add a folder is open on this server.
    adding_place: Option<String>,
    link: Entity<TextInput>,
    /// What to clone on a server, and a folder already there.
    clone_url: Entity<TextInput>,
    folder: Entity<TextInput>,
    /// The server what is in those two was typed for.
    draft_for: Option<String>,
    /// Remove was pressed once on this server; the next press counts.
    confirm_remove: Option<String>,
    /// What the account would use a cloud environment for, in its request.
    cloud_reason: Entity<TextInput>,
    /// Remove was pressed once on the cloud environment with this label.
    confirm_cloud_remove: Option<String>,
    /// What the cards of a cloud environment's page hold until it is asked for.
    cloud_draft: CloudDraft,
    /// The ⋯ menu is open on this server.
    menu: Option<String>,
    /// The pairing by link copies the MCP sign-ins.
    pair_sign_ins: bool,
    focus: FocusHandle,
    _inputs: Vec<Subscription>,
    /// Draws again in a second while a setup step runs, so its time moves
    /// with Reduce motion on too, when the spinner draws nothing new.
    _clock: Option<gpui::Task<()>>,
}

impl EventEmitter<ServersEvent> for ServersView {}

impl ServersView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let link = cx.new(|cx| TextInput::new("https://…", cx).mono().redacted());
        let clone_url = cx.new(|cx| TextInput::new(t!("computers-clone-placeholder"), cx));
        let folder = cx.new(|cx| TextInput::new("~/code/app", cx).mono());
        let cloud_reason =
            cx.new(|cx| TextInput::new(t!("computers-cloud-reason-placeholder"), cx));
        let cloud_draft = CloudDraft {
            label: None,
            // Vite's port: the likeliest one until another is typed.
            port: cx.new(|cx| {
                let mut port = TextInput::new("", cx).mono();
                port.set_text(FIRST_PORT, cx);
                port
            }),
            checkpoint: cx
                .new(|cx| TextInput::new(t!("computers-cloud-checkpoint-placeholder"), cx)),
            host: cx.new(|cx| TextInput::new(t!("computers-cloud-host-placeholder"), cx)),
            confirm: None,
            hosts: Vec::new(),
        };
        let on_submit = |cx: &mut Context<Self>,
                         input: &Entity<TextInput>,
                         act: fn(&mut Self, &mut Context<Self>)| {
            cx.subscribe(input, move |this, _, ev: &InputEvent, cx| {
                match ev {
                    InputEvent::Submit => act(this, cx),
                    // The button beside it goes on or off.
                    InputEvent::Changed => cx.notify(),
                    _ => {}
                }
            })
        };
        let inputs = vec![
            on_submit(cx, &link, Self::pair),
            on_submit(cx, &clone_url, Self::clone_repo),
            on_submit(cx, &folder, Self::add_folder),
            on_submit(cx, &cloud_reason, Self::ask_cloud),
            on_submit(cx, &cloud_draft.port, Self::open_preview),
            on_submit(cx, &cloud_draft.checkpoint, Self::save_checkpoint),
            on_submit(cx, &cloud_draft.host, Self::add_host),
        ];
        Self {
            state: ServersState::default(),
            this: ThisComputer::default(),
            pick: Pick::This,
            sheet: None,
            adding_place: None,
            link,
            clone_url,
            folder,
            draft_for: None,
            confirm_remove: None,
            cloud_reason,
            confirm_cloud_remove: None,
            cloud_draft,
            _clock: None,
            menu: None,
            pair_sign_ins: false,
            focus: cx.focus_handle(),
            _inputs: inputs,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub fn set_state(&mut self, state: ServersState, cx: &mut Context<Self>) {
        if self.state == state {
            return;
        }
        // A server that just joined, paired or through the account, has the
        // floor while "Add a computer" is open: it is what the user waited for.
        let new = state
            .servers
            .iter()
            .find(|s| !self.state.servers.iter().any(|o| o.id == s.id))
            .map(|s| s.id.clone());
        if let (Some(id), Some(_)) = (new, self.sheet) {
            self.link.update(cx, |i, cx| i.set_text("", cx));
            self.sheet = None;
            self.pick = Pick::Server(id);
        }
        if let Some(id) = fork_to_pick(&self.state, &state, &self.pick) {
            self.pick = Pick::Server(id);
        }
        self.clear_done_drafts(&state, cx);
        let known = |id: &str| state.servers.iter().any(|s| s.id == id);
        if let Pick::Server(id) = &self.pick
            && !known(id)
        {
            self.pick = Pick::This;
        }
        if self.adding_place.as_deref().is_some_and(|id| !known(id)) {
            self.adding_place = None;
        }
        if self.menu.as_deref().is_some_and(|id| !known(id)) {
            self.menu = None;
        }
        self.state = state;
        cx.notify();
    }

    /// What the app knows of this computer now.
    pub fn set_this(&mut self, this: ThisComputer, cx: &mut Context<Self>) {
        if self.this != this {
            self.this = this;
            cx.notify();
        }
    }

    /// Shows the page of `server`.
    pub fn pick(&mut self, server: &str, cx: &mut Context<Self>) {
        self.pick = Pick::Server(server.to_string());
        self.menu = None;
        cx.notify();
    }

    /// The form to clone a repository on `server`, or add one of its folders.
    pub fn add_place(&mut self, server: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What was typed for another server is not meant for this one.
        if self.draft_for.as_deref() != Some(server) {
            self.clone_url.update(cx, |i, cx| i.set_text("", cx));
            self.folder.update(cx, |i, cx| i.set_text("", cx));
            self.draft_for = Some(server.to_string());
        }
        self.pick = Pick::Server(server.to_string());
        self.adding_place = Some(server.to_string());
        self.menu = None;
        window.focus(&self.clone_url.focus_handle(cx), cx);
        cx.notify();
    }

    /// The server added the folder it was asked for, which the shell opens.
    pub fn place_added(&mut self, server: &str, cx: &mut Context<Self>) {
        if self.adding_place.as_deref() != Some(server) {
            return;
        }
        self.clone_url.update(cx, |i, cx| i.set_text("", cx));
        self.folder.update(cx, |i, cx| i.set_text("", cx));
        self.adding_place = None;
        cx.notify();
    }

    fn server(&self, id: &str) -> Option<&ServerRow> {
        self.state.servers.iter().find(|s| s.id == id)
    }

    /// The server the add-folder form is for, when it can be asked now.
    fn adding_to(&self) -> Option<String> {
        let id = self.adding_place.as_ref()?;
        let server = self.server(id)?;
        (server.reach == Reach::Connected && !self.state.adding.contains(id)).then(|| id.clone())
    }

    fn clone_repo(&mut self, cx: &mut Context<Self>) {
        let url = self.clone_url.read(cx).text().trim().to_string();
        if let Some(server) = self.adding_to().filter(|_| !url.is_empty()) {
            cx.emit(ServersEvent::Clone { server, url });
        }
    }

    fn add_folder(&mut self, cx: &mut Context<Self>) {
        let path = self.folder.read(cx).text().trim().to_string();
        if let Some(server) = self.adding_to().filter(|_| !path.is_empty()) {
            cx.emit(ServersEvent::AddPlace { server, path });
        }
    }

    fn ask_cloud(&mut self, cx: &mut Context<Self>) {
        if self.state.cloud.asking() {
            return;
        }
        let reason = self.cloud_reason.read(cx).text().trim().to_string();
        cx.emit(ServersEvent::CloudAsk(reason));
    }

    /// The cloud environment whose page is shown, by its label.
    fn cloud_picked(&self) -> Option<String> {
        let Pick::Server(id) = &self.pick else {
            return None;
        };
        self.server(id)
            .filter(|s| s.cloud)
            .and_then(|s| s.label.clone())
    }

    /// Empties what was typed for another cloud environment than the one
    /// whose page is about to be shown. The port stays: it is likely the same.
    fn keep_cloud_draft(&mut self, cx: &mut Context<Self>) {
        let label = self.cloud_picked();
        let draft = &mut self.cloud_draft;
        if label.is_none() || draft.label == label {
            return;
        }
        draft.label = label;
        draft.confirm = None;
        draft.hosts.clear();
        draft.checkpoint.update(cx, |i, cx| i.set_text("", cx));
        draft.host.update(cx, |i, cx| i.set_text("", cx));
    }

    /// A checkpoint's name and a host leave their fields once the account
    /// has them, and stay when it refused.
    fn clear_done_drafts(&mut self, state: &ServersState, cx: &mut Context<Self>) {
        let Some(label) = self.cloud_draft.label.clone() else {
            return;
        };
        let done = |card| {
            let was = self.state.cloud.doing(&label, card)?;
            let over = state.cloud.doing(&label, card).is_none()
                && state.cloud.failed_on(&label, card).is_none();
            over.then_some(was)
        };
        if let Some(CloudDo::Save(_)) = done(CloudCard::Checkpoints) {
            self.cloud_draft
                .checkpoint
                .update(cx, |i, cx| i.set_text("", cx));
        }
        let host = host_typed(self.cloud_draft.host.read(cx).text());
        if let (Some(CloudDo::Hosts(Some(hosts))), Some(host)) = (done(CloudCard::Network), host)
            && hosts.contains(&host)
        {
            self.cloud_draft.host.update(cx, |i, cx| i.set_text("", cx));
        }
    }

    fn cloud_do(&mut self, what: CloudDo, cx: &mut Context<Self>) {
        self.cloud_draft.confirm = None;
        if let Some(label) = self.cloud_picked() {
            cx.emit(ServersEvent::CloudDo { label, what });
        }
        cx.notify();
    }

    fn open_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(port) = preview_port(self.cloud_draft.port.read(cx).text()) {
            self.cloud_do(CloudDo::Preview(port), cx);
        }
    }

    fn save_checkpoint(&mut self, cx: &mut Context<Self>) {
        let name = self
            .cloud_draft
            .checkpoint
            .read(cx)
            .text()
            .trim()
            .to_string();
        if !name.is_empty() {
            self.cloud_do(CloudDo::Save(name), cx);
        }
    }

    /// The hosts the environment whose page is shown is limited to.
    fn hosts_picked(&self) -> Option<Vec<String>> {
        let more = self.state.cloud.more.get(&self.cloud_picked()?)?;
        more.hosts.as_ref()?.hosts.clone()
    }

    fn add_host(&mut self, cx: &mut Context<Self>) {
        let Some(host) = host_typed(self.cloud_draft.host.read(cx).text()) else {
            return;
        };
        let Some(mut hosts) = self.hosts_picked() else {
            return;
        };
        if hosts.contains(&host) {
            self.cloud_draft.host.update(cx, |i, cx| i.set_text("", cx));
            return;
        }
        hosts.push(host);
        self.cloud_do(CloudDo::Hosts(Some(hosts)), cx);
    }

    fn pair(&mut self, cx: &mut Context<Self>) {
        let link = self.link.read(cx).text().trim().to_string();
        if !link.is_empty() && !self.state.pairing {
            cx.emit(ServersEvent::Pair {
                link,
                sign_ins: self.pair_sign_ins,
            });
        }
    }

    fn open_sheet(&mut self, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet = Some(sheet);
        self.menu = None;
        // Each pairing asks anew.
        self.pair_sign_ins = false;
        if sheet == Sheet::Link {
            window.focus(&self.link.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn close_sheet(&mut self, cx: &mut Context<Self>) {
        if self.state.pairing {
            cx.emit(ServersEvent::CancelPairing);
        }
        self.sheet = None;
        cx.notify();
    }

    fn signed_in(&self) -> bool {
        self.state.yours != YourServers::SignedOut
    }

    // ---- the list ------------------------------------------------------------

    /// A section's name over its rows.
    fn section(name: &str) -> gpui::Div {
        ui::overline(name)
            .px(ui::sp(12.))
            .pt(ui::sp(12.))
            .pb(ui::sp(4.))
    }

    /// The square an icon of a computer sits in.
    fn computer_icon(name: &str, size: f32) -> gpui::Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .child(icon(name, size * 0.45).text_color(theme::text_muted()))
    }

    /// What a row says at its end: a mark while something waits on the
    /// user, otherwise how many sessions are at work.
    fn row_mark(working: usize, needs: usize) -> Option<AnyElement> {
        if needs > 0 {
            return Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(4.))
                    .ty(Type::Label)
                    .text_color(theme::needs_you())
                    .child(icon("alert-circle", 13.).text_color(theme::needs_you()))
                    .child(needs.to_string())
                    .into_any_element(),
            );
        }
        (working > 0).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(ui::sp(4.))
                .ty(Type::Label)
                .text_color(theme::text_muted())
                .child(ui::spinner(12., theme::working()))
                .child(working.to_string())
                .into_any_element()
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn list_row(
        &self,
        id: (&'static str, usize),
        pick: Pick,
        icon_name: &str,
        name: &str,
        dot: Tone,
        line: String,
        mark: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.pick == pick;
        div()
            .id(id)
            .map(|d| ui::labelled(d, gpui::Role::Button, format!("{name}, {line}")))
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .mx(ui::sp(8.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(ui::RADIUS))
            .cursor_pointer()
            .map(ui::focusable)
            .when(selected, |d| d.bg(theme::fill_selected()))
            .when(!selected, |d| d.hover(|s| s.bg(theme::fill_hover())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick = pick.clone();
                this.menu = None;
                cx.notify();
            }))
            .child(Self::computer_icon(icon_name, 32.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .ty(Type::Body)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::content())
                            .child(crate::redact::text(name).into_owned()),
                    )
                    .child(
                        ui::status_dot(line, dot)
                            .ty(Type::Caption)
                            .min_w_0()
                            .truncate(),
                    ),
            )
            .children(mark)
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = crate::model::unix_now();
        let here: Vec<SessionRow> = self
            .this
            .envs
            .iter()
            .flat_map(|e| e.sessions.iter().cloned())
            .collect();
        let (working, needs) = counts(&here);
        let this_line = match activity(working, needs) {
            Some(a) => t!("computers-this-activity", activity = a).to_string(),
            None => t!("computers-this-computer").to_string(),
        };
        let this_row = self.list_row(
            ("computers-row-this", 0),
            Pick::This,
            "computer",
            &self.this.name,
            Tone::Success,
            this_line,
            Self::row_mark(working, needs),
            cx,
        );
        let servers: Vec<ServerRow> = ordered(&self.state.servers).into_iter().cloned().collect();
        let rows: Vec<AnyElement> = servers
            .iter()
            .enumerate()
            .map(|(ix, s)| {
                let (tone, _) = presence(&s.reach);
                let (working, needs) = if s.reach == Reach::Connected {
                    counts(&s.sessions)
                } else {
                    (0, 0)
                };
                self.list_row(
                    ("computers-row", ix),
                    Pick::Server(s.id.clone()),
                    "server",
                    &s.name,
                    tone,
                    row_line(s, now),
                    Self::row_mark(working, needs),
                    cx,
                )
            })
            .collect();
        let empty = servers.is_empty().then(|| {
            ui::text(
                Type::Caption,
                theme::text_faint(),
                if self.signed_in() {
                    t!("computers-servers-empty-signed-in")
                } else {
                    t!("computers-servers-empty-signed-out")
                },
            )
            .px(ui::sp(16.))
            .py(ui::sp(4.))
        });
        let account = self.render_account_note(cx);
        let spread = self.state.balance.spread;
        let foot = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(12.))
            .px(ui::sp(16.))
            .py(ui::sp(12.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(ui::text(Type::Label, theme::text(), t!("computers-spread")))
                    .child(ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        t!("computers-spread-note"),
                    )),
            )
            .child(
                div()
                    .id("computers-spread")
                    .role(gpui::Role::Switch)
                    .aria_label(t!("computers-spread"))
                    .aria_toggled(ui::toggled(spread))
                    .cursor_pointer()
                    .map(ui::focusable)
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(ServersEvent::Spread(!spread))),
                    )
                    .child(ui::switch(spread)),
            );
        div()
            .flex()
            .flex_col()
            .flex_shrink(1.)
            .w(px(LIST_W))
            .min_w(px(LIST_MIN_W))
            .h_full()
            .border_r_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .id("computers-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(ui::sp(2.))
                    .pb(ui::sp(12.))
                    .overflow_y_scroll()
                    .child(Self::section(&t!("computers-this-computer")))
                    .child(this_row)
                    .child(Self::section(&t!("computers-section-servers")))
                    .children(rows)
                    .children(empty)
                    .children(account)
                    .children(self.render_cloud(cx)),
            )
            .child(foot)
            .into_any_element()
    }

    /// Under the servers: how the account stands, when that keeps some of
    /// them from showing.
    fn render_account_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = |text: String| {
            ui::text(Type::Caption, theme::text_faint(), text)
                .px(ui::sp(16.))
                .py(ui::sp(4.))
                .into_any_element()
        };
        match &self.state.yours {
            YourServers::SignedOut => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(8.))
                    .mx(ui::sp(8.))
                    .mt(ui::sp(8.))
                    .p(ui::sp(12.))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("computers-signed-out-note"),
                    ))
                    .child(
                        ui::button_with(
                            "computers-sign-in",
                            Some("user"),
                            t!("computers-sign-in"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ServersEvent::SignIn))),
                    )
                    .into_any_element(),
            ),
            YourServers::Failed(why) => Some(note(
                t!("computers-servers-failed", why = crate::redact::text(why)).to_string(),
            )),
            YourServers::Loading | YourServers::Listed(_) => None,
        }
    }

    /// Under the servers: the account's cloud environments and their hours,
    /// or the request for access to them.
    fn render_cloud(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = &self.state.cloud;
        let (asking, making) = (row.asking(), row.making());
        let text = |t: String, color| ui::text(Type::Caption, color, t);
        let buttons = || div().flex().flex_wrap().gap(ui::sp(6.));
        let body: Vec<AnyElement> = match &row.state {
            CloudState::Hidden => return None,
            CloudState::Ask(access) => {
                let now = crate::model::unix_now();
                let mut body =
                    vec![text(access_line(access, now), theme::text_subtle()).into_any_element()];
                if !access.github {
                    body.push(
                        text(
                            t!("computers-cloud-github-needed").to_string(),
                            theme::text_subtle(),
                        )
                        .into_any_element(),
                    );
                    body.push(
                        buttons()
                            .child(
                                ui::button_with(
                                    "computers-cloud-link-github",
                                    Some("github"),
                                    t!("computers-cloud-link-github"),
                                    ButtonKind::Outline,
                                    true,
                                )
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(ServersEvent::LinkGitHub)),
                                ),
                            )
                            .into_any_element(),
                    );
                } else if can_ask(access, now) {
                    body.push(
                        ui::field()
                            .child(self.cloud_reason.clone())
                            .into_any_element(),
                    );
                    body.push(
                        text(
                            t!("computers-cloud-terms-note").to_string(),
                            theme::text_subtle(),
                        )
                        .into_any_element(),
                    );
                    body.push(
                        buttons()
                            .child(
                                ui::button_with(
                                    "computers-cloud-terms",
                                    Some("link-square02"),
                                    t!("computers-cloud-terms"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .on_click(|_, _, cx| cx.open_url(crate::cloud::CLOUD_TERMS_URL)),
                            )
                            .child(
                                ui::button_with(
                                    "computers-cloud-privacy",
                                    Some("link-square02"),
                                    t!("computers-cloud-privacy"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .on_click(|_, _, cx| cx.open_url(crate::cloud::CLOUD_PRIVACY_URL)),
                            )
                            .into_any_element(),
                    );
                    body.push(
                        buttons()
                            .child(
                                ui::button(
                                    "computers-cloud-ask",
                                    if asking {
                                        t!("computers-cloud-asking")
                                    } else {
                                        t!("computers-cloud-ask")
                                    },
                                    ButtonKind::Outline,
                                    !asking,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.ask_cloud(cx))),
                            )
                            .into_any_element(),
                    );
                }
                body
            }
            CloudState::Ready { machines, usage } => {
                let mut body: Vec<AnyElement> = machines
                    .iter()
                    .enumerate()
                    .map(|(i, m)| self.cloud_card(m, usage.as_ref(), i > 0, cx))
                    .collect();
                // Asked for, and not in the list yet.
                let waiting = row.setups.iter().filter(|s| {
                    !s.over
                        && s.label
                            .as_deref()
                            .is_none_or(|l| !machines.iter().any(|m| m.label == l))
                });
                for (i, setup) in waiting.enumerate() {
                    body.push(self.new_cloud_card(setup, !machines.is_empty() || i > 0, cx));
                }
                if can_make(machines, usage.as_ref()) {
                    let line = make_line(machines, usage.as_ref());
                    body.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(ui::sp(8.))
                            .when(!machines.is_empty(), |d| {
                                d.pt(ui::sp(12.))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                            })
                            .child(text(line, theme::text_subtle()))
                            .child(
                                buttons().child(
                                    ui::button(
                                        "computers-cloud-make",
                                        if making {
                                            t!("computers-cloud-making")
                                        } else {
                                            t!("computers-cloud-new")
                                        },
                                        ButtonKind::Outline,
                                        !making,
                                    )
                                    .on_click(
                                        cx.listener(|_, _, _, cx| cx.emit(ServersEvent::CloudMake)),
                                    ),
                                ),
                            )
                            .into_any_element(),
                    );
                }
                // The hours are the account's, shared by every environment.
                body.extend(
                    usage
                        .as_ref()
                        .map(|u| text(usage_line(u), theme::text_faint()).into_any_element()),
                );
                body
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .child(Self::section(&t!("computers-section-cloud")))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(8.))
                        .mx(ui::sp(8.))
                        .p(ui::sp(12.))
                        .rounded(ui::rad(ui::RADIUS))
                        .border_1()
                        .border_color(theme::border())
                        .children(body)
                        .when_some(row.error.clone(), |d, e| {
                            d.child(text(
                                crate::redact::text(&e).into_owned(),
                                theme::attention().into(),
                            ))
                        }),
                )
                .into_any_element(),
        )
    }

    /// One cloud environment in the Cloud section: its name, why it stopped,
    /// its buttons and its run limit. Each card has an id of its own, so the
    /// buttons of several environments do not share one.
    fn cloud_card(
        &self,
        m: &crate::cloud::CloudMachine,
        usage: Option<&crate::cloud::CloudUsage>,
        rule: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Only this card waits on a call on it; the others stay usable.
        let busy = self.state.cloud.busy_on(&m.label);
        let doing = self.state.cloud.acting_on(&m.label);
        let setup = self
            .state
            .cloud
            .setups
            .iter()
            .find(|s| !s.over && s.label.as_deref() == Some(m.label.as_str()));
        let steps = setup.map(|s| self.setup_steps_view(s, cx));
        // Set up in this session: its closing line, and the sign-in stays.
        let finished = self
            .state
            .cloud
            .setups
            .iter()
            .find(|s| s.over && s.label.as_deref() == Some(m.label.as_str()))
            .map(|s| self.sign_in_view(s, cx));
        let text = |t: String, color| ui::text(Type::Caption, color, t);
        let label = m.label.clone();
        let confirming = self.confirm_cloud_remove.as_deref() == Some(m.label.as_str());
        let act = |id: &'static str, act: crate::cloud::CloudAct| {
            let label = label.clone();
            let name = cloud_act_label(act, doing);
            ui::button(id, name, ButtonKind::Outline, !busy).on_click(cx.listener(
                move |_, _, _, cx| {
                    cx.emit(ServersEvent::Cloud {
                        label: label.clone(),
                        act,
                    })
                },
            ))
        };
        let remove = if confirming {
            let label = label.clone();
            div()
                .flex()
                .gap(ui::sp(6.))
                .child(
                    ui::button(
                        "computers-cloud-keep",
                        t!("computers-keep"),
                        ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_cloud_remove = None;
                        cx.notify();
                    })),
                )
                .child(
                    ui::button(
                        "computers-cloud-remove-yes",
                        t!("computers-remove"),
                        ButtonKind::Danger,
                        !busy,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_cloud_remove = None;
                        cx.emit(ServersEvent::Cloud {
                            label: label.clone(),
                            act: crate::cloud::CloudAct::Remove,
                        });
                    })),
                )
                .into_any_element()
        } else {
            let label = label.clone();
            ui::button(
                "computers-cloud-remove",
                cloud_act_label(crate::cloud::CloudAct::Remove, doing),
                ButtonKind::Ghost,
                !busy,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.confirm_cloud_remove = Some(label.clone());
                cx.notify();
            }))
            .into_any_element()
        };
        div()
            .id(SharedString::from(format!("computers-cloud-{}", m.label)))
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .when(rule, |d| {
                d.pt(ui::sp(12.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
            })
            .child(
                div()
                    .truncate()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::content())
                    .child(crate::redact::text(&m.name).into_owned()),
            )
            .map(|d| match steps {
                Some(steps) => d.child(steps),
                None => d
                    .child(text(machine_line(m, usage), theme::text_subtle()))
                    .when_some(disk_line(m), |d, line| {
                        d.child(text(line, theme::text_subtle()))
                    })
                    .children(finished),
            })
            .when(confirming, |d| {
                d.child(text(
                    t!("computers-cloud-remove-note").to_string(),
                    theme::text_subtle(),
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(ui::sp(6.))
                    .when(
                        m.running || doing == Some(crate::cloud::CloudAct::Sleep),
                        |d| d.child(act("computers-cloud-sleep", crate::cloud::CloudAct::Sleep)),
                    )
                    .when(
                        setup.is_none()
                            && (can_wake(m) || doing == Some(crate::cloud::CloudAct::Wake)),
                        |d| d.child(act("computers-cloud-wake", crate::cloud::CloudAct::Wake)),
                    )
                    .child(remove),
            )
            // A service from before sizes, or run limits, offers no choice.
            .when_some(m.size, |d, current| {
                d.child(Self::size_choice(m, current, cx))
            })
            .when_some(m.run_limit_minutes, |d, current| {
                d.child(Self::run_limit_choice(m, current, usage, cx))
            })
            .into_any_element()
    }

    /// Asks for a draw in a second while a setup step runs, and only then:
    /// nothing redraws while idle.
    fn keep_clock(&mut self, cx: &mut Context<Self>) {
        if !setup_running(&self.state) {
            self._clock = None;
            return;
        }
        if self._clock.is_some() {
            return;
        }
        self._clock = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETUP_CLOCK).await;
            let _ = this.update(cx, |this, cx| {
                this._clock = None;
                cx.notify();
            });
        }));
    }

    /// A card for an environment asked for and not in the list yet: its
    /// setup under a name of its own.
    fn new_cloud_card(&self, setup: &Setup, rule: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("computers-cloud-new-setup")
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .when(rule, |d| {
                d.pt(ui::sp(12.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
            })
            .child(
                div()
                    .truncate()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::content())
                    .child(t!("computers-cloud-new-title")),
            )
            .child(self.setup_steps_view(setup, cx))
            .into_any_element()
    }

    /// The steps of a setup: a mark and a name each, a spinner and the time
    /// on the one that runs, and why a failed one failed, with what to do.
    fn setup_steps_view(&self, setup: &Setup, cx: &mut Context<Self>) -> AnyElement {
        let seen = setup_seen(&self.state, setup);
        let steps = setup_steps(setup, seen);
        let mut lines = setup_lines(setup, &steps, Instant::now());
        let keys = setup
            .label
            .as_ref()
            .and_then(|l| self.state.cloud.keys.get(l));
        if let Some(line) = keychain_line(&steps, keys) {
            lines.insert(3, line);
        }
        let github = github_line(setup, &steps, seen.github);
        let ask_github = github
            .as_ref()
            .is_some_and(|l| l.state == StepState::Asking);
        if let Some(line) = github {
            // Before the sign-in, the last one.
            lines.insert(lines.len() - 1, line);
        }
        let caption = |t: String, color| ui::text(Type::Caption, color, t);
        let rows = lines.into_iter().map(|line| {
            let (mark, color): (AnyElement, gpui::Hsla) = match &line.state {
                StepState::Done => (
                    icon("tick02", 12.)
                        .text_color(theme::success())
                        .into_any_element(),
                    theme::text_muted(),
                ),
                StepState::Running => (
                    ui::spinner(12., theme::working()).into_any_element(),
                    theme::text(),
                ),
                StepState::Waiting => (
                    icon("circle", 12.)
                        .text_color(theme::text_faint())
                        .into_any_element(),
                    theme::text_faint(),
                ),
                StepState::Asking => (
                    icon("circle-dot", 12.)
                        .text_color(theme::text())
                        .into_any_element(),
                    theme::text(),
                ),
                StepState::Failed(_) => (
                    icon("alert-circle", 12.)
                        .text_color(theme::error())
                        .into_any_element(),
                    theme::text(),
                ),
            };
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .child(div().flex().flex_none().child(mark))
                        .child(caption(line.step.name().to_string(), color))
                        .when_some(line.elapsed, |d, e| {
                            d.child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .child(caption(step_clock(e), theme::text_faint())),
                            )
                        }),
                )
                .when_some(
                    match &line.state {
                        StepState::Failed(why) => Some(crate::redact::text(why).into_owned()),
                        _ if line.slow => Some(t!("computers-cloud-slow").to_string()),
                        _ => line.note,
                    },
                    |d, why| {
                        d.child(
                            div()
                                .pl(ui::sp(16.))
                                .child(caption(why, theme::text_subtle())),
                        )
                    },
                )
        });
        let mut rows: Vec<AnyElement> = rows.map(|r| r.into_any_element()).collect();
        if ask_github {
            // Under its own step, over the sign-in that waits for it.
            let ask = motion::enter(
                self.github_view(setup, cx).pl(ui::sp(16.)),
                "computers-cloud-github-in",
                motion::From::Above,
                4.,
                motion::BASE,
            );
            rows.insert(rows.len() - 1, ask.into_any_element());
        }
        let action = setup_action(setup, seen, &steps).map(|action| {
            let (name, busy) = match action {
                SetupAction::MakeAgain if self.state.cloud.making() => {
                    (t!("computers-cloud-making"), true)
                }
                SetupAction::Wake if seen.waking => (t!("computers-cloud-waking"), true),
                SetupAction::MakeAgain | SetupAction::Wake => {
                    (t!("computers-cloud-try-again"), false)
                }
                SetupAction::Reconnect => (t!("computers-cloud-reconnect"), false),
            };
            let label = setup.label.clone();
            ui::button(
                "computers-cloud-setup-again",
                name,
                ButtonKind::Outline,
                !busy,
            )
            .on_click(cx.listener(move |_, _, _, cx| match (action, &label) {
                (SetupAction::MakeAgain, _) => cx.emit(ServersEvent::CloudMake),
                (SetupAction::Wake, Some(label)) => cx.emit(ServersEvent::Cloud {
                    label: label.clone(),
                    act: crate::cloud::CloudAct::Wake,
                }),
                (SetupAction::Reconnect, _) => cx.emit(ServersEvent::CloudReconnect),
                (SetupAction::Wake, None) => {}
            }))
        });
        let asking = steps[3] == StepState::Asking;
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .children(rows)
            .when_some(action, |d, b| d.child(div().flex().child(b)))
            .when(asking, |d| {
                d.child(motion::enter(
                    div().child(self.sign_in_view(setup, cx)),
                    "computers-cloud-sign-in-in",
                    motion::From::Above,
                    4.,
                    motion::BASE,
                ))
            })
            .into_any_element()
    }

    /// Connecting GitHub: a button that opens its page in the browser, and
    /// Skip. The step is done by itself once the app is installed there.
    fn github_view(&self, setup: &Setup, cx: &mut Context<Self>) -> gpui::Div {
        let column = div().flex().flex_col().gap(ui::sp(6.));
        let Some(label) = setup.label.clone() else {
            return column;
        };
        let opened = setup.github_opened.is_some();
        let opening = self.state.cloud.calls.contains(&CloudCall::GitHub);
        let (line, name) = if opened {
            (
                t!("computers-cloud-github-waiting"),
                t!("computers-cloud-github-again"),
            )
        } else {
            (
                t!("computers-cloud-github-ask"),
                t!("computers-cloud-step-github"),
            )
        };
        let name = if opening {
            t!("computers-cloud-github-opening")
        } else {
            name
        };
        let skip = label.clone();
        column
            .child(ui::text(Type::Caption, theme::text_subtle(), line))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(ui::sp(6.))
                    .child(
                        ui::button(
                            "computers-cloud-github-connect",
                            name,
                            ButtonKind::Outline,
                            !opening,
                        )
                        // action: none, it acts on the setup of this card.
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ServersEvent::CloudConnectGitHub {
                                label: label.clone(),
                            })
                        })),
                    )
                    .child(
                        ui::button(
                            "computers-cloud-github-skip",
                            t!("computers-cloud-sign-in-skip"),
                            ButtonKind::Ghost,
                            true,
                        )
                        // action: none, it acts on the setup of this card.
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ServersEvent::CloudSkipGitHub {
                                label: skip.clone(),
                            })
                        })),
                    ),
            )
    }

    /// The sign-in: a button per agent, which opens a terminal there with its
    /// sign-in line, and Skip while the step asks. After setup, the line
    /// that ends it, and the buttons again.
    fn sign_in_view(&self, setup: &Setup, cx: &mut Context<Self>) -> AnyElement {
        let seen = setup_seen(&self.state, setup);
        let steps = setup_steps(setup, seen);
        let caption = |t: String| ui::text(Type::Caption, theme::text_subtle(), t);
        let Some(label) = setup.label.clone() else {
            return div().into_any_element();
        };
        let offer = sign_in_offer(&steps, seen);
        let asking = steps[3] == StepState::Asking;
        let left = match &offer {
            Some(SignInOffer::Agents(left)) => left.as_slice(),
            _ => &[],
        };
        let buttons = (!left.is_empty()).then(|| {
            left.iter().map(|&agent| {
                let label = label.clone();
                let id = match agent {
                    SignInAgent::Claude => "computers-cloud-sign-in-claude",
                    SignInAgent::Codex => "computers-cloud-sign-in-codex",
                };
                let name = t!("computers-cloud-sign-in", agent = agent.name());
                ui::button(id, name, ButtonKind::Outline, true)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ServersEvent::CloudSignIn {
                            label: label.clone(),
                            agent,
                        })
                    }))
                    .into_any_element()
            })
        });
        let key =
            (buttons.is_some() && seen.machine.is_some_and(|m| m.keychain.is_some())).then(|| {
                ui::button(
                    "computers-cloud-use-key",
                    t!("computers-cloud-use-key"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, it opens a page of Settings.
                .on_click(
                    cx.listener(|_, _, _, cx| cx.emit(ServersEvent::OpenKeychain { add: true })),
                )
            });
        let skip = asking.then(|| {
            let label = label.clone();
            ui::button(
                "computers-cloud-sign-in-skip",
                t!("computers-cloud-sign-in-skip"),
                ButtonKind::Ghost,
                true,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ServersEvent::CloudSkipSignIn {
                    label: label.clone(),
                })
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .when(asking, |d| {
                d.child(caption(t!("computers-cloud-sign-in-ask").to_string()))
            })
            .when_some(sign_in_closing_line(setup, seen), |d, line| {
                d.child(caption(line))
            })
            .when(offer == Some(SignInOffer::NoFolder), |d| {
                d.child(caption(t!("computers-cloud-sign-in-no-folder").to_string()))
            })
            .when(buttons.is_some() || skip.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(ui::sp(6.))
                        .children(buttons.into_iter().flatten())
                        .children(key)
                        .children(skip),
                )
            })
            .into_any_element()
    }

    // ---- the detail ------------------------------------------------------------

    fn header(
        &self,
        icon_name: &str,
        name: &str,
        status: (Tone, SharedString),
        line: String,
        actions: Option<AnyElement>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(ui::sp(16.))
            .child(Self::computer_icon(icon_name, 44.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(200.))
                    .gap(ui::sp(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .min_w_0()
                            .child(
                                ui::text(
                                    Type::Title,
                                    theme::content(),
                                    crate::redact::text(name).into_owned(),
                                )
                                .truncate(),
                            )
                            .child(ui::status_dot(status.1, status.0)),
                    )
                    .child(ui::text(Type::Body, theme::text_subtle(), line)),
            )
            .children(actions)
    }

    /// Working now, Environments, Agents.
    fn stats(sessions: &[SessionRow], envs: &[EnvRow], agents: &[AgentRow]) -> AnyElement {
        let (working, needs) = counts(sessions);
        let cell = |el: gpui::Div, first: bool| {
            div()
                .flex_1()
                .min_w(px(150.))
                .px(ui::sp(16.))
                .py(ui::sp(12.))
                .when(!first, |d| {
                    d.border_l_1().border_color(theme::border_subtle())
                })
                .child(el)
        };
        let names: Vec<&str> = agents.iter().map(|a| a.name.as_str()).collect();
        div()
            .flex()
            .flex_wrap()
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border_subtle())
            .child(cell(
                ui::stat(
                    &t!("computers-stat-working"),
                    working.to_string(),
                    if needs > 0 {
                        t!("computers-activity-needs", needs = needs)
                    } else {
                        t!("computers-stat-nothing-waits")
                    },
                ),
                true,
            ))
            .child(cell(
                ui::stat(
                    &t!("computers-environments"),
                    envs.len().to_string(),
                    t!("computers-stat-projects", count = projects_of(envs)),
                ),
                false,
            ))
            .child(cell(
                ui::stat(
                    &t!("computers-stat-agents"),
                    agents.len().to_string(),
                    if names.is_empty() {
                        t!("computers-stat-no-agents")
                    } else {
                        names.join(", ").into()
                    },
                ),
                false,
            ))
            .into_any_element()
    }

    fn render_envs(
        &self,
        server: Option<&str>,
        envs: &[EnvRow],
        note: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body: Vec<AnyElement> = Vec::new();
        for (ei, env) in envs.iter().enumerate() {
            body.push(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(ui::MENU_ROW_H))
                    .px(ui::sp(12.))
                    .child(icon("git-branch", 13.).text_color(theme::text_faint()))
                    .child(
                        ui::text(Type::Body, theme::text(), env.project.clone())
                            .font_weight(FontWeight::MEDIUM)
                            .flex_none(),
                    )
                    .child(
                        ui::text(Type::Mono, theme::text_subtle(), env.branch.clone())
                            .min_w_0()
                            .truncate(),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::text(
                            Type::Mono,
                            theme::text_faint(),
                            crate::redact::text(&env.path).into_owned(),
                        )
                        .min_w_0()
                        .truncate(),
                    )
                    .into_any_element(),
            );
            for (si, s) in env.sessions.iter().enumerate() {
                let (tone, word) = session_word(s.status);
                let open = match (&env.here, server) {
                    (Some(path), _) => ServersEvent::OpenHere {
                        env: path.clone(),
                        session: s.id.clone(),
                    },
                    (None, Some(server)) => ServersEvent::Open {
                        server: server.to_string(),
                        session: s.id.clone(),
                    },
                    (None, None) => continue,
                };
                let open = std::rc::Rc::new(open);
                let meta = [
                    s.agent.as_str(),
                    &short_age(s.updated, crate::model::unix_now()),
                ]
                .iter()
                .filter(|p| !p.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · ");
                body.push(
                    div()
                        .id(("computers-session", ei * 1000 + si))
                        .map(|d| {
                            ui::labelled(
                                d,
                                gpui::Role::Button,
                                t!("computers-open-session", title = &s.title),
                            )
                        })
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .h(px(ui::MENU_ROW_H))
                        .pl(ui::sp(32.))
                        .pr(ui::sp(12.))
                        .cursor_pointer()
                        .map(ui::focusable)
                        .hover(|d| d.bg(theme::fill_hover()))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(match &*open {
                                ServersEvent::OpenHere { env, session } => ServersEvent::OpenHere {
                                    env: env.clone(),
                                    session: session.clone(),
                                },
                                ServersEvent::Open { server, session } => ServersEvent::Open {
                                    server: server.clone(),
                                    session: session.clone(),
                                },
                                _ => return,
                            })
                        }))
                        .child(
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(tone.color()),
                        )
                        .child(
                            ui::text(Type::Body, theme::text(), s.title.clone())
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(ui::text(Type::Caption, theme::text_faint(), meta).flex_none())
                        .child(
                            ui::text(
                                Type::Caption,
                                if tone == Tone::Neutral || tone == Tone::Info {
                                    theme::text_subtle()
                                } else {
                                    tone.color()
                                },
                                word,
                            )
                            .flex_none(),
                        )
                        .into_any_element(),
                );
            }
            if env.sessions.is_empty() {
                body.push(
                    ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        t!("computers-env-no-sessions"),
                    )
                    .pl(ui::sp(32.))
                    .pb(ui::sp(6.))
                    .into_any_element(),
                );
            } else if env.more > 0 {
                body.push(
                    ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        t!("computers-env-more", count = env.more),
                    )
                    .pl(ui::sp(32.))
                    .pb(ui::sp(6.))
                    .into_any_element(),
                );
            }
        }
        if envs.is_empty() {
            body.push(
                ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    if server.is_some() {
                        t!("computers-envs-empty-server")
                    } else {
                        t!("computers-envs-empty")
                    },
                )
                .p(ui::sp(12.))
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(ui::sp(8.))
                    .child(ui::heading(t!("computers-environments")))
                    .child(ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        format!("{} · {note}", envs.len()),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .py(ui::sp(6.))
                    .rounded(ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .overflow_hidden()
                    .children(body),
            )
            .into_any_element()
    }

    /// The cards of a cloud environment's page: its secrets, a preview of a web
    /// server there, its checkpoints and the hosts it may reach. A card the service
    /// has nothing for is left out.
    fn cloud_cards(&self, server: &ServerRow, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cloud = &self.state.cloud;
        let CloudState::Ready { machines, .. } = &cloud.state else {
            return Vec::new();
        };
        let Some(m) = machines
            .iter()
            .find(|m| server.cloud && Some(&m.label) == server.label.as_ref())
        else {
            return Vec::new();
        };
        let mut cards = Vec::new();
        if let Some(keys) = cloud.keys.get(&m.label) {
            cards.push(self.keychain_card(m, keys, cx));
        }
        let Some(more) = cloud.more.get(&m.label) else {
            return cards;
        };
        // The service learned previews before checkpoints, and does not say
        // by itself that it has them.
        if let Some(list) = &more.checkpoints {
            cards.push(self.preview_card(m, cx));
            cards.push(self.checkpoints_card(m, list, cx));
        }
        if let Some(hosts) = &more.hosts {
            cards.push(self.network_card(m, hosts.hosts.as_deref(), cx));
        }
        cards
    }

    /// A card's body: its parts, and why the last thing it asked for failed.
    fn cloud_card_body(&self, label: &str, card: CloudCard, parts: Vec<AnyElement>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .py(ui::sp(8.))
            .children(parts)
            .children(self.state.cloud.failed_on(label, card).map(|why| {
                ui::text(
                    Type::Caption,
                    theme::error().into(),
                    crate::redact::text(why).into_owned(),
                )
            }))
    }

    fn preview_card(&self, m: &crate::cloud::CloudMachine, cx: &mut Context<Self>) -> AnyElement {
        let cloud = &self.state.cloud;
        let note =
            |t: SharedString| ui::text(Type::Caption, theme::text_subtle(), t).into_any_element();
        let parts = if m.running {
            let opening = cloud.doing(&m.label, CloudCard::Preview).is_some();
            let ready = !opening && preview_port(self.cloud_draft.port.read(cx).text()).is_some();
            vec![
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        ui::field()
                            .flex_1()
                            .child(ui::text(
                                Type::Body,
                                theme::text_subtle(),
                                t!("computers-cloud-preview-port"),
                            ))
                            .child(self.cloud_draft.port.clone()),
                    )
                    .child(
                        ui::button(
                            "computers-cloud-preview-open",
                            if opening {
                                t!("computers-cloud-preview-opening")
                            } else {
                                t!("computers-cloud-preview-open")
                            },
                            ButtonKind::Outline,
                            ready,
                        )
                        // action: none, it acts on the environment of this page.
                        .on_click(cx.listener(|this, _, _, cx| this.open_preview(cx))),
                    )
                    .into_any_element(),
                note(t!("computers-cloud-preview-note")),
            ]
        } else {
            let mut parts = vec![note(t!("computers-cloud-preview-asleep"))];
            let doing = cloud.acting_on(&m.label);
            if can_wake(m) {
                let label = m.label.clone();
                parts.push(
                    div()
                        .flex()
                        .child(
                            ui::button(
                                "computers-cloud-preview-wake",
                                cloud_act_label(crate::cloud::CloudAct::Wake, doing),
                                ButtonKind::Outline,
                                !cloud.busy_on(&m.label),
                            )
                            // action: none, it acts on the environment of this page.
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.emit(ServersEvent::Cloud {
                                        label: label.clone(),
                                        act: crate::cloud::CloudAct::Wake,
                                    })
                                },
                            )),
                        )
                        .into_any_element(),
                );
            }
            parts
        };
        Self::side_card(
            &t!("computers-cloud-preview-title"),
            self.cloud_card_body(&m.label, CloudCard::Preview, parts),
        )
    }

    fn checkpoints_card(
        &self,
        m: &crate::cloud::CloudMachine,
        list: &crate::cloud::CloudCheckpoints,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cloud = &self.state.cloud;
        let busy = cloud.busy_on(&m.label);
        let now = crate::model::unix_now();
        let caption = |t: SharedString| ui::text(Type::Caption, theme::text_subtle(), t);
        let mut parts: Vec<AnyElement> = list
            .checkpoints
            .iter()
            .enumerate()
            .map(|(i, c)| {
                self.checkpoint_row(m, c, i, now, cx)
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .into_any_element()
            })
            .collect();
        if parts.is_empty() {
            parts.push(caption(t!("computers-cloud-checkpoints-none")).into_any_element());
        }
        let count = kept(list);
        if count >= list.max as usize {
            parts.push(caption(t!("computers-cloud-checkpoints-full")).into_any_element());
        } else {
            let ready = !busy
                && !self
                    .cloud_draft
                    .checkpoint
                    .read(cx)
                    .text()
                    .trim()
                    .is_empty();
            let saving = matches!(
                cloud.doing(&m.label, CloudCard::Checkpoints),
                Some(CloudDo::Save(_))
            );
            parts.push(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        ui::field()
                            .flex_1()
                            .child(self.cloud_draft.checkpoint.clone()),
                    )
                    .child(
                        ui::button(
                            "computers-cloud-checkpoint-save",
                            if saving {
                                t!("computers-cloud-checkpoint-saving")
                            } else {
                                t!("computers-cloud-checkpoint-save")
                            },
                            ButtonKind::Outline,
                            ready,
                        )
                        // action: none, it acts on the environment of this page.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if ready {
                                this.save_checkpoint(cx);
                            }
                        })),
                    )
                    .into_any_element(),
            );
        }
        parts.push(
            caption(t!(
                "computers-cloud-checkpoints-count",
                made = count,
                max = list.max
            ))
            .into_any_element(),
        );
        Self::side_card(
            &t!("computers-cloud-checkpoints-title"),
            self.cloud_card_body(&m.label, CloudCard::Checkpoints, parts),
        )
    }

    /// One checkpoint: its name, its age and size, and what can be done with
    /// it. Restore and Remove ask first, in the same place.
    fn checkpoint_row(
        &self,
        m: &crate::cloud::CloudMachine,
        c: &crate::cloud::CloudCheckpoint,
        at: usize,
        now: u64,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cloud = &self.state.cloud;
        let busy = cloud.busy_on(&m.label);
        let restore = CloudDo::Restore(c.id.clone());
        let remove = CloudDo::RemoveCheckpoint(c.id.clone());
        let doing = cloud.doing(&m.label, CloudCard::Checkpoints);
        let name = match &c.name {
            Some(name) => crate::redact::text(name).into_owned(),
            None => t!("computers-cloud-checkpoint-before").to_string(),
        };
        let asking = self
            .cloud_draft
            .confirm
            .as_ref()
            .filter(|w| **w == restore || **w == remove)
            .cloned();
        let press = |what: CloudDo| {
            cx.listener(move |this, _, _, cx| {
                if !busy {
                    this.cloud_draft.confirm = Some(what.clone());
                    cx.notify();
                }
            })
        };
        let caption = |t: SharedString| ui::text(Type::Caption, theme::text_subtle(), t);
        let column = div().flex().flex_col().gap(ui::sp(4.)).pb(ui::sp(8.));
        if let Some(what) = asking {
            let restoring = what == restore;
            let (title, note, yes) = if restoring {
                let computer = crate::redact::text(&m.name).into_owned();
                (
                    match &c.name {
                        Some(_) => t!("computers-cloud-restore-ask", name = &name),
                        None => t!("computers-cloud-restore-ask-before"),
                    },
                    if m.running {
                        t!("computers-cloud-restore-note-awake", computer = computer)
                    } else {
                        t!("computers-cloud-restore-note-asleep", computer = computer)
                    },
                    t!("computers-cloud-checkpoint-restore"),
                )
            } else {
                (
                    t!("computers-remove-ask", name = &name),
                    t!("computers-cloud-checkpoint-remove-note"),
                    t!("computers-remove"),
                )
            };
            return column
                .child(ui::text(Type::Label, theme::text(), title))
                .child(caption(note))
                .when(restoring, |d| {
                    d.child(caption(t!("computers-cloud-restore-loses")))
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(ui::sp(6.))
                        .pt(ui::sp(4.))
                        .child(
                            ui::button(
                                ("computers-cloud-checkpoint-keep", at),
                                t!("computers-keep"),
                                ButtonKind::Ghost,
                                true,
                            )
                            // action: none, it closes this row's question.
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cloud_draft.confirm = None;
                                cx.notify();
                            })),
                        )
                        .child(
                            ui::button(
                                ("computers-cloud-checkpoint-yes", at),
                                yes,
                                if restoring {
                                    ButtonKind::Primary
                                } else {
                                    ButtonKind::Danger
                                },
                                !busy,
                            )
                            // action: none, it acts on one row of this page.
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !busy {
                                        this.cloud_do(what.clone(), cx);
                                    }
                                },
                            )),
                        ),
                );
        }
        let age = ago(c.at / 1000, now);
        let about = match c.name {
            Some(_) => format!("{age} · {}", crate::ci::size_label(c.size)),
            None => format!("{age} · {}", t!("computers-cloud-checkpoint-before-note")),
        };
        let making = cloud.making();
        let (label, id) = (m.label.clone(), c.id.clone());
        column
            .child(ui::text(Type::Label, theme::text(), name.clone()).truncate())
            .child(caption(about.into()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .pt(ui::sp(2.))
                    .child(
                        ui::button(
                            ("computers-cloud-checkpoint-restore", at),
                            if doing == Some(&restore) {
                                t!("computers-cloud-checkpoint-restoring")
                            } else {
                                t!("computers-cloud-checkpoint-restore")
                            },
                            ButtonKind::Outline,
                            !busy,
                        )
                        // action: none, it acts on one row of this page.
                        .on_click(press(restore)),
                    )
                    // It copies nothing from the environment, so it does not
                    // wait on it.
                    .child(
                        ui::button(
                            ("computers-cloud-checkpoint-fork", at),
                            t!("computers-cloud-checkpoint-fork"),
                            ButtonKind::Ghost,
                            !making,
                        )
                        // action: none, it acts on one row of this page.
                        .on_click(cx.listener(move |_, _, _, cx| {
                            if !making {
                                cx.emit(ServersEvent::CloudFork {
                                    label: label.clone(),
                                    checkpoint: id.clone(),
                                });
                            }
                        })),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::icon_button(
                            ("computers-cloud-checkpoint-remove", at),
                            "delete02",
                            14.,
                            t!("computers-cloud-checkpoint-remove", name = &name),
                        )
                        // action: none, it acts on one row of this page.
                        .on_click(press(remove)),
                    ),
            )
    }

    fn network_card(
        &self,
        m: &crate::cloud::CloudMachine,
        hosts: Option<&[String]>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.state.cloud.busy_on(&m.label);
        let on = hosts.is_some();
        let was = hosts.map(<[String]>::to_vec);
        let caption =
            |t: SharedString| ui::text(Type::Caption, theme::text_subtle(), t).into_any_element();
        let mut parts = vec![
            ui::switch_row(
                "computers-cloud-only-hosts",
                &t!("computers-cloud-only-hosts"),
                on,
            )
            .px_0()
            // action: none, it acts on the environment of this page.
            .on_click(cx.listener(move |this, _, _, cx| {
                if busy {
                    return;
                }
                let next = match &was {
                    Some(hosts) => {
                        this.cloud_draft.hosts = hosts.clone();
                        None
                    }
                    None => Some(this.cloud_draft.hosts.clone()),
                };
                this.cloud_do(CloudDo::Hosts(next), cx);
            }))
            .into_any_element(),
            caption(if on {
                t!("computers-cloud-only-hosts-on")
            } else {
                t!("computers-cloud-only-hosts-off")
            }),
        ];
        if let Some(hosts) = hosts {
            let ready = !busy && host_typed(self.cloud_draft.host.read(cx).text()).is_some();
            for (i, host) in hosts.iter().enumerate() {
                let shown = crate::redact::text(host).into_owned();
                let rest: Vec<String> = hosts.iter().filter(|h| *h != host).cloned().collect();
                parts.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .child(
                            ui::text(Type::Mono, theme::text(), shown.clone())
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            ui::icon_button(
                                ("computers-cloud-host-remove", i),
                                "cancel01",
                                13.,
                                t!("computers-cloud-host-remove", host = shown),
                            )
                            // action: none, it acts on one row of this page.
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if !busy {
                                        this.cloud_do(CloudDo::Hosts(Some(rest.clone())), cx);
                                    }
                                },
                            )),
                        )
                        .into_any_element(),
                );
            }
            parts.push(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(ui::field().flex_1().child(self.cloud_draft.host.clone()))
                    .child(
                        ui::button(
                            "computers-cloud-host-add",
                            t!("computers-cloud-host-add"),
                            ButtonKind::Outline,
                            ready,
                        )
                        // action: none, it acts on the environment of this page.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if ready {
                                this.add_host(cx);
                            }
                        })),
                    )
                    .into_any_element(),
            );
            parts.push(caption(t!("computers-cloud-only-hosts-always")));
        }
        Self::side_card(
            &t!("computers-cloud-network-title"),
            self.cloud_card_body(&m.label, CloudCard::Network, parts),
        )
    }

    /// The secrets agents there can use, and Unlock where it asks first.
    fn keychain_card(
        &self,
        m: &crate::cloud::CloudMachine,
        keys: &Keys,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::keychain::Act;
        let ready = !keys.busy && !self.state.cloud.busy_on(&m.label);
        let can = ready && !keys.offline;
        let act = |id: gpui::ElementId, name: SharedString, kind, ready: bool, act: Act| {
            let label = m.label.clone();
            ui::button(id, name, kind, ready)
                // action: none, it acts on the environment of this page.
                .on_click(cx.listener(move |_, _, _, cx| {
                    if ready {
                        let (label, act) = (label.clone(), act.clone());
                        cx.emit(ServersEvent::CloudKeychain { label, act });
                    }
                }))
        };
        let open = |cx: &Context<Self>| {
            ui::button(
                "computers-cloud-keychain-open",
                t!("computers-cloud-keychain-open"),
                ButtonKind::Outline,
                true,
            )
            // action: none, it opens a page of Settings.
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ServersEvent::OpenKeychain { add: false })))
        };
        let caption =
            |t: SharedString| ui::text(Type::Caption, theme::text_subtle(), t).into_any_element();
        let mut parts: Vec<AnyElement> = Vec::new();
        if keys.state == KeysState::New {
            parts.push(
                ui::text(
                    Type::Label,
                    theme::text(),
                    t!("computers-cloud-keychain-new"),
                )
                .into_any_element(),
            );
        }
        for (i, row) in keys.rows.iter().enumerate() {
            let name = crate::redact::text(&row.name).into_owned();
            let (word, what) = if row.taken_back {
                (
                    t!("computers-cloud-keychain-give-back"),
                    Act::GiveBack as fn(_) -> _,
                )
            } else {
                (
                    t!("computers-cloud-keychain-take-back"),
                    Act::TakeBack as fn(_) -> _,
                )
            };
            let color = if row.taken_back {
                theme::text_faint()
            } else {
                theme::text()
            };
            parts.push(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(ui::text(Type::Label, color, name.clone()).truncate())
                            .child(
                                ui::text(Type::Caption, theme::text_subtle(), row.hosts.clone())
                                    .truncate(),
                            ),
                    )
                    .children(row.id.clone().map(|id| {
                        act(
                            ("computers-cloud-keychain-row", i).into(),
                            word,
                            ButtonKind::Ghost,
                            can,
                            what(id),
                        )
                        .aria_label(if row.taken_back {
                            t!("computers-cloud-keychain-give-back-name", name = name)
                        } else {
                            t!("computers-cloud-keychain-take-back-name", name = name)
                        })
                    }))
                    .into_any_element(),
            );
        }
        let mut buttons: Vec<AnyElement> = Vec::new();
        match keys.state {
            KeysState::Unlocked => {
                parts.push(caption(if keys.rows.is_empty() {
                    t!("computers-cloud-keychain-empty")
                } else {
                    t!("computers-cloud-keychain-unlocked-note")
                }));
                buttons.push(open(cx).into_any_element());
            }
            KeysState::Locked if keys.busy => {}
            KeysState::Locked => {
                parts.push(caption(t!("computers-cloud-keychain-waits")));
                if keys.failed.is_some() {
                    buttons.push(
                        act(
                            "computers-cloud-keychain-again".into(),
                            t!("computers-cloud-try-again"),
                            ButtonKind::Outline,
                            can,
                            Act::Give,
                        )
                        .into_any_element(),
                    );
                }
            }
            KeysState::New => {
                parts.push(caption(t!("computers-cloud-keychain-new-note")));
                buttons.push(
                    act(
                        "computers-cloud-keychain-unlock".into(),
                        t!("computers-cloud-keychain-unlock"),
                        ButtonKind::Outline,
                        can,
                        Act::Unlock,
                    )
                    .into_any_element(),
                );
            }
            KeysState::Shut => {
                parts.push(caption(t!("computers-cloud-keychain-shut")));
                buttons.push(open(cx).into_any_element());
            }
            KeysState::Update => parts.push(caption(t!("computers-cloud-keychain-update"))),
        }
        if keys.unlocked {
            buttons.push(
                act(
                    "computers-cloud-keychain-lock".into(),
                    t!("computers-cloud-keychain-lock"),
                    ButtonKind::Ghost,
                    ready,
                    Act::Lock,
                )
                .tooltip(ui::tip_text(t!("computers-cloud-keychain-lock-tip")))
                .into_any_element(),
            );
        }
        if keys.busy {
            parts.push(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .child(ui::spinner(12., theme::working()))
                    .child(caption(t!("computers-cloud-keychain-working")))
                    .into_any_element(),
            );
        }
        if let Some(why) = &keys.failed {
            parts.push(
                ui::text(
                    Type::Caption,
                    theme::error().into(),
                    crate::redact::text(why).into_owned(),
                )
                .into_any_element(),
            );
        }
        if !buttons.is_empty() {
            parts.push(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(ui::sp(6.))
                    .children(buttons)
                    .into_any_element(),
            );
        }
        let tag = if keys.unlocked {
            ui::tag(t!("computers-cloud-keychain-tag-unlocked"), Tone::Success)
        } else {
            ui::tag(t!("computers-cloud-keychain-tag-locked"), Tone::Neutral)
        };
        Self::tagged_card(
            &t!("computers-cloud-keychain-title"),
            Some(tag.into_any_element()),
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .py(ui::sp(8.))
                .children(parts),
        )
    }

    /// A card under a heading, in the detail's side column.
    fn side_card(title: &str, body: impl IntoElement) -> AnyElement {
        Self::tagged_card(title, None, body)
    }

    fn tagged_card(title: &str, tag: Option<AnyElement>, body: impl IntoElement) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(ui::heading(title.to_string()))
                    .children(tag),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .px(ui::sp(16.))
                    .py(ui::sp(4.))
                    .rounded(ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .child(body),
            )
            .into_any_element()
    }

    /// The Computer card: what is known of it, and nothing that isn't.
    fn computer_card(rows: Vec<(SharedString, String)>, agents: &[AgentRow]) -> AnyElement {
        let mut lines: Vec<AnyElement> = rows
            .into_iter()
            .map(|(k, v)| ui::kv(&k, v).into_any_element())
            .collect();
        for (i, a) in agents.iter().enumerate() {
            // The plan's name as the agent's account gives it.
            let plan = if a.plan.is_empty() {
                t!("computers-agent-signed-in").to_string()
            } else {
                a.plan.clone()
            };
            lines.push(
                div()
                    .id(("computer-agent", i))
                    .flex()
                    .flex_col()
                    .py(ui::sp(8.))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .child(
                                ui::text(Type::Body, theme::text_muted(), a.name.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(
                                ui::text(Type::Body, theme::text(), plan)
                                    .min_w_0()
                                    .truncate(),
                            ),
                    )
                    .children(
                        a.limits.iter().map(|(label, pct, when)| {
                            ui::limit_line(label, *pct as f32, when.clone())
                        }),
                    )
                    .children(a.problem.as_ref().map(|p| {
                        ui::text(
                            Type::Caption,
                            theme::text_subtle(),
                            crate::redact::text(p).into_owned(),
                        )
                    }))
                    .into_any_element(),
            );
        }
        Self::side_card(
            &t!("computers-card-computer"),
            div().flex().flex_col().children(lines),
        )
    }

    /// "Size": what the cloud environment runs on from its next wake, with
    /// the size it has now while that is another.
    fn size_choice(
        m: &crate::cloud::CloudMachine,
        current: CloudSize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choices = CloudSize::ALL.iter().enumerate().map(|(i, &size)| {
            let label = m.label.clone();
            ui::segment(
                ("computers-cloud-size", i),
                None,
                size_name(size),
                size == current,
            )
            // action: none, it acts on the environment of this card.
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.state.cloud.busy_on(&label) || size == current {
                    return;
                }
                cx.emit(ServersEvent::CloudSet {
                    label: label.clone(),
                    to: CloudSetting::Size(size),
                });
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .pt(ui::sp(4.))
            .child(ui::text(
                Type::Label,
                theme::text(),
                t!("computers-cloud-size"),
            ))
            .when_some(size_line(current), |d, line| {
                d.child(ui::text(Type::Caption, theme::text_subtle(), line))
            })
            .child(
                div()
                    .flex()
                    .pt(ui::sp(2.))
                    .child(ui::segmented().children(choices)),
            )
            .when_some(size_later(m), |d, line| {
                d.child(ui::text(Type::Caption, theme::attention().into(), line))
            })
            .into_any_element()
    }

    /// "Sleep after": how long one task may run on the cloud environment
    /// before it sleeps, with a warning under No limit.
    fn run_limit_choice(
        m: &crate::cloud::CloudMachine,
        current: Option<u32>,
        usage: Option<&crate::cloud::CloudUsage>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choices = crate::cloud::RUN_LIMITS
            .iter()
            .enumerate()
            .map(|(i, &minutes)| {
                let label = m.label.clone();
                ui::segment(
                    ("computers-cloud-run-limit", i),
                    None,
                    run_limit_label(minutes),
                    minutes == current,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.state.cloud.busy_on(&label) || minutes == current {
                        return;
                    }
                    cx.emit(ServersEvent::CloudSet {
                        label: label.clone(),
                        to: CloudSetting::RunLimit(minutes),
                    });
                }))
            });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .pt(ui::sp(4.))
            .child(ui::text(
                Type::Label,
                theme::text(),
                t!("computers-cloud-sleep-after"),
            ))
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                run_limit_line(m, usage),
            ))
            .child(
                div()
                    .flex()
                    .pt(ui::sp(2.))
                    .child(ui::segmented().children(choices)),
            )
            .when(current.is_none(), |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::attention().into(),
                    t!("computers-cloud-no-limit-warning"),
                ))
            })
            .into_any_element()
    }

    /// New environments: how much this computer is wanted when they spread.
    fn preference_row(&self, server: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let current = self.state.balance.of(server.as_deref());
        let choices = Preference::ALL.iter().enumerate().map(|(i, &p)| {
            let server = server.clone();
            ui::segment(("computers-prefer", i), None, p.label(), p == current).on_click(
                cx.listener(move |_, _, _, cx| {
                    cx.emit(ServersEvent::Prefer {
                        server: server.clone(),
                        preference: p,
                    });
                }),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .py(ui::sp(12.))
            .child(ui::text(
                Type::Label,
                theme::text(),
                t!("computers-new-environments"),
            ))
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                if self.state.balance.spread {
                    t!("computers-new-environments-note")
                } else {
                    t!("computers-new-environments-note-off")
                },
            ))
            .child(
                div()
                    .flex()
                    .pt(ui::sp(6.))
                    .child(ui::segmented().children(choices)),
            )
            .into_any_element()
    }

    /// The switch that copies the MCP sign-ins there, and where they stand.
    fn sign_ins_row(&self, server: &ServerRow, cx: &mut Context<Self>) -> AnyElement {
        let clear = server.via == (Via::Direct { clear: true });
        let on = server.sign_ins && !clear;
        let id = server.id.clone();
        let note = sign_ins_note(server);
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .py(ui::sp(12.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                ui::switch_row("computers-sign-ins", &t!("computers-sign-ins"), on)
                    .px_0()
                    .when(!clear, |d| {
                        d.on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ServersEvent::SignIns {
                                server: id.clone(),
                                on: !on,
                            });
                        }))
                    }),
            )
            .when(!note.is_empty(), |d| {
                d.child(ui::text(Type::Caption, theme::text_subtle(), note))
            })
            .into_any_element()
    }

    fn remove_row(&self, server: &ServerRow, cx: &mut Context<Self>) -> AnyElement {
        let name = crate::redact::text(&server.name).into_owned();
        let asking = self.confirm_remove.as_deref() == Some(server.id.as_str());
        let what = if server.cloud {
            t!("computers-remove-cloud-note")
        } else if server.via == Via::Account {
            t!("computers-remove-account-note")
        } else {
            t!("computers-remove-note")
        };
        let id = server.id.clone();
        let actions = if asking {
            div()
                .flex()
                .flex_none()
                .gap(ui::sp(6.))
                .child(
                    ui::button(
                        "computers-remove-keep",
                        t!("computers-keep"),
                        ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_remove = None;
                        cx.notify();
                    })),
                )
                .child(
                    ui::button(
                        "computers-remove-yes",
                        t!("computers-remove"),
                        ButtonKind::Danger,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_remove = None;
                        cx.emit(ServersEvent::Remove(id.clone()));
                    })),
                )
        } else {
            div().flex().flex_none().child(
                ui::button(
                    "computers-remove",
                    t!("computers-remove"),
                    ButtonKind::Danger,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm_remove = Some(id.clone());
                    this.menu = None;
                    cx.notify();
                })),
            )
        };
        div()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .py(ui::sp(12.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::sp(2.))
                    .child(ui::text(
                        Type::Label,
                        if asking {
                            theme::error().into()
                        } else {
                            theme::text()
                        },
                        if asking {
                            t!("computers-remove-ask", name = &name)
                        } else {
                            t!("computers-remove-title", name = &name)
                        },
                    ))
                    .child(ui::text(Type::Caption, theme::text_subtle(), what)),
            )
            .child(actions)
            .into_any_element()
    }

    /// Why a server is not connected, and what brings it back.
    fn away_notice(server: &ServerRow, now: u64) -> Option<AnyElement> {
        let name = crate::redact::text(&server.name).into_owned();
        let (title, why) = match &server.reach {
            Reach::Away(why) => (t!("computers-away-title", name = &name), why.clone()),
            Reach::Refused(why) => (t!("computers-refused-title", name = &name), why.clone()),
            Reach::Connecting | Reach::Connected => return None,
        };
        let seen = server
            .seen
            .filter(|t| *t > 0)
            .map(|t| t!("computers-away-seen", ago = ago(t, now)));
        let away = matches!(server.reach, Reach::Away(_));
        Some(
            div()
                .flex()
                .items_start()
                .gap(ui::sp(8.))
                .p(ui::sp(16.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border())
                .child(icon("alert-circle", 16.).text_color(theme::text_muted()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(ui::sp(4.))
                        .child(ui::text(Type::Label, theme::text(), title))
                        .child(ui::text(
                            Type::Body,
                            theme::text_subtle(),
                            crate::redact::text(
                                [why.as_str(), seen.as_deref().unwrap_or("")]
                                    .join(" ")
                                    .trim(),
                            )
                            .into_owned(),
                        ))
                        .when(away, |d| {
                            d.child(ui::text(
                                Type::Body,
                                theme::text_subtle(),
                                t!("computers-away-start"),
                            ))
                            .child(div().flex().child(Self::command(
                                "computers-away-copy",
                                "arakun-server serve", // l10n: a shell command
                            )))
                        }),
                )
                .into_any_element(),
        )
    }

    /// A command to run, with a button that copies it.
    fn command(id: &'static str, text: &'static str) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::INPUT_H))
            .pl(ui::sp(8.))
            .pr(ui::sp(4.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::sunk())
            .child(ui::text(Type::Mono, theme::text_faint(), "$"))
            .child(
                ui::text(Type::Mono, theme::content(), text)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                ui::icon_button(id, "copy01", 13., t!("computers-copy")).on_click(
                    move |_, _, cx| {
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(text.to_string()),
                        )
                    },
                ),
            )
            .into_any_element()
    }

    fn render_this(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = &self.this;
        let sessions: Vec<SessionRow> = this
            .envs
            .iter()
            .flat_map(|e| e.sessions.iter().cloned())
            .collect();
        let header = self.header(
            "computer",
            &this.name,
            (Tone::Success, t!("computers-online")),
            t!("computers-this-line").to_string(),
            None,
        );
        let info = Self::computer_card(
            vec![(
                t!("computers-card-reached"),
                t!("computers-card-reached-here").to_string(),
            )],
            &this.agents,
        );
        let settings = Self::side_card(
            &t!("computers-card-settings"),
            div().flex().flex_col().child(self.preference_row(None, cx)),
        );
        self.detail(
            header,
            None,
            Some(Self::stats(&sessions, &this.envs, &this.agents)),
            self.render_envs(None, &this.envs, &t!("computers-envs-note-live"), cx),
            vec![info, settings],
        )
    }

    fn render_server(&self, server: &ServerRow, cx: &mut Context<Self>) -> AnyElement {
        let now = crate::model::unix_now();
        let connected = server.reach == Reach::Connected;
        let busy = self.state.adding.contains(&server.id);
        let id = server.id.clone();
        let more_id = server.id.clone();
        let actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(6.))
            .when(connected, |d| {
                d.child(
                    ui::button_with(
                        "computers-add-folder",
                        Some("folder-add"),
                        if busy {
                            t!("computers-adding")
                        } else {
                            t!("computers-add-folder")
                        },
                        ButtonKind::Outline,
                        !busy,
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.add_place(&id, window, cx)),
                    ),
                )
            })
            .child(
                div().relative().child(
                    ui::icon_button(
                        "computers-more",
                        "more-horizontal",
                        14.,
                        t!("computers-more"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = match this.menu {
                            Some(_) => None,
                            None => Some(more_id.clone()),
                        };
                        cx.notify();
                    })),
                ),
            )
            .into_any_element();
        let header = self.header(
            "server",
            &server.name,
            presence(&server.reach),
            reached(server, now),
            Some(actions),
        );
        let envs = server_envs(server);
        let mut rows: Vec<(SharedString, String)> = Vec::new();
        rows.push((
            t!("computers-card-reached"),
            match server.via {
                Via::Account => t!("computers-card-reached-account").to_string(),
                Via::Direct { .. } => t!(
                    "computers-card-reached-direct",
                    origin = crate::redact::text(&server.origin)
                )
                .to_string(),
                Via::OldRelay => t!("computers-card-reached-link").to_string(),
            },
        ));
        if let Some(label) = &server.label {
            rows.push((
                t!("computers-card-label"),
                crate::redact::value(&short_label(label)),
            ));
        }
        if !connected && let Some(t) = server.seen.filter(|t| *t > 0) {
            rows.push((t!("computers-card-last-seen"), ago(t, now)));
        }
        if server.holds_sign_ins {
            rows.push((
                t!("computers-card-sign-ins"),
                t!("computers-card-sign-ins-copy").to_string(),
            ));
        }
        let info = Self::computer_card(rows, &server.agents);
        let settings = Self::side_card(
            &t!("computers-card-settings"),
            div()
                .flex()
                .flex_col()
                .child(self.preference_row(Some(server.id.clone()), cx))
                .child(self.sign_ins_row(server, cx))
                .child(self.remove_row(server, cx)),
        );
        let mut side = vec![info];
        side.extend(self.cloud_cards(server, cx));
        side.push(settings);
        let form = (self.adding_place.as_deref() == Some(server.id.as_str()))
            .then(|| self.render_add_place(server, cx));
        let notice = Self::away_notice(server, now);
        let top = match (form, notice) {
            (Some(f), Some(n)) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(12.))
                    .child(n)
                    .child(f)
                    .into_any_element(),
            ),
            (f, n) => f.or(n),
        };
        let note = if connected {
            t!("computers-envs-note-live")
        } else {
            t!("computers-envs-note-last")
        };
        self.detail(
            header,
            top,
            connected.then(|| Self::stats(&server.sessions, &envs, &server.agents)),
            self.render_envs(Some(&server.id), &envs, &note, cx),
            side,
        )
    }

    /// The detail's layout: the header, what needs saying first, the stats,
    /// then the environments beside the side column.
    fn detail(
        &self,
        header: gpui::Div,
        top: Option<AnyElement>,
        stats: Option<AnyElement>,
        envs: AnyElement,
        side: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .id("computers-detail")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(16.))
                    .p(ui::sp(ui::PAGE_PAD))
                    .max_w(px(1200.))
                    .child(header)
                    .children(top)
                    .children(stats)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap(ui::sp(24.))
                            .child(div().flex_1().min_w(px(280.)).child(envs))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(ui::sp(16.))
                                    .w(px(SIDE_W))
                                    .flex_none()
                                    .children(side),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The ⋯ menu of a server.
    fn render_menu(&self, server: &ServerRow, cx: &mut Context<Self>) -> AnyElement {
        let id = server.id.clone();
        // What there is to copy: the relay label, or the address it is dialed at.
        let copy = match (&server.label, server.via) {
            (Some(label), _) => Some((t!("computers-copy-label"), label.clone())),
            (None, Via::Direct { .. }) => {
                Some((t!("computers-copy-address"), server.origin.clone()))
            }
            (None, _) => None,
        };
        div()
            .absolute()
            .top(px(ui::PAGE_PAD + 40.))
            .right(px(ui::PAGE_PAD))
            .child(
                ui::menu_panel("computers-menu", 220.)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        cx.notify();
                    }))
                    .when_some(copy, |d, (what, value)| {
                        d.child(
                            ui::menu_item("computers-copy", "copy01", what, false, true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.write_clipboard(
                                        gpui::ClipboardKind::Standard,
                                        ClipboardItem::new_string(value.clone()),
                                    );
                                    this.menu = None;
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(
                        ui::menu_item(
                            "computers-menu-remove",
                            "delete02",
                            t!(
                                "computers-menu-remove",
                                name = crate::redact::text(&server.name)
                            ),
                            true,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm_remove = Some(id.clone());
                            this.menu = None;
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element()
    }

    // ---- a folder to work in ------------------------------------------------

    fn render_add_place(&self, server: &ServerRow, cx: &mut Context<Self>) -> AnyElement {
        let connected = server.reach == Reach::Connected;
        let busy = self.state.adding.contains(&server.id);
        let ready = connected && !busy;
        let row = |field: Entity<TextInput>, icon_name: &'static str| {
            ui::field()
                .flex_1()
                .child(icon(icon_name, 14.).text_color(theme::text_subtle()))
                .child(field)
        };
        let part = |label: SharedString| {
            div().flex().flex_col().gap(ui::sp(8.)).child(ui::text(
                Type::Label,
                theme::text_subtle(),
                label,
            ))
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .p(ui::sp(16.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(ui::sp(2.))
                            .child(ui::heading(t!(
                                "computers-add-place-title",
                                name = crate::redact::text(&server.name)
                            )))
                            .child(ui::text(
                                Type::Caption,
                                theme::text_subtle(),
                                t!("computers-add-place-note"),
                            )),
                    )
                    .child(
                        ui::button(
                            "computers-add-place-cancel",
                            t!("computers-cancel"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.adding_place = None;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                part(t!("computers-add-place-clone")).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .child(row(self.clone_url.clone(), "git-branch"))
                        .child(
                            ui::button(
                                "computers-clone",
                                if busy {
                                    t!("computers-cloning")
                                } else {
                                    t!("computers-clone")
                                },
                                ButtonKind::Primary,
                                ready,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.clone_repo(cx))),
                        ),
                ),
            )
            .child(
                part(t!("computers-add-place-folder")).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(8.))
                        .child(row(self.folder.clone(), "folder01"))
                        .child(
                            ui::button(
                                "computers-add-folder-go",
                                t!("computers-add"),
                                ButtonKind::Outline,
                                ready,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.add_folder(cx))),
                        ),
                ),
            )
            .when(!connected, |d| {
                d.child(ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    t!("computers-add-place-offline"),
                ))
            })
            .into_any_element()
    }

    // ---- adding a computer ---------------------------------------------------

    fn way_card(
        &self,
        id: &'static str,
        sheet: Sheet,
        icon_name: &str,
        title: &str,
        body: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = self.sheet == Some(sheet);
        div()
            .id(id)
            .map(|d| ui::labelled(d, gpui::Role::RadioButton, title.to_string()))
            .aria_toggled(ui::toggled(on))
            .flex()
            .flex_col()
            .flex_1()
            .gap(ui::sp(6.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(if on {
                theme::border_strong()
            } else {
                theme::border_subtle()
            })
            .when(on, |d| d.bg(theme::fill_selected()))
            .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
            .cursor_pointer()
            .map(ui::focusable)
            .on_click(cx.listener(move |this, _, window, cx| this.open_sheet(sheet, window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(Self::computer_icon(icon_name, 28.))
                    .child(div().flex_1())
                    .when(on, |d| {
                        d.child(icon("checkmark-circle02", 16.).text_color(theme::content()))
                    }),
            )
            .child(ui::text(Type::Label, theme::text(), title.to_string()))
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                body.to_string(),
            ))
            .into_any_element()
    }

    fn step(n: usize, title: &str, body: AnyElement) -> AnyElement {
        div()
            .flex()
            .items_start()
            .gap(ui::sp(8.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::border_strong())
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(n.to_string()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::sp(6.))
                    .child(ui::text(Type::Label, theme::text(), title.to_string()))
                    .child(body),
            )
            .into_any_element()
    }

    fn render_own_server(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = match &self.state.yours {
            YourServers::SignedOut => div()
                .flex()
                .flex_col()
                .gap(ui::sp(6.))
                .child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("computers-own-sign-in-first"),
                ))
                .child(
                    div().flex().child(
                        ui::button_with(
                            "computers-sheet-sign-in",
                            Some("user"),
                            t!("computers-sign-in"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ServersEvent::SignIn))),
                    ),
                )
                .into_any_element(),
            YourServers::Failed(why) => ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("computers-own-failed", why = crate::redact::text(why)),
            )
            .into_any_element(),
            YourServers::Loading | YourServers::Listed(_) => div()
                .flex()
                .items_center()
                .gap(ui::sp(6.))
                .child(ui::spinner(12., theme::text_faint()))
                .child(ui::text(
                    Type::Caption,
                    theme::text_subtle(),
                    t!("computers-own-waiting"),
                ))
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border_subtle())
            .child(Self::step(
                1,
                &t!("computers-own-step-install"),
                Self::command("computers-copy-install", INSTALL),
            ))
            .child(Self::step(
                2,
                &t!("computers-own-step-login"),
                Self::command(
                    "computers-copy-login",
                    "arakun-server login", // l10n: a shell command
                ),
            ))
            .child(Self::step(3, &t!("computers-own-step-wait"), status))
            .child(ui::text(
                Type::Caption,
                theme::text_faint(),
                t!("computers-own-sign-ins"),
            ))
            .into_any_element()
    }

    fn render_by_link(&self, cx: &mut Context<Self>) -> AnyElement {
        let pairing = self.state.pairing;
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border_subtle())
            .child(Self::step(
                1,
                &t!("computers-link-step-start"),
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(6.))
                    .child(Self::command(
                        "computers-copy-serve",
                        "arakun-server serve", // l10n: a shell command
                    ))
                    .child(Self::command(
                        "computers-copy-pair",
                        "arakun-server pair", // l10n: a shell command
                    ))
                    .into_any_element(),
            ))
            .child(Self::step(
                2,
                &t!("computers-link-step-paste"),
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(
                        ui::field()
                            .flex_1()
                            .child(icon("link01", 14.).text_color(theme::text_subtle()))
                            .child(self.link.clone()),
                    )
                    .child(
                        ui::button(
                            "computers-pair",
                            if pairing {
                                t!("computers-pairing")
                            } else {
                                t!("computers-pair")
                            },
                            ButtonKind::Primary,
                            !pairing,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.pair(cx))),
                    )
                    // Through the relay a pairing can wait on the
                    // server for as long as the link lasts.
                    .when(pairing, |d| {
                        d.child(
                            ui::button(
                                "computers-pair-cancel",
                                t!("computers-cancel"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(ServersEvent::CancelPairing)),
                            ),
                        )
                    })
                    .into_any_element(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(2.))
                    .child(
                        ui::switch_row(
                            "computers-pair-sign-ins",
                            &t!("computers-pair-sign-ins"),
                            self.pair_sign_ins,
                        )
                        .px_0()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pair_sign_ins = !this.pair_sign_ins;
                            cx.notify();
                        })),
                    )
                    .child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        t!("computers-pair-sign-ins-note"),
                    )),
            )
            .children(self.state.error.clone().map(|e| {
                ui::text(
                    Type::Label,
                    theme::attention().into(),
                    crate::redact::text(&e).into_owned(),
                )
            }))
            .child(ui::text(
                Type::Caption,
                theme::text_faint(),
                t!("computers-link-warning"),
            ))
            .into_any_element()
    }

    fn render_sheet(&self, sheet: Sheet, cx: &mut Context<Self>) -> AnyElement {
        let body = match sheet {
            Sheet::Account => self.render_own_server(cx),
            Sheet::Link => self.render_by_link(cx),
        };
        div()
            .id("computers-sheet-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(ui::sp(24.))
            .bg(gpui::black().opacity(0.4))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_sheet(cx)),
            )
            .child(
                ui::modal_panel("computers-sheet", 640., t!("computers-add-computer"))
                    // A click inside does not reach the backdrop.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(ui::modal_header(
                        t!("computers-add-computer"),
                        Some(t!("computers-add-computer-note")),
                        ui::close_button("computers-sheet-close")
                            .on_click(cx.listener(|this, _, _, cx| this.close_sheet(cx))),
                    ))
                    .child(
                        div()
                            .id("computers-sheet-body")
                            .flex()
                            .flex_col()
                            .min_h_0()
                            .gap(ui::sp(12.))
                            .p(ui::sp(16.))
                            .overflow_y_scroll()
                            .child(
                                div()
                                    .flex()
                                    .gap(ui::sp(8.))
                                    .child(self.way_card(
                                        "computers-way-account",
                                        Sheet::Account,
                                        "server",
                                        &t!("computers-way-account"),
                                        &t!("computers-way-account-note"),
                                        cx,
                                    ))
                                    .child(self.way_card(
                                        "computers-way-link",
                                        Sheet::Link,
                                        "link01",
                                        &t!("computers-way-link"),
                                        &t!("computers-way-link-note"),
                                        cx,
                                    )),
                            )
                            .child(body),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .px(ui::sp(16.))
                            .pb(ui::sp(12.))
                            .child(
                                ui::button(
                                    "computers-sheet-done",
                                    t!("computers-done"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.close_sheet(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for ServersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_clock(cx);
        // Set when it draws, so a new Language setting reaches an open field.
        self.clone_url.update(cx, |i, cx| {
            i.set_placeholder(t!("computers-clone-placeholder"), cx)
        });
        self.cloud_reason.update(cx, |i, cx| {
            i.set_placeholder(t!("computers-cloud-reason-placeholder"), cx)
        });
        self.cloud_draft.checkpoint.update(cx, |i, cx| {
            i.set_placeholder(t!("computers-cloud-checkpoint-placeholder"), cx)
        });
        self.cloud_draft.host.update(cx, |i, cx| {
            i.set_placeholder(t!("computers-cloud-host-placeholder"), cx)
        });
        self.keep_cloud_draft(cx);
        let online = 1 + self
            .state
            .servers
            .iter()
            .filter(|s| s.reach == Reach::Connected)
            .count();
        let total = 1 + self.state.servers.len();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::TOOLBAR_H + 8.))
            .px(ui::sp(12.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(icon("computer", 14.).text_color(theme::text_subtle()))
            .child(ui::text(
                Type::Label,
                theme::content(),
                t!("computers-title"),
            ))
            .child(ui::text(
                Type::Label,
                theme::text_faint(),
                t!("computers-count", count = total, online = online),
            ))
            .child(div().flex_1())
            .child(
                ui::button_with(
                    "computers-add",
                    Some("add01"),
                    t!("computers-add-computer"),
                    ButtonKind::Outline,
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    let way = if this.signed_in() {
                        Sheet::Account
                    } else {
                        Sheet::Link
                    };
                    this.open_sheet(way, window, cx)
                })),
            );

        // Pairing says what went wrong in its own sheet.
        let error = self
            .state
            .error
            .clone()
            .filter(|_| self.sheet != Some(Sheet::Link))
            .map(|e| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .px(ui::sp(12.))
                    .py(ui::sp(6.))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(icon("alert-circle", 14.).text_color(theme::attention()))
                    .child(ui::text(
                        Type::Label,
                        theme::attention().into(),
                        crate::redact::text(&e).into_owned(),
                    ))
            });

        let picked = match &self.pick {
            Pick::Server(id) => self.server(id).cloned(),
            Pick::This => None,
        };
        let detail = match &picked {
            Some(server) => self.render_server(server, cx),
            None => self.render_this(cx),
        };
        let menu = picked
            .as_ref()
            .filter(|s| self.menu.as_deref() == Some(s.id.as_str()))
            .map(|s| self.render_menu(s, cx));
        let sheet = self.sheet.map(|s| self.render_sheet(s, cx));

        div()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .children(error)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_list(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(DETAIL_MIN_W))
                            .min_h_0()
                            .child(detail)
                            .children(menu),
                    ),
            )
            .children(sheet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::{CloudAccess, CloudMachine, CloudUsage};
    use serde_json::json;

    fn cloud(running: bool, snapshot: bool, stopped: Option<&str>) -> CloudMachine {
        CloudMachine {
            label: "abcdefghijklmnop".into(),
            name: "Cloud".into(),
            running,
            snapshot,
            disk_gone: false,
            stopped: stopped.map(str::to_string),
            run_limit_minutes: None,
            run_limit_default: false,
            size: None,
            running_size: None,
            update_error: None,
            start_failed: None,
            installing: false,
            keychain: None,
        }
    }

    #[test]
    fn a_sleeping_cloud_environment_says_how_long_its_disk_is_kept() {
        let kept =
            "Its disk is kept for 30 days while it sleeps. Each wake starts the 30 days again.";
        assert_eq!(disk_line(&cloud(false, true, None)).as_deref(), Some(kept));
        // Stopped at a limit, it keeps its disk the same way.
        assert_eq!(
            disk_line(&cloud(false, true, Some("allowance_used"))).as_deref(),
            Some(kept)
        );
        assert_eq!(disk_line(&cloud(true, true, None)), None);
        assert_eq!(disk_line(&cloud(false, false, None)), None);

        let gone = CloudMachine {
            disk_gone: true,
            ..cloud(false, false, None)
        };
        assert_eq!(
            disk_line(&gone).as_deref(),
            Some("It slept for 30 days, so its disk was removed. The next wake starts clean.")
        );
        // It sleeps; it is not making its first start.
        assert!(machine_line(&gone, None).starts_with("Asleep"));
        assert!(can_wake(&gone));
    }

    fn limited(minutes: Option<u32>, plan: bool) -> CloudMachine {
        CloudMachine {
            run_limit_minutes: Some(minutes),
            run_limit_default: plan,
            ..cloud(false, true, Some("task_cap"))
        }
    }

    #[test]
    fn a_stop_at_the_task_cap_names_the_environments_own_run_limit() {
        // The usage's cap is the plan's, 2 hours: the machine's wins.
        let u = usage(None);
        assert_eq!(
            machine_line(&limited(Some(60), false), Some(&u)),
            "Stopped after 1 hour, its run limit. Wake it to go on."
        );
        assert_eq!(
            machine_line(&limited(Some(240), true), Some(&u)),
            "Stopped after 4 hours, the most one task may run. Wake it to go on."
        );
        assert_eq!(
            machine_line(&limited(None, false), Some(&u)),
            "Stopped at its run limit. Wake it to go on."
        );
    }

    #[test]
    fn the_size_choice_says_what_a_size_has_and_when_it_counts() {
        assert_eq!(
            CloudSize::ALL.map(size_name),
            ["Standard", "Large", "Extra large"]
        );
        assert_eq!(
            size_line(CloudSize::Standard).as_deref(),
            Some("1 vCPU, 6 GiB of memory.")
        );
        assert_eq!(
            size_line(CloudSize::Xlarge).as_deref(),
            Some("4 vCPU, 24 GiB of memory. Uses your hours 4 times as fast.")
        );
        // One that a newer service has: nothing to say about it.
        assert_eq!(size_line(CloudSize::Other), None);

        let at = |size, running_size| CloudMachine {
            size,
            running_size,
            ..cloud(true, true, None)
        };
        let (standard, large) = (Some(CloudSize::Standard), Some(CloudSize::Large));
        assert_eq!(
            size_later(&at(large, standard)).as_deref(),
            Some("Runs as Standard until it sleeps. The next wake uses Large.")
        );
        assert_eq!(size_later(&at(large, large)), None);
        // Asleep, the choice counts as it is.
        assert_eq!(size_later(&at(large, None)), None);
        assert_eq!(size_later(&at(None, None)), None);
    }

    #[test]
    fn the_run_limit_choice_reads_and_names_the_plans_default() {
        let labels: Vec<_> = crate::cloud::RUN_LIMITS
            .iter()
            .map(|m| run_limit_label(*m))
            .collect();
        assert_eq!(labels, ["1 h", "2 h", "4 h", "8 h", "No limit"]);
        let u = usage(None);
        // Not chosen: the machine's limit is the plan's.
        assert_eq!(
            run_limit_line(&limited(Some(45), true), Some(&u)),
            "How long one task may run. Your plan's default is 45 minutes."
        );
        // Chosen: the plan's comes from the usage.
        assert_eq!(
            run_limit_line(&limited(None, false), Some(&u)),
            "How long one task may run. Your plan's default is 2 hours."
        );
        assert_eq!(
            run_limit_line(&limited(Some(60), false), None),
            "How long one task may run."
        );
    }

    fn usage(message: Option<&str>) -> CloudUsage {
        CloudUsage {
            allowance_ms: 20 * 3_600_000,
            left_ms: 14 * 3_600_000 + 1_800_000,
            task_cap_ms: 2 * 3_600_000,
            max_machines: None,
            stopped: None,
            message: message.map(str::to_string),
        }
    }

    #[test]
    fn another_cloud_environment_is_offered_while_the_plan_has_room() {
        let named = |label: &str, name: &str| CloudMachine {
            label: label.into(),
            name: name.into(),
            ..cloud(false, true, None)
        };
        let three = CloudUsage {
            max_machines: Some(3),
            ..usage(None)
        };
        let two = vec![
            named("aaaaaaaaaaaaaaaa", "Cloud"),
            named("bbbbbbbbbbbbbbbb", "Cloud 2"),
        ];
        assert!(can_make(&[], None));
        assert!(can_make(&two, Some(&three)));
        let mut full = two.clone();
        full.push(named("cccccccccccccccc", "Cloud 3"));
        assert!(!can_make(&full, Some(&three)));
        // A service from before the count gave one.
        assert!(!can_make(&two[..1], Some(&usage(None))));
        assert!(!can_make(&two[..1], None));
        assert_eq!(
            make_line(&[], Some(&three)),
            "Runs Arakun in the cloud, so sessions keep working with your computer off."
        );
        assert_eq!(
            make_line(&two, Some(&three)),
            "2 of 3 made. They share this month's hours."
        );
    }

    #[test]
    fn cloud_hours_read_as_the_service_says_them() {
        assert_eq!(hours(60_000), "1 minute");
        assert_eq!(hours(45 * 60_000), "45 minutes");
        assert_eq!(hours(3_600_000), "1 hour");
        assert_eq!(hours(20 * 3_600_000), "20 hours");
        assert_eq!(
            usage_line(&usage(None)),
            "14.5 hours of 20 hours left this month"
        );
    }

    #[test]
    fn a_cloud_environment_says_why_it_stopped_and_offers_wake_only_when_it_helps() {
        assert_eq!(machine_line(&cloud(true, true, None), None), "Awake");
        assert!(machine_line(&cloud(false, false, None), None).starts_with("Starting"));
        assert!(machine_line(&cloud(false, true, None), None).starts_with("Asleep"));
        assert_eq!(
            machine_line(&cloud(false, true, Some("task_cap")), Some(&usage(None))),
            "Stopped after 2 hours, the most one task may run. Wake it to go on."
        );
        let said = "This account used its 20 hours of cloud time for this month.";
        assert_eq!(
            machine_line(
                &cloud(false, true, Some("allowance_used")),
                Some(&usage(Some(said)))
            ),
            said
        );
        assert!(can_wake(&cloud(false, true, Some("task_cap"))));
        assert!(can_wake(&cloud(false, false, None)));
        assert!(!can_wake(&cloud(true, true, None)));
        assert!(!can_wake(&cloud(false, true, Some("allowance_used"))));
        assert!(!can_wake(&cloud(false, true, Some("held"))));
    }

    #[test]
    fn a_call_on_one_cloud_environment_holds_only_its_own_card() {
        use crate::cloud::CloudAct;
        let wake = |label: &str| CloudCall::Act {
            label: label.into(),
            act: CloudAct::Wake,
        };
        let row = CloudRow {
            calls: vec![wake("aaaaaaaaaaaaaaaa")],
            ..Default::default()
        };
        assert!(row.busy_on("aaaaaaaaaaaaaaaa"));
        assert_eq!(row.acting_on("aaaaaaaaaaaaaaaa"), Some(CloudAct::Wake));
        assert!(!row.busy_on("bbbbbbbbbbbbbbbb"));
        assert_eq!(row.acting_on("bbbbbbbbbbbbbbbb"), None);
        assert!(!row.making() && !row.asking());
        // The same card takes nothing else meanwhile; another card, or a new
        // environment, still can.
        assert!(row.taken(&CloudCall::Act {
            label: "aaaaaaaaaaaaaaaa".into(),
            act: CloudAct::Remove,
        }));
        assert!(row.taken(&CloudCall::Set("aaaaaaaaaaaaaaaa".into())));
        assert!(!row.taken(&wake("bbbbbbbbbbbbbbbb")));
        assert!(!row.taken(&CloudCall::Make));

        let row = CloudRow {
            calls: vec![CloudCall::Make, CloudCall::Set("aaaaaaaaaaaaaaaa".into())],
            ..Default::default()
        };
        assert!(row.making() && row.taken(&CloudCall::Make));
        assert!(row.busy_on("aaaaaaaaaaaaaaaa"));
        // A run limit is no wake, stop or removal to name on a button.
        assert_eq!(row.acting_on("aaaaaaaaaaaaaaaa"), None);
    }

    #[test]
    fn a_checkpoint_or_hosts_call_holds_its_environment_and_a_preview_does_not() {
        let call = |what: CloudDo| CloudCall::Do {
            label: "aaaaaaaaaaaaaaaa".into(),
            what,
        };
        let wake = CloudCall::Act {
            label: "aaaaaaaaaaaaaaaa".into(),
            act: crate::cloud::CloudAct::Wake,
        };
        let mut row = CloudRow {
            calls: vec![call(CloudDo::Preview(5173))],
            ..Default::default()
        };
        assert!(!row.taken(&wake) && !row.taken(&call(CloudDo::Save("a".into()))));
        assert!(row.taken(&call(CloudDo::Preview(3000))));
        row.calls = vec![call(CloudDo::Save("a".into()))];
        assert!(row.taken(&wake) && row.taken(&call(CloudDo::Hosts(None))));
        assert!(!row.taken(&call(CloudDo::Preview(5173))));
        assert!(!row.busy_on("bbbbbbbbbbbbbbbb"));
        // Why it failed shows in the card that asked, on that page only.
        row.failed = Some(CloudFailed {
            label: "aaaaaaaaaaaaaaaa".into(),
            card: CloudDo::Restore("1".into()).card(),
            why: "An agent is working.".into(),
        });
        let on = |label, card| row.failed_on(label, card).is_some();
        assert!(on("aaaaaaaaaaaaaaaa", CloudCard::Checkpoints));
        assert!(!on("aaaaaaaaaaaaaaaa", CloudCard::Network));
        assert!(!on("bbbbbbbbbbbbbbbb", CloudCard::Checkpoints));
    }

    #[test]
    fn a_host_is_read_from_a_name_or_an_address_and_a_port_from_a_number() {
        for (typed, host) in [
            (" API.Stripe.com ", Some("api.stripe.com")),
            ("*.example.com", Some("*.example.com")),
            ("https://example.com:8443/docs?q=1", Some("example.com")),
            ("  ", None),
            ("https://", None),
        ] {
            assert_eq!(host_typed(typed).as_deref(), host, "{typed}");
        }
        assert_eq!(preview_port(" 5173 "), Some(5173));
        for wrong in ["", "0", "65536", "vite", "-1"] {
            assert_eq!(preview_port(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_files_from_before_a_restore_do_not_count_as_a_checkpoint() {
        let point = |name: Option<&str>| crate::cloud::CloudCheckpoint {
            id: "1".into(),
            name: name.map(str::to_string),
            at: 0,
            size: 0,
        };
        let list = crate::cloud::CloudCheckpoints {
            checkpoints: vec![point(Some("Login works")), point(None)],
            max: 5,
        };
        assert_eq!(kept(&list), 1);
    }

    #[test]
    fn a_fork_is_picked_from_the_page_it_was_made_on_only() {
        let row = |id: &str, label: &str| ServerRow {
            label: Some(label.into()),
            cloud: true,
            ..server(id, "Cloud", Reach::Connected)
        };
        let old = ServersState {
            servers: vec![row("a", "aaaaaaaaaaaaaaaa"), row("b", "bbbbbbbbbbbbbbbb")],
            ..Default::default()
        };
        let mut new = old.clone();
        new.servers.push(row("c", MADE));
        new.cloud.setups = vec![Setup {
            from: Some("aaaaaaaaaaaaaaaa".into()),
            ..made()
        }];
        let pick = |id: &str| Pick::Server(id.into());
        assert_eq!(fork_to_pick(&old, &new, &pick("a")).as_deref(), Some("c"));
        assert_eq!(fork_to_pick(&old, &new, &pick("b")), None);
        assert_eq!(fork_to_pick(&old, &new, &Pick::This), None);
        // It is picked once, as it joins.
        assert_eq!(fork_to_pick(&new, &new, &pick("a")), None);
        // One made empty is not a fork.
        new.cloud.setups = vec![made()];
        assert_eq!(fork_to_pick(&old, &new, &pick("a")), None);
    }

    #[test]
    fn a_cloud_card_says_what_it_is_doing_on_that_button_only() {
        use crate::cloud::CloudAct;
        assert_eq!(cloud_act_label(CloudAct::Wake, None), "Wake");
        assert_eq!(
            cloud_act_label(CloudAct::Wake, Some(CloudAct::Wake)),
            "Waking…"
        );
        assert_eq!(cloud_act_label(CloudAct::Sleep, None), "Stop");
        assert_eq!(
            cloud_act_label(CloudAct::Sleep, Some(CloudAct::Sleep)),
            "Stopping…"
        );
        assert_eq!(cloud_act_label(CloudAct::Remove, None), "Remove");
        assert_eq!(
            cloud_act_label(CloudAct::Remove, Some(CloudAct::Remove)),
            "Removing…"
        );
        // The other buttons of the card keep their names.
        assert_eq!(
            cloud_act_label(CloudAct::Remove, Some(CloudAct::Wake)),
            "Remove"
        );
        assert_eq!(
            cloud_act_label(CloudAct::Wake, Some(CloudAct::Remove)),
            "Wake"
        );
    }

    #[test]
    fn the_cloud_request_says_where_it_stands() {
        let access = |status: &str, retry_at| CloudAccess {
            github: true,
            status: status.into(),
            requested_at: Some(1),
            retry_at,
            ..Default::default()
        };
        assert!(can_ask(&access("none", None), 100));
        assert!(!can_ask(&access("pending", None), 100));
        assert!(!can_ask(&access("declined", Some(200)), 100));
        assert!(can_ask(&access("declined", Some(100)), 100));
        assert_eq!(
            access_line(&access("declined", Some(100 + 2 * 86_400 - 5)), 100),
            "Not this time. You can ask again in 2 days."
        );
        assert!(access_line(&access("pending", None), 100).contains("by hand"));
    }

    fn session(id: &str, status: Status, updated: u64, place: &str) -> SessionRow {
        SessionRow {
            id: id.into(),
            title: format!("Session {id}"),
            agent: "Claude Code".into(),
            status,
            updated,
            place: place.into(),
            env: String::new(),
            settled: false,
        }
    }

    fn server(id: &str, name: &str, reach: Reach) -> ServerRow {
        ServerRow {
            id: id.into(),
            name: name.into(),
            origin: "https://app.arakun.dev".into(),
            reach,
            sessions: Vec::new(),
            places: Vec::new(),
            via: Via::Account,
            label: Some("abcdefghij234567".into()),
            since: None,
            seen: None,
            agents: Vec::new(),
            signed_in: None,
            sign_ins: false,
            holds_sign_ins: false,
            cloud: false,
        }
    }

    #[test]
    fn the_sign_ins_note_says_whether_a_copy_is_there() {
        let mut s = server("a", "box", Reach::Connected);
        assert!(sign_ins_note(&s).contains("themselves"));
        s.sign_ins = true;
        assert!(sign_ins_note(&s).contains("when it connects"));
        s.holds_sign_ins = true;
        assert!(sign_ins_note(&s).contains("Turn this off"));
        s.sign_ins = false;
        assert!(sign_ins_note(&s).contains("next connects"));
        // Over plain http nothing goes, whatever the setting says.
        s.holds_sign_ins = false;
        s.sign_ins = true;
        s.via = Via::Direct { clear: true };
        assert!(sign_ins_note(&s).contains("plain http"));
    }

    #[test]
    fn a_status_is_a_word_and_only_what_is_live_has_a_color() {
        assert_eq!(
            presence(&Reach::Connected),
            (Tone::Success, "Online".into())
        );
        assert_eq!(
            presence(&Reach::Connecting),
            (Tone::Neutral, "Connecting".into())
        );
        // Away is gray, never amber, whatever the reason.
        assert_eq!(
            presence(&Reach::Away(
                "The server is not at the relay right now.".into()
            )),
            (Tone::Neutral, "Offline".into())
        );
        assert_eq!(
            presence(&Reach::Refused("Sign in to reconnect.".into())),
            (Tone::Neutral, "Not connected".into())
        );
        assert_eq!(
            session_word(Status::NeedsInput),
            (Tone::Warning, "Needs you".into())
        );
        assert_eq!(session_word(Status::Working).1, "Working");
        assert_eq!(session_word(Status::Error), (Tone::Danger, "Failed".into()));
        assert_eq!(session_word(Status::Idle), (Tone::Neutral, "Idle".into()));
    }

    #[test]
    fn a_row_says_what_its_sessions_do_or_when_it_was_seen() {
        let now = 1_800_000_000;
        let mut s = server("a", "build-box", Reach::Connected);
        assert_eq!(row_line(&s, now), "Online");
        s.sessions = vec![
            session("1", Status::Working, now, ""),
            session("2", Status::Working, now, ""),
            session("3", Status::NeedsInput, now, ""),
            session("4", Status::Idle, now, ""),
        ];
        assert_eq!(counts(&s.sessions), (2, 1));
        assert_eq!(row_line(&s, now), "2 working · 1 needs you");
        assert_eq!(activity(0, 2).as_deref(), Some("2 needs you"));
        assert_eq!(activity(0, 0), None);
        // Away: what it last said is not live; when it was seen is what counts.
        s.reach = Reach::Away("http://10.0.0.2:7474 refused the connection".into());
        assert_eq!(row_line(&s, now), "Offline");
        s.seen = Some(now - 2 * 3600);
        assert_eq!(row_line(&s, now), "Offline · seen 2h ago");
        s.seen = Some(now - 5);
        assert_eq!(row_line(&s, now), "Offline · seen just now");
        assert_eq!(ago(now - 3 * 86_400, now), "3d ago");
        // The reason, which may hold an address, is never the row's line.
        assert!(!row_line(&s, now).contains("10.0.0.2"));
        s.reach = Reach::Connecting;
        assert_eq!(row_line(&s, now), "Connecting");
    }

    #[test]
    fn the_header_says_how_a_server_is_reached_and_for_how_long() {
        let now = 1_800_000_000;
        let mut s = server("a", "build-box", Reach::Connected);
        s.since = Some(now - 3 * 3600);
        assert_eq!(
            reached(&s, now),
            "Your server · through your account, end-to-end encrypted · connected for 3h"
        );
        s.via = Via::Direct { clear: true };
        s.reach = Reach::Away("gone".into());
        assert_eq!(
            reached(&s, now),
            "Your server · direct, key not checked yet"
        );
        s.via = Via::Direct { clear: false };
        assert_eq!(reached(&s, now), "Your server · direct, encrypted");
    }

    #[test]
    fn servers_are_listed_by_name_whatever_their_state() {
        let list = vec![
            server("3", "zeta", Reach::Connected),
            server("1", "attic-mini", Reach::Away("x".into())),
            server("2", "Build-box", Reach::Connected),
            server("0", "attic-mini", Reach::Connected),
        ];
        let names: Vec<(&str, &str)> = ordered(&list)
            .iter()
            .map(|s| (s.name.as_str(), s.id.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("attic-mini", "0"),
                ("attic-mini", "1"),
                ("Build-box", "2"),
                ("zeta", "3")
            ]
        );
    }

    #[test]
    fn a_servers_folders_are_its_environments_with_their_latest_sessions() {
        let mut s = server("a", "build-box", Reach::Connected);
        s.places = vec![
            PlaceRow {
                path: "/home/karlo/code/arakun".into(),
                project: "arakun".into(),
                branch: "main".into(),
                agent: "claude".into(),
                repo: "/home/karlo/code/arakun".into(),
                origin: String::new(),
                sandbox: None,
            },
            PlaceRow {
                path: "/srv/habitae".into(),
                project: "habitae".into(),
                branch: "main".into(),
                agent: "claude".into(),
                repo: "/srv/habitae".into(),
                origin: String::new(),
                sandbox: None,
            },
        ];
        s.sessions = (0..6)
            .map(|i| session(&i.to_string(), Status::Idle, i, "/home/karlo/code/arakun"))
            .collect();
        let envs = server_envs(&s);
        assert_eq!(envs.len(), 2);
        assert_eq!(envs[0].path, "~/code/arakun");
        assert_eq!(envs[0].sessions.len(), SESSIONS_SHOWN);
        assert_eq!(envs[0].sessions[0].id, "5", "newest first");
        assert_eq!(envs[0].more, 2);
        assert!(envs[1].sessions.is_empty());
        assert_eq!(envs[1].path, "/srv/habitae");
        assert_eq!(projects_of(&envs), 2);
    }

    #[test]
    fn a_home_folder_is_written_as_a_tilde() {
        assert_eq!(tilde("/home/karlo/code/app"), "~/code/app");
        assert_eq!(tilde("/Users/k"), "~");
        assert_eq!(tilde("/root/x"), "~/x");
        assert_eq!(tilde("/rootless/x"), "/rootless/x");
        assert_eq!(tilde("/home/"), "/home/");
        assert_eq!(tilde("/srv/app"), "/srv/app");
        assert_eq!(short_label("abcdefghij234567"), "abcd…4567");
        assert_eq!(short_label("short"), "short");
    }

    #[test]
    fn the_agents_are_the_ones_signed_in_with_their_running_limits() {
        let usage = json!({
            "type": "usage",
            "agents": [
                { "agent": "claude", "name": "Claude Code", "signed_in": true, "plan": "Max",
                  "rows": [{ "label": "5h", "percent": 18, "detail": "in 3h" },
                           { "label": "7d", "percent": 42, "detail": null }] },
                { "agent": "droid", "name": "Droid", "signed_in": false, "note": "Sign in" },
            ],
        });
        assert_eq!(
            agents_of(&usage),
            [AgentRow {
                name: "Claude Code".into(),
                plan: "Max".into(),
                limits: vec![
                    ("5h".into(), 18, Some("in 3h".into())),
                    ("7d".into(), 42, None)
                ],
                problem: None,
            }]
        );
        assert!(agents_of(&json!({ "type": "usage" })).is_empty());
        // One with a sign-in and no limits to show is there by name, once.
        let mut more = usage.clone();
        more["signed_in"] = json!(["claude", "codex", "someday"]);
        let names: Vec<_> = agents_of(&more).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Claude Code", "Codex"]);
        assert_eq!(signed_in_of(&more), Some(SignInAgent::ALL.to_vec()));
        assert_eq!(signed_in_of(&usage), None);
        // Signed in, but its account can't be read: it says why.
        let broken = json!({ "agents": [
            { "name": "Droid", "signed_in": true, "plan": "", "rows": [], "tone": "danger",
              "note": "Droid's login was rejected." },
        ] });
        assert_eq!(
            agents_of(&broken)[0].problem.as_deref(),
            Some("Droid's login was rejected.")
        );
    }

    // ---- the setup of a cloud environment made in this session -------------

    const MADE: &str = "abcdefghijklmnop";

    fn made() -> Setup {
        Setup {
            label: Some(MADE.into()),
            ..Setup::making(Instant::now())
        }
    }

    fn seen<'a>(
        machine: Option<&'a CloudMachine>,
        online: bool,
        reach: Option<&'a Reach>,
    ) -> SetupSeen<'a> {
        SetupSeen {
            machine,
            online,
            reach,
            waking: false,
            ..Default::default()
        }
    }

    fn failed_at(steps: &[StepState; 4]) -> Option<(usize, &str)> {
        steps.iter().enumerate().find_map(|(i, s)| match s {
            StepState::Failed(why) => Some((i, why.as_str())),
            _ => None,
        })
    }

    #[test]
    fn a_setup_runs_its_steps_in_order_until_this_app_is_connected() {
        use StepState::*;
        // Asked for, no answer yet.
        let asked = Setup::making(Instant::now());
        assert_eq!(
            setup_steps(&asked, SetupSeen::default()),
            [Running, Waiting, Waiting, Waiting]
        );
        // In the list, the container not up yet.
        let starting = cloud(false, false, None);
        assert_eq!(
            setup_steps(&made(), seen(Some(&starting), false, None)),
            [Running, Waiting, Waiting, Waiting]
        );
        // Up, its server not at the relay yet.
        let up = cloud(true, false, None);
        assert_eq!(
            setup_steps(&made(), seen(Some(&up), false, None)),
            [Done, Running, Waiting, Waiting]
        );
        // Its server online, this app not connected yet.
        // Online before the service read the install's result: the
        // install stays open, so an error read late still shows on it.
        let installing = CloudMachine {
            installing: true,
            ..up.clone()
        };
        assert_eq!(
            setup_steps(&made(), seen(Some(&installing), true, None)),
            [Done, Running, Waiting, Waiting]
        );
        assert_eq!(
            setup_steps(&made(), seen(Some(&up), true, None)),
            [Done, Done, Running, Waiting]
        );
        assert_eq!(
            setup_steps(&made(), seen(Some(&up), true, Some(&Reach::Connecting))),
            [Done, Done, Running, Waiting]
        );
        assert_eq!(
            setup_steps(&made(), seen(Some(&up), true, Some(&Reach::Connected))),
            [Done, Done, Done, Asking]
        );
    }

    #[test]
    fn a_failed_step_names_its_reason_and_ends_the_list() {
        use StepState::*;
        // The request to make it failed.
        let refused = Setup {
            error: Some("the account has as many machines as its plan allows".into()),
            ..Setup::making(Instant::now())
        };
        assert_eq!(
            failed_at(&setup_steps(&refused, SetupSeen::default())),
            Some((0, "the account has as many machines as its plan allows"))
        );
        // The service kept that the container stopped in the install.
        let exited = CloudMachine {
            start_failed: Some(crate::cloud::StartFailed {
                step: "install".into(),
                reason: "exited".into(),
            }),
            ..cloud(false, false, None)
        };
        let steps = setup_steps(&made(), seen(Some(&exited), false, None));
        assert_eq!(steps[0], Done);
        assert_eq!(
            failed_at(&steps),
            Some((1, "The environment stopped during the install."))
        );
        assert!(!steps.contains(&Running));
        // It never came up.
        let never = CloudMachine {
            start_failed: Some(crate::cloud::StartFailed {
                step: "start".into(),
                reason: "not_up".into(),
            }),
            ..cloud(false, false, None)
        };
        assert_eq!(
            failed_at(&setup_steps(&made(), seen(Some(&never), false, None))),
            Some((0, "The environment did not start."))
        );
        // A wake under way tries it again: what the service kept is old.
        let waking = SetupSeen {
            waking: true,
            ..seen(Some(&never), false, None)
        };
        assert_eq!(
            setup_steps(&made(), waking),
            [Running, Waiting, Waiting, Waiting]
        );
        // The install's own error, read once the server answered.
        let broken = CloudMachine {
            update_error: Some("could not download arakun-server v1.2.3".into()),
            ..cloud(true, false, None)
        };
        assert_eq!(
            failed_at(&setup_steps(&made(), seen(Some(&broken), true, None))),
            Some((1, "could not download arakun-server v1.2.3"))
        );
        // The connection says why it failed.
        let up = cloud(true, false, None);
        let refused = Reach::Refused("This server was removed from the account.".into());
        assert_eq!(
            failed_at(&setup_steps(&made(), seen(Some(&up), true, Some(&refused)))),
            Some((2, "This server was removed from the account."))
        );
        // It ran, then stopped before the service said why.
        let mut ran = made();
        ran.since[1] = Some(Instant::now());
        assert_eq!(
            failed_at(&setup_steps(
                &ran,
                seen(Some(&starting_again()), false, None)
            )),
            Some((1, "The environment stopped before its setup was done."))
        );
    }

    fn starting_again() -> CloudMachine {
        cloud(false, false, None)
    }

    #[test]
    fn a_cloud_environment_not_listed_by_the_account_is_not_online() {
        let up = cloud(true, false, None);
        let state = |yours| ServersState {
            yours,
            cloud: CloudRow {
                state: CloudState::Ready {
                    machines: vec![up.clone()],
                    usage: None,
                },
                ..Default::default()
            },
            ..Default::default()
        };
        let other = MachineRow {
            label: "zzzzzzzzzzzzzzzz".into(),
            name: "Other".into(),
            online: true,
            last_seen: 0,
        };
        let s = state(YourServers::Listed(vec![other.clone()]));
        let got = setup_seen(&s, &made());
        assert!(!got.online);
        assert_eq!(setup_steps(&made(), got)[1], StepState::Running);
        let ours = MachineRow {
            label: MADE.into(),
            ..other
        };
        let s = state(YourServers::Listed(vec![ours]));
        assert!(setup_seen(&s, &made()).online);
        // A machine from a service from before the setup's fields.
        let old: CloudMachine = serde_json::from_value(json!({
            "label": MADE, "name": "Cloud", "running": true
        }))
        .unwrap();
        assert_eq!(
            setup_steps(&made(), seen(Some(&old), false, None))[1],
            StepState::Running
        );
    }

    #[test]
    fn a_setup_is_asked_about_until_connected_and_then_ends() {
        let up = cloud(true, false, None);
        let mut state = ServersState {
            yours: YourServers::Listed(vec![MachineRow {
                label: MADE.into(),
                name: "Cloud".into(),
                online: true,
                last_seen: 0,
            }]),
            cloud: CloudRow {
                state: CloudState::Ready {
                    machines: vec![up],
                    usage: None,
                },
                setups: vec![made()],
                ..Default::default()
            },
            ..Default::default()
        };
        let now = Instant::now();
        // Running, not connected: still due, and the connect step is timed.
        assert!(setup_running(&state));
        assert!(track_setups(&mut state, now));
        assert_eq!(state.cloud.setups[0].since[2], Some(now));
        assert!(!state.cloud.setups[0].over);
        state.servers = vec![ServerRow {
            label: Some(MADE.into()),
            ..server("s", "Cloud", Reach::Connected)
        }];
        // Connected: the sign-in asks the person, which is not asked about
        // again; the setup ends once they choose.
        assert!(!track_setups(&mut state, now));
        assert!(!state.cloud.setups[0].over);
        state.cloud.setups[0].skipped = true;
        assert!(!track_setups(&mut state, now));
        assert!(state.cloud.setups[0].over);
        // Nothing runs: the card is not drawn again for a clock.
        assert!(!setup_running(&state));
        // A failed setup is not asked about again either.
        let mut failed = state.clone();
        failed.cloud.setups = vec![Setup {
            error: Some("no".into()),
            ..Setup::making(now)
        }];
        assert!(!track_setups(&mut failed, now));
        assert!(!failed.cloud.setups[0].over);
    }

    #[test]
    fn a_running_step_shows_its_time_and_says_when_it_takes_longer_than_usual() {
        let t0 = Instant::now();
        let setup = Setup::making(t0);
        let steps = setup_steps(&setup, SetupSeen::default());
        let at = |secs| setup_lines(&setup, &steps, t0 + Duration::from_secs(secs));
        let early = at(12);
        assert_eq!(early[0].step, SetupStep::Start);
        assert_eq!(early[0].elapsed, Some(Duration::from_secs(12)));
        assert!(!early[0].slow);
        // The time grows from one draw to the next.
        assert_eq!(at(42)[0].elapsed, Some(Duration::from_secs(42)));
        assert_eq!(step_clock(Duration::from_secs(42)), "0:42");
        assert_eq!(step_clock(Duration::from_secs(125)), "2:05");
        // Past its usual time.
        assert!(at(61)[0].slow);
        // Only the running step has a time.
        assert!(early[1..].iter().all(|l| l.elapsed.is_none() && !l.slow));
        assert!(SetupStep::Install.usual() > Duration::from_secs(120));
    }

    #[test]
    fn a_failed_step_offers_one_way_on() {
        let none = SetupSeen::default();
        // A request that failed is made again.
        let refused = Setup {
            error: Some("no".into()),
            ..Setup::making(Instant::now())
        };
        let steps = setup_steps(&refused, none);
        assert_eq!(
            setup_action(&refused, none, &steps),
            Some(SetupAction::MakeAgain)
        );
        // A start that failed is woken: it starts over from the image.
        let never = CloudMachine {
            start_failed: Some(crate::cloud::StartFailed {
                step: "start".into(),
                reason: "not_up".into(),
            }),
            ..cloud(false, false, None)
        };
        let s = seen(Some(&never), false, None);
        let steps = setup_steps(&made(), s);
        assert_eq!(setup_action(&made(), s, &steps), Some(SetupAction::Wake));
        // A failed connection is tried again, not the start.
        let up = cloud(true, false, None);
        let away = Reach::Away("The relay did not answer.".into());
        let s = seen(Some(&up), true, Some(&away));
        let steps = setup_steps(&made(), s);
        assert_eq!(
            setup_action(&made(), s, &steps),
            Some(SetupAction::Reconnect)
        );
        // An install that failed on an environment still up: Stop and
        // Remove are on the card, a wake would do nothing.
        let broken = CloudMachine {
            update_error: Some("could not install it".into()),
            ..cloud(true, false, None)
        };
        let s = seen(Some(&broken), true, None);
        let steps = setup_steps(&made(), s);
        assert_eq!(setup_action(&made(), s, &steps), None);
        // Nothing failed, nothing offered.
        let s = seen(Some(&up), false, None);
        let steps = setup_steps(&made(), s);
        assert_eq!(setup_action(&made(), s, &steps), None);
    }

    // ---- the sign-in step ---------------------------------------------------

    fn place(path: &str) -> PlaceRow {
        PlaceRow {
            path: path.into(),
            project: "work".into(),
            branch: String::new(),
            agent: "claude".into(),
            repo: String::new(),
            origin: String::new(),
            sandbox: None,
        }
    }

    /// A state where the environment `made()` follows runs, its server is
    /// online, and this app's connection to it is `reach`, with `places`.
    fn connected_state(reach: Reach, places: Vec<PlaceRow>) -> ServersState {
        ServersState {
            servers: vec![ServerRow {
                label: Some(MADE.into()),
                places,
                ..server("s", "Cloud", reach)
            }],
            yours: YourServers::Listed(vec![MachineRow {
                label: MADE.into(),
                name: "Cloud".into(),
                online: true,
                last_seen: 0,
            }]),
            cloud: CloudRow {
                state: CloudState::Ready {
                    machines: vec![cloud(true, false, None)],
                    usage: None,
                },
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn the_keychain_shows_in_a_setup_and_holds_nothing_up() {
        let row = |name: &str, taken_back| KeyRow {
            id: Some(name.into()),
            name: name.into(),
            variable: String::new(),
            hosts: "api.example.com".into(),
            taken_back,
        };
        let keys = |state| Keys {
            state,
            unlocked: state == KeysState::Unlocked,
            rows: vec![row("Anthropic API key", false), row("Sentry", true)],
            busy: false,
            offline: false,
            failed: None,
        };
        let state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        let steps = setup_steps(&made(), setup_seen(&state, &made()));
        let line = |k: &Keys| keychain_line(&steps, Some(k)).map(|l| (l.state, l.note));
        assert_eq!(
            line(&keys(KeysState::Unlocked)),
            Some((StepState::Done, Some("Anthropic API key".into())))
        );
        let locked = keys(KeysState::Locked);
        assert_eq!(line(&locked), Some((StepState::Running, None)));
        let failed = Keys {
            failed: Some("no".into()),
            ..locked.clone()
        };
        assert_eq!(line(&failed), Some((StepState::Failed("no".into()), None)));
        // The sign-in asks all the same.
        assert_eq!(steps[3], StepState::Asking);
        // It waits for the server, and is left out where a person has to act.
        let early = setup_steps(&made(), SetupSeen::default());
        let waits = keychain_line(&early, Some(&locked)).unwrap();
        assert_eq!(waits.state, StepState::Waiting);
        assert_eq!(line(&keys(KeysState::New)), None);
        assert_eq!(keychain_line(&steps, None), None);
    }

    #[test]
    fn github_is_asked_for_before_the_sign_in_and_only_where_it_can_be_connected() {
        let mut state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        let at = |state: &ServersState, setup: &Setup| {
            let seen = setup_seen(state, setup);
            let steps = setup_steps(setup, seen);
            let line = github_line(setup, &steps, seen.github);
            (line.map(|l| l.state), steps[3].clone())
        };
        // A service without the app: no step, and the sign-in asks.
        assert_eq!(at(&state, &made()), (None, StepState::Asking));
        state.cloud.github = Some(false);
        // An agent signed in there does not end the setup before GitHub.
        state.servers[0].signed_in = Some(vec![SignInAgent::Claude]);
        assert_eq!(
            at(&state, &made()),
            (Some(StepState::Asking), StepState::Waiting)
        );
        state.servers[0].signed_in = Some(vec![]);
        // Connected, on any computer of the account: done by itself.
        state.cloud.github = Some(true);
        assert_eq!(
            at(&state, &made()),
            (Some(StepState::Done), StepState::Asking)
        );
        // Skipped: it says so, and the sign-in asks.
        state.cloud.github = Some(false);
        let skipped = Setup {
            github_skipped: true,
            ..made()
        };
        assert_eq!(
            at(&state, &skipped),
            (Some(StepState::Waiting), StepState::Asking)
        );
        let steps = setup_steps(&skipped, setup_seen(&state, &skipped));
        assert!(
            github_line(&skipped, &steps, Some(false))
                .unwrap()
                .note
                .is_some()
        );
        // Not before this app is connected to the environment.
        let early = setup_steps(&made(), SetupSeen::default());
        let line = github_line(&made(), &early, Some(false)).unwrap();
        assert_eq!((line.state, line.note), (StepState::Waiting, None));
    }

    #[test]
    fn the_account_is_asked_again_while_the_person_is_at_github() {
        let mut state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        state.cloud.github = Some(false);
        state.cloud.setups = vec![made()];
        let now = Instant::now();
        // It asks the person, who did not go there yet.
        assert!(!track_setups(&mut state, now));
        state.cloud.setups[0].github_opened = Some(now);
        assert!(track_setups(&mut state, now));
        // Not for ever, and not once it is connected or skipped.
        assert!(!track_setups(&mut state, now + GITHUB_WAIT));
        state.cloud.github = Some(true);
        assert!(!track_setups(&mut state, now));
        state.cloud.github = Some(false);
        state.cloud.setups[0].github_skipped = true;
        assert!(!track_setups(&mut state, now));
    }

    fn both() -> Option<SignInOffer> {
        Some(SignInOffer::Agents(SignInAgent::ALL.to_vec()))
    }

    /// How the setup `made()` ends in `state`: its closing line and what is
    /// still offered, or `None` while it goes on.
    fn ended(state: &mut ServersState, setup: Setup) -> Option<(String, Option<SignInOffer>)> {
        state.cloud.setups = vec![setup];
        track_setups(state, Instant::now());
        let setup = &state.cloud.setups[0];
        let seen = setup_seen(state, setup);
        let offer = sign_in_offer(&setup_steps(setup, seen), seen);
        Some((sign_in_closing_line(setup, seen)?, offer))
    }

    #[test]
    fn an_agent_signed_in_there_ends_setup_and_is_not_offered() {
        use SignInAgent::*;
        let mut state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        state.servers[0].signed_in = Some(vec![]);
        assert_eq!(ended(&mut state, made()), None);
        state.servers[0].signed_in = Some(vec![Claude]);
        let codex = Some(SignInOffer::Agents(vec![Codex]));
        let claude_done = "Setup is done. Claude is signed in.".to_string();
        assert_eq!(
            ended(&mut state, made()),
            Some((claude_done, codex.clone()))
        );
        // Its terminal opened, and it is not signed in yet.
        let opened = Setup {
            opened: vec![Codex],
            ..made()
        };
        let finish = "Setup is done. Finish signing in to Codex in the terminal.".to_string();
        assert_eq!(ended(&mut state, opened.clone()), Some((finish, codex)));
        state.servers[0].signed_in = Some(vec![Claude, Codex]);
        let done = "Setup is done. Claude and Codex are signed in.".to_string();
        assert_eq!(ended(&mut state, opened), Some((done, None)));
    }

    #[test]
    fn a_key_from_the_keychain_stands_in_for_a_sign_in() {
        use SignInAgent::*;
        let mut state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        let mut keys = Keys {
            state: KeysState::Unlocked,
            unlocked: true,
            rows: vec![KeyRow {
                id: None,
                name: "Anthropic API key".into(),
                variable: "ANTHROPIC_API_KEY".into(),
                hosts: "api.anthropic.com".into(),
                taken_back: false,
            }],
            busy: false,
            offline: false,
            failed: None,
        };
        let mut with = |keys: &Keys| {
            state.cloud.keys = [(MADE.to_string(), keys.clone())].into();
            ended(&mut state, made())
        };
        let line = "Setup is done. Claude uses the API key from your keychain.".to_string();
        let codex = Some(SignInOffer::Agents(vec![Codex]));
        assert_eq!(with(&keys), Some((line, codex)));
        // Not there yet, taken back, or another agent's: the step asks.
        keys.unlocked = false;
        assert_eq!(with(&keys), None);
        keys.unlocked = true;
        keys.rows[0].taken_back = true;
        assert_eq!(with(&keys), None);
        keys.rows[0].taken_back = false;
        keys.rows[0].variable = "STRIPE_API_KEY".into();
        assert_eq!(with(&keys), None);
    }

    #[test]
    fn the_last_step_asks_to_sign_an_agent_in_once_connected() {
        let state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        let seen = setup_seen(&state, &made());
        assert!(seen.work);
        let steps = setup_steps(&made(), seen);
        assert_eq!(steps[3], StepState::Asking);
        assert_eq!(sign_in_offer(&steps, seen), both());
        // Not connected: the step is not offered.
        let away = connected_state(Reach::Connecting, vec![place(CLOUD_WORK)]);
        let seen = setup_seen(&away, &made());
        let steps = setup_steps(&made(), seen);
        assert_eq!(steps[3], StepState::Waiting);
        assert_eq!(sign_in_offer(&steps, seen), None);
        // No folder for sessions yet: it says so, and opens no terminal.
        let bare = connected_state(Reach::Connected, vec![place("/home/agent")]);
        let seen = setup_seen(&bare, &made());
        let steps = setup_steps(&made(), seen);
        assert_eq!(sign_in_offer(&steps, seen), Some(SignInOffer::NoFolder));
    }

    #[test]
    fn a_skip_ends_setup_saying_no_agent_is_signed_in_and_still_offers_both() {
        let mut state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        let skipped = Setup {
            skipped: true,
            ..made()
        };
        state.cloud.setups = vec![skipped];
        track_setups(&mut state, Instant::now());
        let setup = &state.cloud.setups[0];
        assert!(setup.over);
        assert!(setup.opened.is_empty());
        assert_eq!(
            sign_in_closing_line(setup, setup_seen(&state, setup)).as_deref(),
            Some("Setup is done. No agent is signed in. A session there will offer the sign-in.")
        );
        // Both agents are still offered after it.
        let seen = setup_seen(&state, setup);
        let steps = setup_steps(setup, seen);
        assert_eq!(steps[3], StepState::Done);
        assert_eq!(sign_in_offer(&steps, seen), both());
    }

    #[test]
    fn a_sign_in_terminal_ends_setup_saying_to_finish_there() {
        let mut state = connected_state(Reach::Connected, vec![place(CLOUD_WORK)]);
        state.cloud.setups = vec![Setup {
            opened: vec![SignInAgent::Codex, SignInAgent::Claude],
            ..made()
        }];
        track_setups(&mut state, Instant::now());
        let setup = &state.cloud.setups[0];
        assert!(setup.over);
        // The last one opened.
        assert_eq!(
            sign_in_closing_line(setup, setup_seen(&state, setup)).as_deref(),
            Some("Setup is done. Finish signing in to Claude in the terminal.")
        );
        // A setup under way has no closing line yet.
        assert_eq!(sign_in_closing_line(&made(), SetupSeen::default()), None);
        assert_eq!(SignInAgent::Claude.line(), "claude /login");
        assert_eq!(SignInAgent::Codex.line(), "codex login");
    }
}
