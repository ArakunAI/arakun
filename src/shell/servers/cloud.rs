//! The account's cloud environments in the Computers tab: `arakun-server` in
//! a container Arakun runs, which keeps working with the computer off. They
//! run on CPU Arakun pays for, so an account asks for access first and the
//! operator grants it by hand. With access, the tab lists them by name, makes
//! another while the plan has room (3 on the free plan), wakes, stops and
//! removes each, and says how many hours they have left this month together
//! and why one stopped. Once one runs, it is in the list as one of the
//! account's servers, and is reached like any other. One made in this app
//! session shows the steps of its setup until this app is connected to it,
//! then asks to sign an agent in there, in a terminal, or to skip it.

use super::unlock::Given;
use super::*;
use crate::agent::AgentPlace;
use crate::cloud::{self, CloudAct};
use crate::keychain_store::Environment;
use crate::servers_view::{
    CLOUD_WORK, CloudCall, CloudDo, CloudFailed, CloudMore, CloudRow, CloudSetting, CloudState,
    ServersState, Setup, SignInAgent,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How soon to ask again while a new environment starts, or a wake or a
/// stop is not in the list yet.
const STARTING_POLL: Duration = Duration::from_secs(10);

/// How often a server is asked whether the agent with an open sign-in
/// terminal is signed in, and for how long after the terminal opened.
const SIGN_IN_POLL: Duration = Duration::from_secs(5);
const SIGN_IN_WAIT: Duration = Duration::from_secs(10 * 60);

/// How long a wake or a stop whose call gave up without an answer is waited
/// for before its error shows. The service keeps at it after the app stops
/// waiting: a wake restores the disk and updates the server first.
const UNANSWERED_WAIT: Duration = Duration::from_secs(10 * 60);

/// How long a wake or a stop the service answered is waited for in the list.
const ANSWERED_WAIT: Duration = Duration::from_secs(30);

/// What the account said: its environments, the rest of each by its label,
/// and `CloudRow::github`.
type CloudRead = (CloudState, BTreeMap<String, CloudMore>, Option<bool>);

/// The cloud environments, as last asked.
#[derive(Default)]
pub(in crate::shell) struct Cloud {
    /// The service and session it was asked with; an answer for another one
    /// is dropped.
    pub(super) asked: Option<(String, String)>,
    pub(super) row: CloudRow,
    /// Wakes and stops whose call is over but which the list does not show
    /// yet.
    pending: Vec<Pending>,
    /// A setup still has a step under way, as last drawn.
    setting_up: bool,
    /// What this app gave each environment from the keychain.
    pub(super) given: BTreeMap<String, Given>,
    _task: Option<Task<()>>,
    _poll: Option<Task<()>>,
    /// Asks the servers with an open sign-in terminal how it went.
    _signing_in: Option<Task<()>>,
}

/// A wake or a stop whose call is over, waited for in the list. Its card
/// keeps saying Waking… or Stopping… meanwhile.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    label: String,
    act: CloudAct,
    until: Instant,
    /// Why the call gave up, shown only if the list never shows it done.
    error: Option<String>,
}

/// Whether a new environment is still on its first start, which the
/// service does in the background.
fn starting(state: &CloudState) -> bool {
    matches!(state, CloudState::Ready { machines, .. }
        if machines.iter().any(|m| !m.running && !m.snapshot && !m.disk_gone && m.stopped.is_none()))
}

/// Whether the account shows the wake or the stop done: awake, asleep, or
/// gone from the list.
fn shown(state: &CloudState, label: &str, act: CloudAct) -> bool {
    let CloudState::Ready { machines, .. } = state else {
        return true;
    };
    machines
        .iter()
        .find(|m| m.label == label)
        .is_none_or(|m| match act {
            CloudAct::Wake => m.running,
            CloudAct::Sleep => !m.running,
            CloudAct::Remove => true,
        })
}

/// Takes in the end of a call. A wake or a stop that the service answered,
/// or that gave up without an answer, is waited for in the list: the service
/// may still be doing it. Any other call is done, with its error shown.
fn called(
    row: &mut CloudRow,
    pending: &mut Vec<Pending>,
    call: CloudCall,
    done: Result<(), cloud::Error>,
    now: Instant,
) {
    if let CloudCall::Act { label, act } = &call
        && matches!(act, CloudAct::Wake | CloudAct::Sleep)
    {
        let wait = match &done {
            Ok(()) => Some((ANSWERED_WAIT, None)),
            Err(e @ cloud::Error::Unreachable(_)) => Some((UNANSWERED_WAIT, Some(e.to_string()))),
            Err(_) => None,
        };
        if let Some((wait, error)) = wait {
            pending.push(Pending {
                label: label.clone(),
                act: *act,
                until: now + wait,
                error,
            });
            return;
        }
    }
    row.calls.retain(|c| *c != call);
    match done {
        // Its setup goes with it.
        Ok(()) => {
            if let CloudCall::Act {
                label,
                act: CloudAct::Remove,
            } = &call
            {
                row.setups.retain(|s| s.label.as_ref() != Some(label));
            }
        }
        Err(e) => row.error = Some(e.to_string()),
    }
}

/// Drops the wakes and stops the list now shows done, and those waited for
/// too long, whose error then shows. Their cards take calls again. Says
/// whether a wake is now shown done: the environment joins the list of
/// servers, which is then asked again.
fn settle(row: &mut CloudRow, pending: &mut Vec<Pending>, now: Instant) -> bool {
    let mut woke = false;
    pending.retain(|p| {
        let done = shown(&row.state, &p.label, p.act);
        if !done && now < p.until {
            return true;
        }
        woke |= done && p.act == CloudAct::Wake;
        row.calls.retain(
            |c| !matches!(c, CloudCall::Act { label, act } if *label == p.label && *act == p.act),
        );
        if !done && let Some(e) = &p.error {
            row.error = Some(e.clone());
        }
        false
    });
    woke
}

/// Takes in the answer to a request to make an environment: the setup that
/// waited on it follows the environment it made, or says why none was.
fn made(row: &mut CloudRow, done: Result<Option<String>, cloud::Error>) {
    row.calls.retain(|c| *c != CloudCall::Make);
    let Some(setup) = row
        .setups
        .iter_mut()
        .find(|s| s.label.is_none() && s.error.is_none())
    else {
        return;
    };
    match done {
        Ok(label) => setup.label = label,
        Err(e) => setup.error = Some(e.to_string()),
    }
}

/// Starts following a request to make an environment, in place of one
/// that failed.
/// `from` is the environment whose checkpoint it starts with, if any.
fn make_asked(row: &mut CloudRow, from: Option<String>, now: Instant) {
    row.setups.retain(|s| s.label.is_some());
    row.setups.push(Setup {
        from,
        ..Setup::making(now)
    });
    // It may have been removed on GitHub since the last one.
    row.github = None;
}

/// Starts the setup of `label` over, for a wake that tries its start again.
fn wake_asked(row: &mut CloudRow, label: &str, now: Instant) {
    if let Some(setup) = row
        .setups
        .iter_mut()
        .find(|s| !s.over && s.label.as_deref() == Some(label))
    {
        *setup = Setup {
            label: setup.label.take(),
            from: setup.from.take(),
            ..Setup::making(now)
        };
    }
}

/// The setup of `label`, ended or not.
fn setup_of<'a>(row: &'a mut CloudRow, label: &str) -> Option<&'a mut Setup> {
    row.setups
        .iter_mut()
        .find(|s| s.label.as_deref() == Some(label))
}

/// Whether the account is asked if GitHub is connected: while a setup has not
/// heard yet, and while the person is at GitHub's page.
fn asks_github(row: &CloudRow, now: Instant) -> bool {
    match row.github {
        Some(true) => false,
        Some(false) => row.setups.iter().any(|s| s.at_github(now)),
        None => row.setups.iter().any(|s| !s.over && s.error.is_none()),
    }
}

/// The person skipped the sign-in: the setup ends, saying no agent is
/// signed in.
fn sign_in_skipped(row: &mut CloudRow, label: &str) {
    if let Some(setup) = setup_of(row, label) {
        setup.skipped = true;
    }
}

/// A sign-in terminal opened for `agent`: the setup ends, saying to finish
/// there until the server says the agent is signed in.
fn sign_in_opened(row: &mut CloudRow, label: &str, agent: SignInAgent) {
    if let Some(setup) = setup_of(row, label) {
        setup.opened.retain(|a| *a != agent);
        setup.opened.push(agent);
    }
}

/// Whether a sign-in terminal opened on `label` waits for its agent, on a
/// server that says which ones are signed in.
fn signing_in(row: &CloudRow, label: &str, signed_in: Option<&[SignInAgent]>) -> bool {
    let opened = row
        .setups
        .iter()
        .filter(|s| s.label.as_deref() == Some(label))
        .flat_map(|s| &s.opened);
    signed_in.is_some_and(|there| opened.into_iter().any(|a| !there.contains(a)))
}

/// Where the sign-in terminal of the server `server` opens: the folder the
/// cloud environment adds for sessions.
fn sign_in_env(server: &str) -> PathBuf {
    Remote::env_path(server, CLOUD_WORK)
}

/// The relay labels of the account's cloud environments, once known.
fn labels(state: &CloudState) -> Vec<String> {
    match state {
        CloudState::Ready { machines, .. } => machines.iter().map(|m| m.label.clone()).collect(),
        _ => Vec::new(),
    }
}

/// Where an agent on the server with this label is. `answered` is whether the
/// account has said which environments it has.
fn place_of(label: Option<&str>, state: &CloudState, answered: bool) -> AgentPlace {
    let Some(label) = label else {
        return AgentPlace::Own;
    };
    let machines = match state {
        CloudState::Ready { machines, .. } => machines.as_slice(),
        _ if answered => &[],
        _ => return AgentPlace::Unknown,
    };
    match machines.iter().find(|m| m.label == label) {
        Some(m) => AgentPlace::Cloud {
            label: label.to_string(),
            name: m.name.clone(),
        },
        None => AgentPlace::Own,
    }
}

impl ServersLink {
    /// Where the agents of the server `id` are.
    pub(super) fn agent_place(&self, id: &str) -> AgentPlace {
        let label = self.saved.iter().find(|s| s.id == id);
        let label = label.and_then(|s| s.label());
        let cloud = &self.cloud;
        let answered = cloud.asked.is_some() && cloud._task.is_none() && cloud.row.error.is_none();
        place_of(label, &cloud.row.state, answered)
    }
}

/// What the account says now: where its request stands, or, with access,
/// its environments and this month's hours. Hidden where the service has
/// none set up.
fn read(base: &str, token: &str) -> Result<CloudState, cloud::Error> {
    // The fixture's session is made up: the service would answer 401.
    if crate::arakun_teams::fixture().is_some() {
        return Ok(fixture());
    }
    let access = cloud::cloud_access(base, token)?;
    // Granted without GitHub (unlinked since, or granted by hand): the
    // environment won't start, so the tab offers the link instead.
    if access.status != "granted" || !access.github {
        return Ok(CloudState::Ask(access));
    }
    let Some(list) = cloud::cloud_machines(base, token)? else {
        return Ok(CloudState::Hidden);
    };
    // The hours are a line under it; the environment shows without them.
    let usage = cloud::cloud_usage(base, token).ok();
    Ok(CloudState::Ready {
        machines: list,
        usage,
    })
}

/// Whether GitHub is connected. `known` stays where the service could not say.
fn read_github(base: &str, token: &str, known: Option<bool>) -> Option<bool> {
    if crate::arakun_teams::fixture().is_some() {
        let at = FIXTURE_GITHUB.load(Ordering::Relaxed);
        let gone = Duration::from_millis(fixture_clock().saturating_sub(at));
        return Some(at > 0 && gone >= FIXTURE_AT_GITHUB);
    }
    cloud::cloud_github(base, token).unwrap_or(known)
}

/// What each environment's page shows besides its state. Where the service
/// could not be asked, what was known stays.
fn read_more(
    base: &str,
    token: &str,
    labels: &[String],
    known: &BTreeMap<String, CloudMore>,
) -> BTreeMap<String, CloudMore> {
    if crate::arakun_teams::fixture().is_some() {
        return labels
            .iter()
            .map(|l| {
                let more = CloudMore {
                    keychain: Some(crate::keychain_store::pretend_environment(l)),
                    ..known.get(l).cloned().unwrap_or_else(|| fixture_more(l))
                };
                (l.clone(), more)
            })
            .collect();
    }
    std::thread::scope(|scope| {
        let asked: Vec<_> = labels
            .iter()
            .map(|label| {
                (
                    label,
                    scope.spawn(move || cloud::cloud_checkpoints(base, token, label)),
                    scope.spawn(move || cloud::cloud_hosts(base, token, label)),
                    scope.spawn(move || cloud::cloud_keychain(base, token, label)),
                )
            })
            .collect();
        asked
            .into_iter()
            .map(|(label, checkpoints, hosts, keychain)| {
                let known = known.get(label).cloned().unwrap_or_default();
                let more = CloudMore {
                    checkpoints: match checkpoints.join() {
                        Ok(Ok(list)) => list,
                        _ => known.checkpoints,
                    },
                    hosts: match hosts.join() {
                        Ok(Ok(hosts)) => hosts,
                        _ => known.hosts,
                    },
                    keychain: match keychain.join() {
                        Ok(Ok(keychain)) => keychain,
                        _ => known.keychain,
                    },
                };
                (label.clone(), more)
            })
            .collect()
    })
}

/// Does what a card on an environment's page asked for. The answer is the
/// link to open, for a preview.
fn do_it(
    base: &str,
    token: &str,
    label: &str,
    what: &CloudDo,
) -> Result<Option<String>, cloud::Error> {
    match what {
        CloudDo::Preview(port) => cloud::cloud_preview(base, token, label, *port).map(Some),
        CloudDo::Save(name) => {
            cloud::save_cloud_checkpoint(base, token, label, name).map(|()| None)
        }
        CloudDo::Restore(id) => {
            cloud::restore_cloud_checkpoint(base, token, label, id).map(|()| None)
        }
        CloudDo::RemoveCheckpoint(id) => {
            cloud::remove_cloud_checkpoint(base, token, label, id).map(|()| None)
        }
        CloudDo::Hosts(hosts) => {
            cloud::set_cloud_hosts(base, token, label, hosts.as_deref()).map(|_| None)
        }
    }
}

/// The page of the fixture's awake environment has two checkpoints and a
/// list of hosts; the others have neither.
fn fixture_more(label: &str) -> CloudMore {
    let now = crate::model::unix_now();
    let point = |id: &str, name: Option<&str>, ago: u64, size: u64| cloud::CloudCheckpoint {
        id: id.into(),
        name: name.map(str::to_string),
        at: now.saturating_sub(ago) * 1000,
        size,
    };
    let awake = label == "cloudcloudcloud3";
    CloudMore {
        checkpoints: Some(cloud::CloudCheckpoints {
            checkpoints: if awake {
                vec![
                    point("1", Some("Before the refactor"), 2 * 3600, 76_546_048), // l10n: made up
                    point("2", Some("Login works"), 26 * 3600, 74_448_896),        // l10n: made up
                    point("3", None, 1800, 74_448_896),
                ]
            } else {
                Vec::new()
            },
            max: 5,
        }),
        hosts: Some(cloud::CloudHosts {
            hosts: awake.then(|| vec!["api.stripe.com".into(), "*.example.com".into()]),
        }),
        keychain: None,
    }
}

/// Adds the checkpoint the fixture's environment was asked to keep.
fn fixture_save(more: &mut CloudMore, name: &str) {
    if let Some(list) = &mut more.checkpoints {
        list.checkpoints.push(cloud::CloudCheckpoint {
            id: format!("saved-{}", crate::model::unix_now()),
            name: Some(name.to_string()),
            at: crate::model::unix_now() * 1000,
            size: 76_546_048,
        });
    }
}

/// Shows a change the service took before the account is asked again: the
/// next change of the hosts starts from the list shown.
fn changed(more: &mut CloudMore, what: &CloudDo) {
    match what {
        CloudDo::Preview(_) | CloudDo::Save(_) | CloudDo::Restore(_) => {}
        CloudDo::RemoveCheckpoint(id) => {
            if let Some(list) = &mut more.checkpoints {
                list.checkpoints.retain(|c| c.id != *id);
            }
        }
        CloudDo::Hosts(hosts) => {
            more.hosts = Some(cloud::CloudHosts {
                hosts: hosts.clone(),
            });
        }
    }
}

/// The label of the environment the fixture's account makes.
pub(super) const FIXTURE_LABEL: &str = "cloudcloudcloud4";

/// How long after it was made the fixture's new environment runs, and its
/// server is online, so each step of its setup can be seen.
const FIXTURE_RUNNING: Duration = Duration::from_secs(20);
pub(super) const FIXTURE_ONLINE: Duration = Duration::from_secs(40);

/// When the fixture's account made its third environment, in milliseconds
/// since this run's fixture clock started; 0 before it did.
static FIXTURE_MADE: AtomicU64 = AtomicU64::new(0);

/// When the fixture's person went to GitHub, on the same clock, and how long
/// they are there.
static FIXTURE_GITHUB: AtomicU64 = AtomicU64::new(0);
const FIXTURE_AT_GITHUB: Duration = Duration::from_secs(8);

fn fixture_clock() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// How long ago the fixture's account made its third environment.
pub(super) fn fixture_made_for() -> Option<Duration> {
    let at = FIXTURE_MADE.load(Ordering::Relaxed);
    (at > 0).then(|| Duration::from_millis(fixture_clock().saturating_sub(at)))
}

/// Made-up environments for the test fixture: one stopped at the task cap
/// and one awake, of the free plan's three, and the third once made.
fn fixture() -> CloudState {
    let made = fixture_made_for().map(|t| cloud::CloudMachine {
        label: FIXTURE_LABEL.into(),
        name: "Cloud 3".into(),
        running: t >= FIXTURE_RUNNING,
        snapshot: false,
        stopped: None,
        ..fixture_machine(Some(120), true)
    });
    CloudState::Ready {
        machines: [
            fixture_machine(Some(120), true),
            cloud::CloudMachine {
                label: "cloudcloudcloud3".into(),
                name: "Cloud 2".into(),
                running: true,
                stopped: None,
                running_size: Some(cloud::CloudSize::Standard),
                ..fixture_machine(Some(240), false)
            },
        ]
        .into_iter()
        .chain(made)
        .map(|m| cloud::CloudMachine {
            keychain: Some(crate::keychain_store::pretend_environment(&m.label).state),
            ..m
        })
        .collect(),
        usage: Some(cloud::CloudUsage {
            allowance_ms: 20 * 3_600_000,
            left_ms: 13 * 3_600_000 + 1_800_000,
            task_cap_ms: 2 * 3_600_000,
            max_machines: Some(3),
            stopped: None,
            message: None,
        }),
    }
}

/// The fixture's environment with a run limit, as the service answers it.
fn fixture_machine(minutes: Option<u32>, plan: bool) -> cloud::CloudMachine {
    cloud::CloudMachine {
        label: "cloudcloudcloud2".into(),
        name: "Cloud".into(),
        running: false,
        snapshot: true,
        disk_gone: false,
        stopped: Some("task_cap".into()),
        run_limit_minutes: Some(minutes),
        run_limit_default: plan,
        size: Some(cloud::CloudSize::Standard),
        running_size: None,
        update_error: None,
        start_failed: None,
        installing: false,
        keychain: Some(cloud::Lock::Locked),
    }
}

/// What the fixture answers to a change of a setting: the environment asked
/// about with it, or the first one when it is not shown.
fn fixture_answer(shown: Option<cloud::CloudMachine>, to: CloudSetting) -> cloud::CloudMachine {
    let machine = shown.unwrap_or_else(|| fixture_machine(Some(120), true));
    match to {
        CloudSetting::RunLimit(minutes) => cloud::CloudMachine {
            run_limit_minutes: Some(minutes),
            run_limit_default: false,
            ..machine
        },
        CloudSetting::Size(size) => cloud::CloudMachine {
            size: Some(size),
            ..machine
        },
    }
}

/// Puts the environment the service answered in place of the one with its
/// label, keeping the others and the hours: it has its new setting.
fn answered(state: &mut CloudState, answer: cloud::CloudMachine) {
    if let CloudState::Ready { machines, .. } = state
        && let Some(m) = machines.iter_mut().find(|m| m.label == answer.label)
    {
        *m = answer;
    }
}

impl Shell {
    pub(in crate::shell) fn servers_cloud_row(&self) -> CloudRow {
        self.servers
            .as_ref()
            .map(|l| l.cloud.row.clone())
            .unwrap_or_default()
    }

    /// The labels of the account's cloud environments, once they are known.
    pub(in crate::shell) fn servers_cloud_labels(&self) -> Vec<String> {
        self.servers
            .as_ref()
            .map(|l| labels(&l.cloud.row.state))
            .unwrap_or_default()
    }

    /// Asks the account about its cloud environments, when signed in.
    pub(in crate::shell) fn servers_ask_cloud(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = self.teams.read(cx).session();
        let Some(link) = &mut self.servers else {
            return;
        };
        let cloud = &mut link.cloud;
        if cloud.asked != session {
            cloud.row = CloudRow::default();
            cloud.pending.clear();
            cloud.given.clear();
        }
        cloud.asked = session.clone();
        cloud._poll = None;
        let Some((base, token)) = session else {
            cloud._task = None;
            return;
        };
        let asked = (base.clone(), token.clone());
        let known = cloud.row.more.clone();
        let github = cloud.row.github;
        let ask_github = asks_github(&cloud.row, Instant::now());
        cloud._task = Some(cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let state = read(&base, &token)?;
                    let more = read_more(&base, &token, &labels(&state), &known);
                    let github = if ask_github {
                        read_github(&base, &token, github)
                    } else {
                        github
                    };
                    Ok((state, more, github))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.servers_cloud_read(asked, read, window, cx)
            });
        }));
    }

    /// Asks again after an answer that did not come. One under way stays.
    pub(in crate::shell) fn servers_ask_cloud_again(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .servers
            .as_ref()
            .is_some_and(|l| l.cloud._task.is_none())
        {
            self.servers_ask_cloud(window, cx);
        }
    }

    fn servers_cloud_read(
        &mut self,
        asked: (String, String),
        read: Result<CloudRead, cloud::Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let cloud = &mut link.cloud;
        if cloud.asked.as_ref() != Some(&asked) {
            return;
        }
        cloud._task = None;
        match read {
            Ok((state, more, github)) => {
                cloud.row.state = state;
                cloud.row.github = github;
                cloud.row.more = more;
                cloud.row.error = None;
            }
            Err(cloud::Error::SignedOut) => {
                self.teams.update(cx, |t, cx| t.session_ended(cx));
                return;
            }
            // What was shown stays, under the reason it could not be asked.
            Err(e) => cloud.row.error = Some(e.to_string()),
        }
        // A secret of the keychain can be for some of them.
        let environments = match &cloud.row.state {
            CloudState::Ready { machines, .. } => machines
                .iter()
                .map(|m| Environment {
                    label: m.label.clone(),
                    name: m.name.clone().into(),
                })
                .collect(),
            _ => Vec::new(),
        };
        self.keychain
            .update(cx, |k, cx| k.set_environments(environments, cx));
        let woke = settle(&mut cloud.row, &mut cloud.pending, Instant::now());
        let again = starting(&cloud.row.state) || !cloud.pending.is_empty();
        // Drawn first: that is where the setups learn where they stand.
        self.sync_servers_view(cx);
        self.servers_keys_read(cx);
        self.keychain_cards_changed(cx);
        let Some(cloud) = self.servers.as_mut().map(|l| &mut l.cloud) else {
            return;
        };
        // A setup is followed until this app is connected to its server, not
        // only until it runs.
        if again || cloud.setting_up {
            cloud._poll = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(STARTING_POLL).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.servers_ask_cloud(window, cx);
                    // It joins the list of servers once it runs.
                    this.servers_list_machines(window, cx);
                });
            }));
        }
        if woke {
            self.servers_list_machines(window, cx);
        }
    }

    /// Tells the sessions' secret cards that the keychain, or what is known of
    /// the cloud environments, changed.
    pub(in crate::shell) fn keychain_cards_changed(&mut self, cx: &mut Context<Self>) {
        let environments = self.projects.iter().flat_map(|p| &p.environments);
        for e in environments {
            let place = e.remote.as_ref().zip(self.servers.as_ref());
            let place = place.map(|(r, link)| link.agent_place(&r.server));
            for live in e.sessions.iter().filter_map(|s| s.live.as_ref()) {
                if let Some(place) = place.clone() {
                    live.thread.update(cx, |t, _| t.set_remote_place(place));
                }
                live.view.update(cx, |v, cx| v.keychain_changed(cx));
            }
        }
    }

    /// Opens the page of the cloud environment `label` in the Computers tab.
    pub(in crate::shell) fn open_cloud_environment(
        &mut self,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_servers_tab(window, cx);
        let saved = self.servers.as_ref().map(|l| l.saved.as_slice());
        let id = saved
            .and_then(|s| s.iter().find(|s| s.label() == Some(label)))
            .map(|s| s.id.clone());
        if let Some(id) = id {
            self.views.servers.update(cx, |v, cx| v.pick(&id, cx));
        }
    }

    /// This app is connected to the server `id` again. One in the cloud may
    /// have started from an empty disk, without its secrets: it is looked at
    /// also while the Computers tab was never opened.
    pub(in crate::shell) fn servers_cloud_back(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &self.servers else {
            return;
        };
        let Some(label) = link
            .saved
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.label())
        else {
            return;
        };
        let known = labels(&link.cloud.row.state);
        if link.cloud.asked.is_none() || known.iter().any(|l| l == label) {
            self.servers_ask_cloud(window, cx);
        }
    }

    /// Brings the setups of the environments made in this session up to
    /// what the Computers tab is about to show.
    pub(in crate::shell) fn servers_cloud_track(&mut self, state: &mut ServersState) {
        let Some(link) = &mut self.servers else {
            return;
        };
        link.cloud.setting_up = crate::servers_view::track_setups(state, Instant::now());
        link.cloud.row.setups = state.cloud.setups.clone();
    }

    /// Asks for access, makes an environment, or wakes, stops or removes
    /// one, then asks the account again.
    pub(in crate::shell) fn servers_cloud_event(
        &mut self,
        ev: &ServersEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((base, token)) = self.teams.read(cx).session() else {
            return;
        };
        let Some(link) = &mut self.servers else {
            return;
        };
        if let ServersEvent::CloudSet { label, to } = ev {
            if !link.cloud.row.taken(&CloudCall::Set(label.clone())) {
                self.servers_cloud_set(base, token, label.clone(), *to, window, cx);
            }
            return;
        }
        if let ServersEvent::CloudKeychain { label, act } = ev {
            self.servers_keychain(label.clone(), act.clone(), cx);
            return;
        }
        if let ServersEvent::CloudDo { label, what } = ev {
            let call = CloudCall::Do {
                label: label.clone(),
                what: what.clone(),
            };
            if !link.cloud.row.taken(&call) {
                self.servers_cloud_do(base, token, label.clone(), what.clone(), window, cx);
            }
            return;
        }
        match ev {
            // A new list dials a server whose connection gave up.
            ServersEvent::CloudReconnect => {
                self.servers_list_machines(window, cx);
                return;
            }
            ServersEvent::CloudConnectGitHub { label } => {
                self.servers_cloud_github(base, token, label.clone(), window, cx);
                return;
            }
            ServersEvent::CloudSkipGitHub { label } => {
                if let Some(setup) = setup_of(&mut link.cloud.row, label) {
                    setup.github_skipped = true;
                }
                self.sync_servers_view(cx);
                return;
            }
            ServersEvent::CloudSkipSignIn { label } => {
                sign_in_skipped(&mut link.cloud.row, label);
                self.sync_servers_view(cx);
                return;
            }
            ServersEvent::CloudSignIn { label, agent } => {
                let (label, agent) = (label.clone(), *agent);
                self.servers_cloud_sign_in(&label, agent, window, cx);
                return;
            }
            _ => {}
        }
        // The label of a new environment, from the service's answer.
        type Run = Box<dyn FnOnce() -> Result<Option<String>, cloud::Error> + Send>;
        let (call, run): (CloudCall, Run) = match ev {
            ServersEvent::CloudAsk(reason) => {
                let reason = reason.clone();
                // The version of the terms the card linked to, as the service named it.
                let terms = match &link.cloud.row.state {
                    CloudState::Ask(access) => access.terms.clone(),
                    _ => None,
                };
                (
                    CloudCall::Ask,
                    Box::new(move || {
                        cloud::ask_cloud_access(&base, &token, &reason, terms.as_deref())
                            .map(|_| None)
                    }),
                )
            }
            ServersEvent::CloudMake => (
                CloudCall::Make,
                Box::new(move || cloud::make_cloud_machine(&base, &token).map(|m| Some(m.label))),
            ),
            ServersEvent::CloudFork { label, checkpoint } => {
                let (label, checkpoint) = (label.clone(), checkpoint.clone());
                (
                    CloudCall::Make,
                    Box::new(move || {
                        cloud::fork_cloud_machine(&base, &token, &label, &checkpoint)
                            .map(|m| Some(m.label))
                    }),
                )
            }
            ServersEvent::Cloud { label, act } => {
                let (label, act) = (label.clone(), *act);
                (
                    CloudCall::Act {
                        label: label.clone(),
                        act,
                    },
                    Box::new(move || {
                        cloud::cloud_machine_act(&base, &token, &label, act).map(|()| None)
                    }),
                )
            }
            _ => return,
        };
        // Only the same call on the same environment waits: the other cards
        // stay usable.
        if link.cloud.row.taken(&call) {
            return;
        }
        // The list of servers changes with any but a request for access: an
        // environment joins it once it runs, and leaves it once removed.
        let listed = call != CloudCall::Ask;
        let asked = link.cloud.asked.clone();
        link.cloud.row.calls.push(call.clone());
        link.cloud.row.error = None;
        match &call {
            CloudCall::Make => {
                let from = match ev {
                    ServersEvent::CloudFork { label, .. } => Some(label.clone()),
                    _ => None,
                };
                make_asked(&mut link.cloud.row, from, Instant::now());
            }
            CloudCall::Act {
                label,
                act: CloudAct::Wake,
            } => wake_asked(&mut link.cloud.row, label, Instant::now()),
            _ => {}
        }
        self.sync_servers_view(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = if crate::arakun_teams::fixture().is_some() {
                // The fixture's account makes its third, which then starts.
                if call == CloudCall::Make {
                    FIXTURE_MADE.store(fixture_clock(), Ordering::Relaxed);
                    Ok(Some(FIXTURE_LABEL.to_string()))
                } else {
                    Ok(None)
                }
            } else {
                cx.background_spawn(async move { run() }).await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(link) = &mut this.servers else {
                    return;
                };
                // Signed in again as someone else meanwhile: not their card.
                if link.cloud.asked != asked {
                    return;
                }
                let row = &mut link.cloud.row;
                if done == Err(cloud::Error::SignedOut) {
                    row.calls.retain(|c| *c != call);
                    this.teams.update(cx, |t, cx| t.session_ended(cx));
                    return;
                }
                if done.is_ok() {
                    count_cloud_call(&call);
                }
                match (&call, &done) {
                    (CloudCall::Make, Ok(Some(label))) => {
                        this.servers_keychain_made(label.clone(), cx)
                    }
                    (
                        CloudCall::Act {
                            label,
                            act: CloudAct::Remove,
                        },
                        Ok(_),
                    ) => this.servers_keychain_removed(label.clone(), cx),
                    _ => {}
                }
                let Some(link) = &mut this.servers else {
                    return;
                };
                let Cloud { row, pending, .. } = &mut link.cloud;
                if call == CloudCall::Make {
                    made(row, done);
                } else {
                    called(row, pending, call, done.map(|_| ()), Instant::now());
                }
                this.servers_ask_cloud(window, cx);
                if listed {
                    this.servers_list_machines(window, cx);
                }
                this.sync_servers_view(cx);
            });
        })
        .detach();
    }

    /// Opens the page on GitHub that connects it, in the person's browser,
    /// where they are signed in to GitHub. The account is then asked until it
    /// is connected.
    fn servers_cloud_github(
        &mut self,
        base: String,
        token: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let call = CloudCall::GitHub;
        if link.cloud.row.taken(&call) {
            return;
        }
        link.cloud.row.calls.push(call.clone());
        link.cloud.row.error = None;
        let asked = link.cloud.asked.clone();
        self.sync_servers_view(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = if crate::arakun_teams::fixture().is_some() {
                FIXTURE_GITHUB.store(fixture_clock(), Ordering::Relaxed);
                Ok(None)
            } else {
                cx.background_spawn(async move { cloud::cloud_github_link(&base, &token) })
                    .await
                    .map(Some)
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(link) = &mut this.servers else {
                    return;
                };
                // Signed in again as someone else meanwhile: not their link.
                if link.cloud.asked != asked {
                    return;
                }
                let row = &mut link.cloud.row;
                row.calls.retain(|c| *c != call);
                match done {
                    Ok(url) => {
                        if let Some(setup) = setup_of(row, &label) {
                            setup.github_opened = Some(Instant::now());
                        }
                        if let Some(url) = url {
                            cx.open_url(&url);
                        }
                        this.servers_ask_cloud(window, cx);
                    }
                    Err(cloud::Error::SignedOut) => {
                        this.teams.update(cx, |t, cx| t.session_ended(cx));
                        return;
                    }
                    Err(e) => row.error = Some(e.to_string()),
                }
                this.sync_servers_view(cx);
            });
        })
        .detach();
    }

    /// Opens a terminal in the cloud environment's folder for sessions that
    /// signs `agent` in there, as a session's sign-in does.
    fn servers_cloud_sign_in(
        &mut self,
        label: &str,
        agent: SignInAgent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.servers.as_ref().and_then(|l| {
            l.saved
                .iter()
                .find(|s| s.label() == Some(label))
                .map(|s| s.id.clone())
        }) else {
            return;
        };
        let env_path = sign_in_env(&server);
        let found = self
            .projects
            .iter()
            .enumerate()
            .find_map(|(pi, p)| p.env_index(&env_path).map(|ei| (pi, ei)));
        let Some((pi, ei)) = found else {
            return;
        };
        // Shown where its terminal opens.
        self.select_env(pi, ei, window, cx);
        let opened = self
            .spawn_server_terminal(&env_path, Some(agent.line().to_string()), true, window, cx)
            .is_some();
        if opened && let Some(link) = &mut self.servers {
            sign_in_opened(&mut link.cloud.row, label, agent);
            self.servers_cloud_signing_in(cx);
        }
        self.sync_servers_view(cx);
    }

    /// Asks each server with an open sign-in terminal which agents are signed
    /// in, until it says that one is or [`SIGN_IN_WAIT`] is over.
    fn servers_cloud_signing_in(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let until = Instant::now() + SIGN_IN_WAIT;
        link.cloud._signing_in = Some(cx.spawn(async move |this, cx| {
            while Instant::now() < until {
                cx.background_executor().timer(SIGN_IN_POLL).await;
                let waits = this.update(cx, |this, _| {
                    let Some(link) = &this.servers else {
                        return false;
                    };
                    let mut waits = false;
                    for s in &link.saved {
                        let (Some(label), Some(conn)) = (s.label(), link.conns.get(&s.id)) else {
                            continue;
                        };
                        if signing_in(&link.cloud.row, label, conn.signed_in.as_deref()) {
                            waits = true;
                            if conn.reach == Reach::Connected {
                                conn.client.send(&json!({ "type": "usage" }));
                            }
                        }
                    }
                    waits
                });
                if !waits.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    /// Does what a card on an environment's page asked for, then asks the
    /// account again. An environment that was awake is woken after a restore,
    /// which leaves it asleep.
    fn servers_cloud_do(
        &mut self,
        base: String,
        token: String,
        label: String,
        what: CloudDo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let call = CloudCall::Do {
            label: label.clone(),
            what: what.clone(),
        };
        link.cloud.row.calls.push(call.clone());
        link.cloud.row.failed = None;
        let asked = link.cloud.asked.clone();
        let awake = matches!(&link.cloud.row.state, CloudState::Ready { machines, .. }
            if machines.iter().any(|m| m.label == label && m.running));
        self.sync_servers_view(cx);
        cx.spawn_in(window, async move |this, cx| {
            let fixture = crate::arakun_teams::fixture().is_some();
            let done = if fixture {
                Ok(match what {
                    CloudDo::Preview(port) => Some(format!("http://127.0.0.1:{port}")),
                    _ => None,
                })
            } else {
                let (label, what) = (label.clone(), what.clone());
                cx.background_spawn(async move { do_it(&base, &token, &label, &what) })
                    .await
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(link) = &mut this.servers else {
                    return;
                };
                // Signed in again as someone else meanwhile: not their card.
                if link.cloud.asked != asked {
                    return;
                }
                let row = &mut link.cloud.row;
                row.calls.retain(|c| *c != call);
                match done {
                    Ok(url) => {
                        if let Some(more) = row.more.get_mut(&label) {
                            changed(more, &what);
                            if fixture && let CloudDo::Save(name) = &what {
                                fixture_save(more, name);
                            }
                        }
                        if let Some(url) = url {
                            this.sync_servers_view(cx);
                            this.open_page(url, window, cx);
                            return;
                        }
                    }
                    Err(cloud::Error::SignedOut) => {
                        this.teams.update(cx, |t, cx| t.session_ended(cx));
                        return;
                    }
                    Err(e) => {
                        row.failed = Some(CloudFailed {
                            label: label.clone(),
                            card: what.card(),
                            why: e.to_string(),
                        });
                        // It may have been done all the same: the list says.
                        this.servers_ask_cloud(window, cx);
                        this.sync_servers_view(cx);
                        return;
                    }
                }
                if awake && matches!(what, CloudDo::Restore(_)) {
                    let act = CloudAct::Wake;
                    // It asks the account again when it is done.
                    this.servers_cloud_event(&ServersEvent::Cloud { label, act }, window, cx);
                    return;
                }
                this.servers_ask_cloud(window, cx);
                this.sync_servers_view(cx);
            });
        })
        .detach();
    }

    /// Changes a setting of an environment, and shows it as the service
    /// answers it. Nothing else changes, so the account is not asked again.
    fn servers_cloud_set(
        &mut self,
        base: String,
        token: String,
        label: String,
        to: CloudSetting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let call = CloudCall::Set(label.clone());
        link.cloud.row.calls.push(call.clone());
        link.cloud.row.error = None;
        let asked = link.cloud.asked.clone();
        // The fixture answers with the environment asked about, as the service does.
        let shown = match &link.cloud.row.state {
            CloudState::Ready { machines, .. } => {
                machines.iter().find(|m| m.label == label).cloned()
            }
            _ => None,
        };
        self.sync_servers_view(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = if crate::arakun_teams::fixture().is_some() {
                Ok(fixture_answer(shown, to))
            } else {
                cx.background_spawn(async move {
                    match to {
                        CloudSetting::RunLimit(minutes) => {
                            cloud::set_cloud_run_limit(&base, &token, &label, minutes)
                        }
                        CloudSetting::Size(size) => {
                            cloud::set_cloud_size(&base, &token, &label, size)
                        }
                    }
                })
                .await
            };
            let _ = this.update_in(cx, |this, _, cx| {
                let Some(link) = &mut this.servers else {
                    return;
                };
                // Signed in again as someone else meanwhile: not their card.
                if link.cloud.asked != asked {
                    return;
                }
                link.cloud.row.calls.retain(|c| *c != call);
                match done {
                    Ok(machine) => answered(&mut link.cloud.row.state, machine),
                    Err(cloud::Error::SignedOut) => {
                        this.teams.update(cx, |t, cx| t.session_ended(cx));
                        return;
                    }
                    Err(e) => link.cloud.row.error = Some(e.to_string()),
                }
                this.sync_servers_view(cx);
            });
        })
        .detach();
    }
}

/// Counts a cloud call that went through, for usage counts.
fn count_cloud_call(call: &CloudCall) {
    use crate::telemetry::{Counter, Feature, count, first_use};
    match call {
        CloudCall::Make => first_use(Feature::CloudEnvironment),
        CloudCall::Act {
            act: CloudAct::Wake,
            ..
        } => {
            count(Counter::CloudEnvironmentWoken);
            first_use(Feature::CloudEnvironment);
        }
        _ => {}
    }
}

#[cfg(test)]
pub(super) fn machine_for_tests(running: bool) -> cloud::CloudMachine {
    cloud::CloudMachine {
        running,
        stopped: None,
        ..fixture_machine(Some(120), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(
        label: &str,
        running: bool,
        snapshot: bool,
        stopped: Option<&str>,
    ) -> cloud::CloudMachine {
        cloud::CloudMachine {
            label: label.into(),
            name: "Cloud".into(),
            running,
            snapshot,
            disk_gone: false,
            stopped: stopped.map(str::to_string),
            run_limit_minutes: Some(Some(120)),
            run_limit_default: true,
            size: Some(cloud::CloudSize::Standard),
            running_size: None,
            update_error: None,
            start_failed: None,
            installing: false,
            keychain: None,
        }
    }

    fn ready(machines: Vec<cloud::CloudMachine>) -> CloudState {
        CloudState::Ready {
            machines,
            usage: None,
        }
    }

    fn machine(running: bool, snapshot: bool, stopped: Option<&str>) -> CloudState {
        ready(vec![env("abcdefghijklmnop", running, snapshot, stopped)])
    }

    #[test]
    fn a_run_limit_answer_replaces_its_environment_in_the_list() {
        let mut state = ready(vec![
            env("aaaaaaaaaaaaaaaa", false, true, None),
            env("abcdefghijklmnop", false, true, Some("task_cap")),
        ]);
        let answer = cloud::CloudMachine {
            label: "abcdefghijklmnop".into(),
            ..fixture_machine(None, false)
        };
        answered(&mut state, answer);
        let CloudState::Ready { machines, .. } = &state else {
            panic!("{state:?}");
        };
        assert_eq!(machines[1].run_limit_minutes, Some(None));
        assert!(!machines[1].run_limit_default);
        // The other one keeps its own.
        assert_eq!(machines[0], env("aaaaaaaaaaaaaaaa", false, true, None));

        // An answer for an environment not in the list changes nothing.
        let mut other = machine(false, true, None);
        answered(&mut other, fixture_machine(Some(60), false));
        assert_eq!(other, machine(false, true, None));
        let mut empty = ready(Vec::new());
        answered(&mut empty, fixture_machine(Some(60), false));
        assert_eq!(empty, ready(Vec::new()));
    }

    #[test]
    fn a_change_of_hosts_or_checkpoints_shows_before_the_account_is_read() {
        let mut more = fixture_more("cloudcloudcloud3");
        let hosts = Some(vec!["api.stripe.com".to_string()]);
        changed(&mut more, &CloudDo::Hosts(hosts.clone()));
        assert_eq!(more.hosts, Some(cloud::CloudHosts { hosts }));
        changed(&mut more, &CloudDo::RemoveCheckpoint("1".into()));
        let ids = |m: &CloudMore| -> Vec<String> {
            let list = m.checkpoints.as_ref().unwrap();
            list.checkpoints.iter().map(|c| c.id.clone()).collect()
        };
        assert_eq!(ids(&more), ["2", "3"]);
        changed(&mut more, &CloudDo::Restore("2".into()));
        assert_eq!(ids(&more), ["2", "3"]);
    }

    #[test]
    fn what_is_known_of_an_environment_stays_when_the_service_does_not_answer() {
        let label = "abcdefghijklmnop".to_string();
        let known = BTreeMap::from([(label.clone(), fixture_more("cloudcloudcloud3"))]);
        // Nothing listens on port 1.
        let base = "http://127.0.0.1:1";
        let more = read_more(base, "s", std::slice::from_ref(&label), &known);
        assert_eq!(more, known);
        // One that left the account is forgotten.
        assert!(read_more(base, "s", &[], &known).is_empty());
    }

    #[test]
    fn a_fork_keeps_the_environment_it_is_made_from_when_its_start_is_retried() {
        let mut row = CloudRow::default();
        make_asked(&mut row, Some("abcdefghijklmnop".into()), Instant::now());
        made(&mut row, Ok(Some("ponmlkjihgfedcba".into())));
        wake_asked(&mut row, "ponmlkjihgfedcba", Instant::now());
        assert_eq!(row.setups[0].from.as_deref(), Some("abcdefghijklmnop"));
    }

    #[test]
    fn only_a_first_start_is_asked_about_again_soon() {
        assert!(starting(&machine(false, false, None)));
        assert!(!starting(&machine(true, false, None)));
        assert!(!starting(&machine(false, true, None)));
        assert!(!starting(&machine(false, false, Some("held"))));
        // Its disk was removed after 30 days: it sleeps until a wake.
        assert!(!starting(&ready(vec![cloud::CloudMachine {
            disk_gone: true,
            ..env("abcdefghijklmnop", false, false, None)
        }])));
        assert!(!starting(&CloudState::Hidden));
        assert!(!starting(&ready(Vec::new())));
        // Any one of several on its first start.
        assert!(starting(&ready(vec![
            env("aaaaaaaaaaaaaaaa", true, true, None),
            env("abcdefghijklmnop", false, false, None),
        ])));
    }

    #[test]
    fn the_fixture_answers_a_setting_for_the_environment_asked_about() {
        let second = env("cloudcloudcloud3", true, true, None);
        let answer = fixture_answer(Some(second.clone()), CloudSetting::RunLimit(Some(60)));
        assert_eq!(answer.label, "cloudcloudcloud3");
        assert_eq!(answer.run_limit_minutes, Some(Some(60)));
        assert!(!answer.run_limit_default);
        assert!(answer.running);
        let large = CloudSetting::Size(cloud::CloudSize::Large);
        let answer = fixture_answer(Some(second.clone()), large);
        assert_eq!(answer.size, Some(cloud::CloudSize::Large));
        assert_eq!(answer.run_limit_minutes, second.run_limit_minutes);
        assert_eq!(fixture_answer(None, large).label, "cloudcloudcloud2");
    }

    const LABEL: &str = "abcdefghijklmnop";

    fn acting(act: CloudAct) -> CloudCall {
        CloudCall::Act {
            label: LABEL.into(),
            act,
        }
    }

    /// The row while `act` is under way on an environment shown `running`.
    fn row_acting(act: CloudAct, running: bool) -> CloudRow {
        CloudRow {
            state: machine(running, true, None),
            calls: vec![acting(act)],
            error: None,
            ..Default::default()
        }
    }

    #[test]
    fn a_wake_that_gave_up_waits_for_the_list_and_says_nothing_once_it_runs() {
        let now = Instant::now();
        let mut row = row_acting(CloudAct::Wake, false);
        let mut pending = Vec::new();
        let gave_up = cloud::Error::Unreachable("timeout: global".into());
        called(
            &mut row,
            &mut pending,
            acting(CloudAct::Wake),
            Err(gave_up),
            now,
        );
        // The card still says Waking…, without an error yet.
        assert_eq!(row.calls, [acting(CloudAct::Wake)]);
        assert_eq!(row.error, None);
        assert_eq!(pending.len(), 1);

        // Still asleep in the list a little later: it keeps waiting.
        assert!(!settle(&mut row, &mut pending, now + STARTING_POLL));
        assert_eq!(pending.len(), 1);
        assert_eq!(row.calls, [acting(CloudAct::Wake)]);

        // Awake: done, the list of servers is asked again, and nothing went
        // wrong after all.
        row.state = machine(true, true, None);
        assert!(settle(&mut row, &mut pending, now + STARTING_POLL * 2));
        assert!(pending.is_empty());
        assert!(row.calls.is_empty());
        assert_eq!(row.error, None);
    }

    #[test]
    fn a_wake_the_list_never_shows_says_why_once_waited_for() {
        let now = Instant::now();
        let mut row = row_acting(CloudAct::Wake, false);
        let mut pending = Vec::new();
        let gave_up = cloud::Error::Unreachable("timeout: global".into());
        called(
            &mut row,
            &mut pending,
            acting(CloudAct::Wake),
            Err(gave_up.clone()),
            now,
        );
        // Not a wake done: the list of servers has nothing new.
        assert!(!settle(&mut row, &mut pending, now + UNANSWERED_WAIT));
        assert!(pending.is_empty());
        assert!(row.calls.is_empty());
        assert_eq!(row.error, Some(gave_up.to_string()));
    }

    #[test]
    fn a_card_knows_which_server_is_a_cloud_environment() {
        let state = fixture();
        let there = AgentPlace::Cloud {
            label: "cloudcloudcloud2".into(),
            name: "Cloud".into(),
        };
        assert_eq!(place_of(Some("cloudcloudcloud2"), &state, true), there);
        // While it is asked again, what is known still counts.
        assert_eq!(place_of(Some("cloudcloudcloud2"), &state, false), there);
        let other = |state: &CloudState, answered| place_of(Some("build-box"), state, answered);
        assert_eq!(other(&state, true), AgentPlace::Own);
        assert_eq!(other(&CloudState::Hidden, true), AgentPlace::Own);
        assert_eq!(other(&CloudState::Hidden, false), AgentPlace::Unknown);
        // A server without a label is never one.
        assert_eq!(place_of(None, &CloudState::Hidden, false), AgentPlace::Own);
    }

    #[test]
    fn a_stop_the_service_answered_is_done_once_the_list_shows_it_asleep() {
        let now = Instant::now();
        let mut row = row_acting(CloudAct::Sleep, true);
        let mut pending = Vec::new();
        called(&mut row, &mut pending, acting(CloudAct::Sleep), Ok(()), now);
        assert_eq!(row.calls, [acting(CloudAct::Sleep)]);
        row.state = machine(false, true, None);
        assert!(!settle(&mut row, &mut pending, now));
        assert!(pending.is_empty() && row.calls.is_empty());
        assert_eq!(row.error, None);

        // One the list never shows asleep stops waiting quietly: the service
        // said it was done.
        let mut row = row_acting(CloudAct::Sleep, true);
        called(&mut row, &mut pending, acting(CloudAct::Sleep), Ok(()), now);
        assert!(!settle(&mut row, &mut pending, now + ANSWERED_WAIT));
        assert!(pending.is_empty() && row.calls.is_empty());
        assert_eq!(row.error, None);
    }

    #[test]
    fn a_refused_wake_or_any_other_call_ends_at_once_with_its_reason() {
        let now = Instant::now();
        let said = "This account used its 20 hours of cloud time for this month.";
        let refused = cloud::Error::Refused(said.into());
        let mut row = row_acting(CloudAct::Wake, false);
        let mut pending = Vec::new();
        called(
            &mut row,
            &mut pending,
            acting(CloudAct::Wake),
            Err(refused.clone()),
            now,
        );
        assert!(pending.is_empty() && row.calls.is_empty());
        assert_eq!(row.error, Some(refused.to_string()));

        // A removal is not waited for, answered or not.
        let mut row = row_acting(CloudAct::Remove, false);
        called(
            &mut row,
            &mut pending,
            acting(CloudAct::Remove),
            Ok(()),
            now,
        );
        assert!(pending.is_empty() && row.calls.is_empty());

        // Nor is a new environment; another call under way stays.
        let mut row = CloudRow {
            calls: vec![CloudCall::Make, acting(CloudAct::Wake)],
            ..Default::default()
        };
        called(&mut row, &mut pending, CloudCall::Make, Ok(()), now);
        assert!(pending.is_empty());
        assert_eq!(row.calls, [acting(CloudAct::Wake)]);
    }

    #[test]
    fn a_wake_or_a_stop_is_shown_done_by_the_list() {
        assert!(shown(&machine(true, true, None), LABEL, CloudAct::Wake));
        assert!(!shown(&machine(false, true, None), LABEL, CloudAct::Wake));
        assert!(shown(&machine(false, true, None), LABEL, CloudAct::Sleep));
        assert!(!shown(&machine(true, true, None), LABEL, CloudAct::Sleep));
        // Gone from the list, or no list at all: nothing left to wait for.
        assert!(shown(&ready(Vec::new()), LABEL, CloudAct::Wake));
        assert!(shown(&CloudState::Hidden, LABEL, CloudAct::Sleep));
    }

    #[test]
    fn every_environment_of_the_account_is_marked_in_the_list_of_servers() {
        let state = ready(vec![
            env("aaaaaaaaaaaaaaaa", true, true, None),
            env("abcdefghijklmnop", false, false, None),
        ]);
        assert_eq!(labels(&state), ["aaaaaaaaaaaaaaaa", "abcdefghijklmnop"]);
        assert!(labels(&CloudState::Hidden).is_empty());
    }

    #[test]
    fn a_made_environment_is_followed_by_its_label_or_says_why_it_was_not_made() {
        let now = Instant::now();
        let mut row = CloudRow {
            calls: vec![CloudCall::Make],
            ..Default::default()
        };
        make_asked(&mut row, None, now);
        assert_eq!(row.setups, [Setup::making(now)]);
        made(&mut row, Ok(Some(LABEL.into())));
        assert!(row.calls.is_empty());
        assert_eq!(row.setups[0].label.as_deref(), Some(LABEL));
        assert_eq!(row.error, None);

        // A refusal stays on its own card, not under the section.
        let refused =
            cloud::Error::Refused("the account has as many machines as its plan allows".into());
        make_asked(&mut row, None, now);
        made(&mut row, Err(refused.clone()));
        assert_eq!(row.setups.len(), 2);
        assert_eq!(row.setups[1].error, Some(refused.to_string()));
        assert_eq!(row.error, None);
        // Made again, the failed one goes; the made one stays.
        make_asked(&mut row, None, now);
        assert_eq!(row.setups.len(), 2);
        assert_eq!(row.setups[0].label.as_deref(), Some(LABEL));
        assert_eq!(row.setups[1], Setup::making(now));
    }

    #[test]
    fn github_is_asked_about_in_a_setup_until_it_is_connected() {
        let now = Instant::now();
        let mut row = CloudRow::default();
        assert!(!asks_github(&row, now));
        make_asked(&mut row, None, now);
        assert!(asks_github(&row, now));
        // Not connected: again only once the person went to GitHub.
        row.github = Some(false);
        assert!(!asks_github(&row, now));
        row.setups[0].github_opened = Some(now);
        assert!(asks_github(&row, now));
        row.github = Some(true);
        assert!(!asks_github(&row, now));
        // The next environment asks afresh.
        make_asked(&mut row, None, now);
        assert_eq!(row.github, None);
        assert!(asks_github(&row, now));
    }

    #[test]
    fn a_wake_starts_a_failed_setup_over_and_a_removal_ends_it() {
        let t0 = Instant::now();
        let later = t0 + STARTING_POLL;
        let mut row = CloudRow {
            setups: vec![Setup {
                label: Some(LABEL.into()),
                since: [Some(t0), Some(t0), None, None],
                ..Default::default()
            }],
            ..Default::default()
        };
        wake_asked(&mut row, LABEL, later);
        assert_eq!(row.setups[0].label.as_deref(), Some(LABEL));
        assert_eq!(row.setups[0].since, [Some(later), None, None, None]);
        // Another environment's wake leaves it be.
        wake_asked(&mut row, "aaaaaaaaaaaaaaaa", t0);
        assert_eq!(row.setups[0].since, [Some(later), None, None, None]);

        let mut pending = Vec::new();
        row.calls.push(acting(CloudAct::Remove));
        called(
            &mut row,
            &mut pending,
            acting(CloudAct::Remove),
            Ok(()),
            later,
        );
        assert!(row.setups.is_empty());
    }

    #[test]
    fn a_server_is_asked_until_the_agent_with_a_terminal_is_signed_in() {
        use SignInAgent::*;
        let mut row = CloudRow {
            setups: vec![Setup {
                label: Some(LABEL.into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!signing_in(&row, LABEL, Some(&[])));
        sign_in_opened(&mut row, LABEL, Codex);
        assert!(signing_in(&row, LABEL, Some(&[Claude])));
        assert!(!signing_in(&row, LABEL, Some(&[Claude, Codex])));
        assert!(!signing_in(&row, "aaaaaaaaaaaaaaaa", Some(&[])));
        // An older server never says.
        assert!(!signing_in(&row, LABEL, None));
    }

    #[test]
    fn the_sign_in_opens_in_the_environments_folder_and_ends_its_setup() {
        // The folder the machine adds for sessions, as a place of the server.
        assert_eq!(
            sign_in_env("server-1"),
            Remote::env_path("server-1", "/work")
        );
        let setup = || Setup {
            label: Some(LABEL.into()),
            ..Default::default()
        };
        let mut row = CloudRow {
            setups: vec![setup()],
            ..Default::default()
        };
        sign_in_opened(&mut row, LABEL, SignInAgent::Claude);
        sign_in_opened(&mut row, LABEL, SignInAgent::Codex);
        // Claude again: the last one opened comes last, once.
        sign_in_opened(&mut row, LABEL, SignInAgent::Claude);
        assert_eq!(
            row.setups[0].opened,
            [SignInAgent::Codex, SignInAgent::Claude]
        );
        assert!(!row.setups[0].skipped);

        // A skip opens nothing: it only ends the setup.
        let mut row = CloudRow {
            setups: vec![setup()],
            ..Default::default()
        };
        sign_in_skipped(&mut row, LABEL);
        assert!(row.setups[0].skipped);
        assert!(row.setups[0].opened.is_empty());
        // Another environment's choice leaves it be.
        sign_in_opened(&mut row, "aaaaaaaaaaaaaaaa", SignInAgent::Codex);
        assert!(row.setups[0].opened.is_empty());
    }
}
