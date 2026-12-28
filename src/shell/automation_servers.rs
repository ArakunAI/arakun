//! The automations of the paired servers, in the window. A server keeps its
//! own and runs them with no window open; the window has a copy of the list
//! and of how the runs went, and asks the server for every change
//! (`crate::automation::remote`).
//!
//! The copy is on disk (`servers-automations.json`), so a server that is away
//! still shows its automations. In the window they look like the ones here:
//! under the project they are about, with ids that tell whose they are
//! (`remote::id_here`). What is about this computer only, such as the engine,
//! GitHub's polls and the paired phones, never sees them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{AsyncWindowContext, Context, SharedString, Task, WeakEntity, Window};
use serde_json::{Value, json};

use super::Shell;
use super::automation_cli_servers::meant_on;
use super::island::Open;
use crate::automation::remote::{self, Call, Done, Known, Listed, Notice, NoticeKind, Refused};
use crate::automation::{Automation, Entry, Place, Run, RunsIn};
use crate::automations_tab::{ServerInfo, ServerState};
use crate::island::AlertKind;
use crate::model::{Project, Remote, unix_now};
use crate::servers_view::Reach;
use crate::t;

/// How long a list may take before the tab says that it is being read.
const QUIET: Duration = Duration::from_millis(400);

/// Why a server did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum NotDone {
    /// It has no such automation, or run.
    Gone,
    /// It is from before it could.
    TooOld,
    /// In words for the person.
    Says(String),
    /// It was not connected: nothing was asked.
    Away,
    /// The connection dropped before it answered, so it may have done it.
    Dropped,
}

impl NotDone {
    pub(super) fn describe(&self, server: &str) -> String {
        match self {
            Self::Gone => t!("automations-on-gone", server = server),
            Self::TooOld => t!("automations-server-old", server = server),
            Self::Says(why) => return why.clone(),
            Self::Away => t!("automations-server-away", server = server),
            Self::Dropped => t!("automations-server-dropped", server = server),
        }
        .to_string()
    }
}

/// How the list of one server stands on this connection.
#[derive(Default)]
struct Link {
    /// Since when its list is waited for.
    asked: Option<Instant>,
    heard: bool,
    /// It is from before servers ran automations.
    too_old: bool,
    /// Until it is connected again, so that the tries between don't flicker.
    away: bool,
    /// The person pressed Try again, until that try is over.
    trying: bool,
}

/// A server's automations as the window lists them.
#[derive(Default)]
struct Shown {
    entries: Vec<Entry>,
    /// When each runs next, by the server's clock.
    next: HashMap<u64, u64>,
    /// Oldest first.
    runs: Vec<Run>,
}

type Answer = oneshot::Sender<Result<Done, NotDone>>;

#[derive(Default)]
pub(super) struct ServerAutomations {
    /// What each server said last, as it is kept on disk.
    known: HashMap<String, Known>,
    shown: HashMap<String, Shown>,
    links: HashMap<String, Link>,
    /// The servers by the slot their ids carry, while Arakun runs.
    slots: Vec<String>,
    /// What was asked and not answered yet, by its `ref`.
    asks: HashMap<u64, (String, Answer)>,
    next_ref: u64,
    /// Goes up with every change of what the lists show.
    pub(super) changes: u64,
}

fn file() -> PathBuf {
    crate::paths::store(crate::paths::SERVERS_AUTOMATIONS)
}

impl ServerAutomations {
    pub(super) fn load() -> Self {
        Self {
            known: crate::durable::load_json(file()).unwrap_or_default(),
            ..Self::default()
        }
    }

    /// Prompts, commands and folders: for this user only.
    fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec(&self.known) {
            // Only a copy: the server sends it again.
            drop(crate::durable::write_private_soon(
                file(),
                bytes,
                "could not save servers-automations.json", // l10n: logged
            ));
        }
    }

    fn slot(&mut self, server: &str) -> usize {
        match self.slots.iter().position(|s| s == server) {
            Some(slot) => slot,
            None => {
                self.slots.push(server.into());
                self.slots.len() - 1
            }
        }
    }

    /// The server that has automation or run `id`, and its id there.
    fn whose(&self, id: u64) -> Option<(&str, u64)> {
        let (slot, own) = remote::id_there(id)?;
        Some((self.slots.get(slot)?, own))
    }

    pub(super) fn entry(&self, id: u64) -> Option<&Entry> {
        let (server, _) = self.whose(id)?;
        let mut entries = self.shown.get(server)?.entries.iter();
        entries.find(|e| e.automation.id == id)
    }

    fn entries(&self, server: &str) -> &[Entry] {
        self.shown.get(server).map_or(&[], |s| &s.entries)
    }

    /// When automation `id` runs next.
    fn next(&self, id: u64) -> Option<u64> {
        let (server, _) = self.whose(id)?;
        self.shown.get(server)?.next.get(&id).copied()
    }

    /// The runs of automation `id`, newest first.
    pub(super) fn history(&self, id: u64) -> impl Iterator<Item = &Run> {
        let shown = self.whose(id).and_then(|(s, _)| self.shown.get(s));
        let runs = shown.into_iter().flat_map(|s| s.runs.iter().rev());
        runs.filter(move |r| r.automation == id)
    }

    pub(super) fn run(&self, run: u64) -> Option<&Run> {
        let (server, _) = self.whose(run)?;
        let mut runs = self.shown.get(server)?.runs.iter();
        runs.find(|r| r.id == run)
    }

    /// Makes what the window shows of `server` from what it said. Its folders
    /// may be under other projects by now.
    fn show(&mut self, server: &str, folders: &Folders) {
        let slot = self.slot(server);
        let Some(known) = self.known.get(server) else {
            return;
        };
        let mut shown = Shown::default();
        for l in &known.list {
            let Some(entry) = here(&l.entry, server, slot, folders) else {
                continue;
            };
            shown
                .next
                .extend(l.next.map(|next| (entry.automation.id, next)));
            shown.entries.push(entry);
        }
        for run in &known.runs {
            let ids = remote::id_here(slot, run.id).zip(remote::id_here(slot, run.automation));
            if let Some((id, automation)) = ids {
                shown.runs.push(Run {
                    id,
                    automation,
                    ..run.clone()
                });
            }
        }
        self.shown.insert(server.into(), shown);
        self.changes += 1;
    }

    /// The person's folders moved between projects: shows those again whose
    /// place in the lists changed.
    fn moved(&mut self, server: &str, folders: &Folders) {
        let slot = self.slot(server);
        let Some(known) = self.known.get(server) else {
            return;
        };
        let now = known
            .list
            .iter()
            .filter_map(|l| here(&l.entry, server, slot, folders));
        if self.shown.contains_key(server) && now.eq(self.entries(server).iter().cloned()) {
            return;
        }
        self.show(server, folders);
    }

    // ---- the connection ----

    /// Connected: its list is asked for.
    fn connected(&mut self, server: &str) {
        self.links.insert(
            server.into(),
            Link {
                asked: Some(Instant::now()),
                ..Link::default()
            },
        );
        self.changes += 1;
    }

    /// Not connected; `away` when it can't be, rather than not yet.
    fn dropped(&mut self, server: &str, away: bool) {
        let link = self.links.entry(server.into()).or_default();
        // Its list was right until now.
        if link.heard
            && let Some(known) = self.known.get_mut(server)
        {
            known.at = unix_now();
            self.save();
        }
        let link = self.links.entry(server.into()).or_default();
        link.asked = None;
        link.heard = false;
        link.away |= away;
        link.trying &= !away;
        self.changes += 1;
        self.fail(server, &NotDone::Dropped);
    }

    fn fail(&mut self, server: &str, why: &NotDone) {
        for (_, (_, answer)) in self.asks.extract_if(|_, (s, _)| s == server) {
            // Whoever asked is gone when this fails.
            let _ = answer.send(Err(why.clone()));
        }
    }

    pub(super) fn forget(&mut self, server: &str) {
        self.fail(server, &NotDone::Dropped);
        self.links.remove(server);
        self.shown.remove(server);
        self.changes += 1;
        if self.known.remove(server).is_some() {
            self.save();
        }
    }

    fn state(&self, server: &str) -> ServerState {
        match self.links.get(server) {
            Some(link) if link.too_old => ServerState::TooOld,
            Some(link) if link.away => ServerState::Away {
                trying: link.trying,
            },
            Some(link) if link.heard => ServerState::Ready,
            _ => ServerState::Reading,
        }
    }

    /// When its list was last known right, while it can't be reached.
    pub(super) fn stale_since(&self, server: &str) -> Option<u64> {
        let away = matches!(self.state(server), ServerState::Away { .. });
        away.then(|| self.known.get(server).map_or(0, |k| k.at))
    }

    /// Whether its list takes long enough to say so.
    fn is_slow(&self, server: &str) -> bool {
        let link = self.links.get(server).filter(|l| !l.heard && !l.too_old);
        let asked = link.and_then(|l| l.asked);
        !self.known.contains_key(server) && asked.is_some_and(|at| at.elapsed() >= QUIET)
    }

    // ---- asking ----

    /// Notes that `server` is asked something; its answer comes back by the
    /// number.
    fn ask(&mut self, server: &str) -> (u64, oneshot::Receiver<Result<Done, NotDone>>) {
        self.next_ref += 1;
        let (answer, answered) = oneshot::channel();
        self.asks
            .insert(self.next_ref, (server.to_string(), answer));
        (self.next_ref, answered)
    }

    fn answered(&mut self, server: &str, reference: u64, done: Result<Done, NotDone>) {
        // One server can't answer for another.
        if self.asks.get(&reference).is_some_and(|(s, _)| s == server)
            && let Some((_, answer)) = self.asks.remove(&reference)
        {
            let _ = answer.send(done);
        }
    }

    /// Puts what `server` just took in its list, until it sends it itself.
    fn put(&mut self, server: &str, automation: Automation) {
        let known = self.known.entry(server.into()).or_default();
        let mut list = known.list.iter_mut();
        match list.find(|l| l.entry.automation.id == automation.id) {
            Some(l) => l.entry.automation = automation,
            None => known.list.push(Listed {
                entry: Entry {
                    automation,
                    ..Entry::default()
                },
                ..Listed::default()
            }),
        }
    }

    fn drop_one(&mut self, server: &str, own: u64) {
        if let Some(known) = self.known.get_mut(server) {
            known.list.retain(|l| l.entry.automation.id != own);
        }
    }
}

// ---- a server's folders ----

/// Where a server's folders are in the window's projects.
#[derive(Clone, Debug, Default, PartialEq)]
struct Folders(Vec<ServerFolder>);

#[derive(Clone, Debug, PartialEq)]
struct ServerFolder {
    /// The project here that lists it.
    project: PathBuf,
    /// The folder on the server.
    place: String,
    /// A repository's main checkout, not one of its worktrees.
    main: bool,
}

impl Folders {
    fn of(server: &str, projects: &[Project]) -> Self {
        let each = projects.iter().flat_map(|p| {
            let envs = p.environments.iter();
            envs.filter_map(move |e| {
                let remote = e.remote.as_ref().filter(|r| r.server == server)?;
                Some(ServerFolder {
                    project: p.path.clone(),
                    place: remote.place.clone(),
                    main: e.is_checkout,
                })
            })
        });
        Self(each.collect())
    }

    /// The project here that `folder` of the server belongs to. One the
    /// server does not list any more goes by a name of its own.
    fn project_here(&self, server: &str, folder: &Path) -> PathBuf {
        let found = self.0.iter().find(|f| Path::new(&f.place) == folder);
        found.map_or_else(
            || Remote::env_path(server, &folder.to_string_lossy()),
            |f| f.project.clone(),
        )
    }

    /// The server's own checkout of the project at `project` here.
    fn project_there(&self, server: &str, project: &Path) -> Option<PathBuf> {
        let its = || self.0.iter().filter(|f| f.project == project);
        let found = its().find(|f| f.main).or(its().next());
        found
            .map(|f| f.place.clone().into())
            .or_else(|| folder_there(server, project))
    }
}

/// The folder on `server` that goes by `path` here.
fn folder_there(server: &str, path: &Path) -> Option<PathBuf> {
    let scheme = Remote::env_path(server, "");
    let path = path.to_str()?.strip_prefix(scheme.to_str()?)?;
    Some(path.into())
}

/// An automation of `server` as the window has it. None for an id no server
/// of ours gives.
fn here(e: &Entry, server: &str, slot: usize, folders: &Folders) -> Option<Entry> {
    let mut entry = e.clone();
    let a = &mut entry.automation;
    a.id = remote::id_here(slot, a.id)?;
    a.place = Place::Server(server.into());
    a.project = (a.project.as_deref()).map(|p| folders.project_here(server, p));
    if let RunsIn::Environment(path) = &a.runs_in {
        a.runs_in = RunsIn::Environment(Remote::env_path(server, &path.to_string_lossy()));
    }
    Some(entry)
}

/// `a` as `server` keeps it, with `id` its id there, or 0 for a new one.
fn there(a: &Automation, id: u64, server: &str, folders: &Folders) -> Result<Automation, NotDone> {
    let project = match a.project.as_deref() {
        Some(project) => {
            let there = folders.project_there(server, project);
            let missing = || NotDone::Says(t!("automations-server-no-project").to_string());
            Some(there.ok_or_else(missing)?)
        }
        None => None,
    };
    let runs_in = match &a.runs_in {
        RunsIn::Environment(path) => {
            let gone = || NotDone::Says(t!("automations-skipped-environment-gone").to_string());
            RunsIn::Environment(folder_there(server, path).ok_or_else(gone)?)
        }
        other => other.clone(),
    };
    Ok(Automation {
        id,
        project,
        runs_in,
        place: Place::ThisComputer,
        ..a.clone()
    })
}

// ---- moving one ----

/// The computers an automation can be on, as [`move_to`] needs them.
trait Homes {
    /// Adds it at its own `place`, and gives its id.
    async fn add(&mut self, a: Automation) -> Result<u64, NotDone>;
    async fn remove(&mut self, id: u64) -> Result<(), NotDone>;
    async fn turn_on(&mut self, id: u64) -> Result<(), NotDone>;
    /// What the computer that `place` is goes by.
    fn name(&self, place: &Place) -> String;
}

/// An automation that is on another computer now.
#[derive(Debug, PartialEq)]
pub(super) struct Kept {
    pub(super) id: u64,
    /// What the person still has to look at.
    pub(super) note: Option<String>,
}

/// Moves automation `a`, at `from` until now, to its `place`. It is saved
/// there first, and off: at no moment do two computers run it, and none is
/// lost when a connection drops halfway.
async fn move_to(homes: &mut impl Homes, a: Automation, from: &Place) -> Result<Kept, String> {
    let (old, on, to) = (a.id, a.on, a.place.clone());
    let (from, to) = (homes.name(from), homes.name(&to));
    let copy = Automation {
        id: 0,
        on: false,
        ..a
    };
    let id = homes.add(copy).await.map_err(|why| why.describe(&to))?;
    match homes.remove(old).await {
        Ok(()) | Err(NotDone::Gone) => {}
        // It may be gone there or not: the copy stays, and stays off.
        Err(NotDone::Dropped) => {
            let note = t!("automations-moved-half", from = from, to = to);
            return Ok(Kept {
                id,
                note: Some(note.to_string()),
            });
        }
        Err(why) => {
            // Off, so one that stays does nothing by itself.
            let _ = homes.remove(id).await;
            return Err(why.describe(&from));
        }
    }
    let note = match on {
        true => homes.turn_on(id).await.err().map(|why| {
            let why = why.describe(&to);
            t!("automations-moved-off", to = to, why = why).to_string()
        }),
        false => None,
    };
    Ok(Kept { id, note })
}

/// The window and its servers.
struct Computers<'a> {
    shell: WeakEntity<Shell>,
    cx: &'a mut AsyncWindowContext,
}

impl Homes for Computers<'_> {
    async fn add(&mut self, a: Automation) -> Result<u64, NotDone> {
        let asked = self.shell.update_in(self.cx, |shell, window, cx| {
            let Place::Server(server) = a.place.clone() else {
                return Err(shell.add_saved(a, window, cx));
            };
            let folders = Folders::of(&server, &shell.projects);
            let there = match there(&a, 0, &server, &folders) {
                Ok(there) => there,
                Err(why) => return Err(Err(why)),
            };
            let call = Call::Add {
                automation: Box::new(there.clone()),
            };
            Ok((server.clone(), there, shell.call_server(&server, &call)))
        });
        let (server, there, answered) = match asked {
            Ok(Ok(asked)) => asked,
            Ok(Err(done)) => return done,
            Err(_) => return Err(NotDone::Dropped),
        };
        let done = answered.await.unwrap_or(Err(NotDone::Dropped))?;
        let id = done.id.ok_or(NotDone::TooOld)?;
        let added = self.shell.update(self.cx, |shell, cx| {
            shell.server_took(&server, Automation { id, ..there }, cx)
        });
        added.ok().flatten().ok_or(NotDone::Dropped)
    }

    async fn remove(&mut self, id: u64) -> Result<(), NotDone> {
        let removed = self
            .shell
            .update_in(self.cx, |s, window, cx| s.delete_automation(id, window, cx));
        removed.map_err(|_| NotDone::Dropped)?.await
    }

    async fn turn_on(&mut self, id: u64) -> Result<(), NotDone> {
        let on = self
            .shell
            .update_in(self.cx, |s, w, cx| s.switch_automation(id, true, w, cx));
        on.map_err(|_| NotDone::Dropped)?.await
    }

    fn name(&self, place: &Place) -> String {
        let name = |shell: &Shell| shell.computer_name(place);
        self.shell
            .read_with(self.cx, |shell, _| name(shell))
            .unwrap_or_default()
    }
}

impl Shell {
    // ---- the lists ----

    /// The automations of this computer, then those of each paired server.
    pub(super) fn all_automations(&self) -> impl Iterator<Item = &Entry> {
        let servers = self.server_targets().into_iter();
        let theirs = servers.flat_map(|s| self.automations.servers.entries(&s.id));
        self.automations().chain(theirs)
    }

    /// The servers' automations a person means by an id with its server in
    /// front: `build-box:7`. Two servers with one name can each have one.
    pub(super) fn find_by_server(&self, which: &str) -> Vec<&Entry> {
        let servers = self.server_names();
        let Some((on, number)) = meant_on(which, &servers) else {
            return Vec::new();
        };
        let entries = on
            .into_iter()
            .flat_map(|server| self.automations.servers.entries(server));
        entries
            .filter(|e| remote::own_id(e.automation.id) == number)
            .collect()
    }

    /// The servers' automations with that name.
    pub(super) fn find_on_servers(&self, name: &str) -> Vec<&Entry> {
        let name = name.trim();
        if name.parse::<u64>().is_ok() {
            // An id of this computer.
            return Vec::new();
        }
        let servers = self.server_targets().into_iter();
        let entries = servers.flat_map(|s| self.automations.servers.entries(&s.id));
        entries
            .filter(|e| e.automation.name.trim() == name)
            .collect()
    }

    /// The servers' automations that wait because GitHub can't be read there.
    pub(super) fn server_automations_need_github(&self) -> impl Iterator<Item = u64> {
        let servers = &self.automations.servers;
        let blind = servers.known.iter().filter(|(_, known)| known.no_github);
        blind
            .flat_map(|(server, _)| servers.entries(server))
            .filter(|e| e.automation.on && e.automation.trigger.needs_github())
            .map(|e| e.automation.id)
    }

    /// The server that has automation or run `id`; None for this computer's.
    pub(super) fn automation_server(&self, id: u64) -> Option<String> {
        let (server, _) = self.automations.servers.whose(id)?;
        Some(server.to_string())
    }

    /// What the server that has automation `id` says about when it runs next.
    pub(super) fn automation_next(&self, id: u64) -> Option<u64> {
        self.automations.servers.next(id)
    }

    /// What the person calls the computer `place` is.
    pub(super) fn computer_name(&self, place: &Place) -> String {
        match place {
            Place::ThisComputer => t!("automations-this-computer").to_string(),
            Place::Server(id) => self.automation_server_name(id),
        }
    }

    pub(super) fn automation_server_name(&self, server: &str) -> String {
        let mut targets = self.server_targets().into_iter();
        targets
            .find(|s| s.id == server)
            .map_or_else(|| t!("servers-the-server").to_string(), |s| s.name)
    }

    /// The paired servers, as the tab offers and marks them.
    pub(super) fn automation_servers(&self) -> Vec<ServerInfo> {
        let servers = &self.automations.servers;
        let info = |id: String, name: String| {
            let folders = Folders::of(&id, &self.projects);
            let mut projects: Vec<PathBuf> = folders.0.into_iter().map(|f| f.project).collect();
            projects.dedup();
            let known = servers.known.get(&id);
            ServerInfo {
                state: servers.state(&id),
                slow: servers.is_slow(&id),
                at: known.map_or(0, |k| k.at),
                unsaved: known.is_some_and(|k| k.unsaved),
                no_github: known.is_some_and(|k| k.no_github),
                name: SharedString::from(name),
                projects,
                id,
            }
        };
        let targets = self.server_targets().into_iter();
        targets.map(|s| info(s.id, s.name)).collect()
    }

    // ---- what the connections say ----

    /// `server` is connected, and gets asked for its list: the one of now
    /// and every later one.
    pub(super) fn server_automations_back(&mut self, server: &str, cx: &mut Context<Self>) {
        self.automations.servers.connected(server);
        self.server_send_raw(server, &json!({ "type": "automation_sync" }));
        // The tab says that it reads only when this takes a while.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUIET).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn server_automations_dropped(&mut self, server: &str, away: bool) {
        self.automations.servers.dropped(server, away);
    }

    /// The servers' folders are under other projects, or came or went.
    pub(super) fn server_automations_moved(&mut self) {
        for server in self.server_targets() {
            let folders = Folders::of(&server.id, &self.projects);
            self.automations.servers.moved(&server.id, &folders);
        }
    }

    /// A call that never left this computer.
    pub(super) fn server_automation_unsent(&mut self, server: &str, msg: &Value) {
        if let Some(reference) = msg["ref"].as_u64() {
            let servers = &mut self.automations.servers;
            servers.answered(server, reference, Err(NotDone::Away));
        }
    }

    /// Takes what a server says about its automations. False for any other
    /// message.
    pub(super) fn server_automations_message(
        &mut self,
        server: &str,
        msg: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        match msg["type"].as_str() {
            Some("automation_sync") => {
                let folders = Folders::of(server, &self.projects);
                let servers = &mut self.automations.servers;
                let known = servers.known.entry(server.into()).or_default();
                known.take(msg);
                known.at = unix_now();
                let link = servers.links.entry(server.into()).or_default();
                link.heard = true;
                link.asked = None;
                servers.show(server, &folders);
                servers.save();
            }
            Some("automation_answer") => {
                let Some((reference, done)) = remote::read_answer(msg) else {
                    return true;
                };
                let done = done.map_err(|why| match why {
                    Refused::Gone => NotDone::Gone,
                    Refused::TooOld => NotDone::TooOld,
                    Refused::Says(why) => NotDone::Says(why),
                });
                self.automations.servers.answered(server, reference, done);
            }
            Some("automation_news") => {
                if let Some(notice) = Notice::read(msg) {
                    self.tell_server_news(server, &notice, cx);
                }
            }
            Some("error") if super::servers::refuses_automations(msg) => {
                let servers = &mut self.automations.servers;
                servers.links.entry(server.into()).or_default().too_old = true;
                servers.changes += 1;
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn tell_server_news(&mut self, server: &str, notice: &Notice, cx: &mut Context<Self>) {
        let slot = self.automations.servers.slot(server);
        let kind = match notice.kind {
            NoticeKind::Said => AlertKind::Info,
            NoticeKind::Done => AlertKind::Success,
            NoticeKind::Failed => AlertKind::Failure,
            NoticeKind::TurnedOff => AlertKind::Warning,
        };
        let open = remote::id_here(slot, notice.id).map(Open::Automation);
        self.notify_from(kind, &notice.title, &notice.body, open, None, "arakun", cx);
    }

    // ---- changing them ----

    /// Asks `server` for `call`.
    fn call_server(
        &mut self,
        server: &str,
        call: &Call,
    ) -> oneshot::Receiver<Result<Done, NotDone>> {
        let connected = self.server_reach(server) == Some(Reach::Connected);
        let servers = &mut self.automations.servers;
        let state = servers.state(server);
        let (reference, answered) = servers.ask(server);
        match state {
            ServerState::TooOld => servers.answered(server, reference, Err(NotDone::TooOld)),
            _ if !connected => servers.answered(server, reference, Err(NotDone::Away)),
            _ => self.server_send_raw(server, &remote::ask(reference, call)),
        }
        answered
    }

    /// `server` has `a` now, with its folders and its id: the lists show it
    /// before the server sends its own. Gives the id here.
    fn server_took(&mut self, server: &str, a: Automation, cx: &mut Context<Self>) -> Option<u64> {
        let folders = Folders::of(server, &self.projects);
        let servers = &mut self.automations.servers;
        let id = remote::id_here(servers.slot(server), a.id);
        servers.put(server, a);
        servers.show(server, &folders);
        cx.notify();
        id
    }

    /// Adds `a` here, when it reaches the disk.
    fn add_saved(
        &mut self,
        a: Automation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<u64, NotDone> {
        let added = self.add_automation(a, window, cx);
        let id = added.map_err(|why| NotDone::Says(why.describe()))?;
        if let Some(why) = self.automations_unsaved() {
            let why = t!("automations-unsaved", why = why.to_string()).to_string();
            self.remove_automation(id, window, cx);
            return Err(NotDone::Says(why));
        }
        Ok(id)
    }

    /// Saves `a` on the computer its `place` names: a new one when its id is
    /// 0, and one that was on another computer moves.
    pub(super) fn keep_automation(
        &mut self,
        a: Automation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<Kept, String>> {
        let kept = |id| Kept { id, note: None };
        let from = match self.automation(a.id) {
            Some(e) => e.automation.place.clone(),
            // Gone meanwhile: an edit must not bring it back.
            None if a.id != 0 => {
                return Task::ready(Err(t!("automations-is-gone").to_string()));
            }
            None => a.place.clone(),
        };
        if a.id != 0 && from != a.place {
            return cx.spawn_in(window, async move |shell, cx| {
                move_to(&mut Computers { shell, cx }, a, &from).await
            });
        }
        let Place::Server(server) = a.place.clone() else {
            let id = a.id;
            let saved = match id {
                0 => self.add_automation(a, window, cx),
                _ => self.change_automation(a, window, cx).map(|_| id),
            };
            return Task::ready(saved.map(kept).map_err(|why| why.describe()));
        };
        let name = self.automation_server_name(&server);
        if a.id == 0 {
            return cx.spawn_in(window, async move |shell, cx| {
                let added = Computers { shell, cx }.add(a).await;
                added.map(kept).map_err(|why| why.describe(&name))
            });
        }
        let own = remote::own_id(a.id);
        let folders = Folders::of(&server, &self.projects);
        let there = match there(&a, own, &server, &folders) {
            Ok(there) => there,
            Err(why) => return Task::ready(Err(why.describe(&name))),
        };
        let call = Call::Change {
            automation: Box::new(there.clone()),
        };
        let answered = self.call_server(&server, &call);
        cx.spawn(async move |this, cx| {
            let done = answered.await.unwrap_or(Err(NotDone::Dropped));
            done.map_err(|why| why.describe(&name))?;
            let _ = this.update(cx, |this, cx| this.server_took(&server, there, cx));
            Ok(kept(a.id))
        })
    }

    /// Removes automation `id` where it is.
    pub(super) fn delete_automation(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), NotDone>> {
        let Some((server, own)) = self.its_server(id) else {
            let gone = !self.remove_automation(id, window, cx);
            return Task::ready(if gone { Err(NotDone::Gone) } else { Ok(()) });
        };
        let answered = self.call_server(&server, &Call::Remove { id: own });
        cx.spawn(async move |this, cx| {
            let done = answered.await.unwrap_or(Err(NotDone::Dropped));
            if matches!(done, Ok(_) | Err(NotDone::Gone)) {
                let _ = this.update(cx, |this, cx| {
                    let folders = Folders::of(&server, &this.projects);
                    this.automations.servers.drop_one(&server, own);
                    this.automations.servers.show(&server, &folders);
                    cx.notify();
                });
            }
            done.map(|_| ())
        })
    }

    /// Turns automation `id` on or off where it is. The switch of a server's
    /// moves at once, and back when the server did not take it.
    pub(super) fn switch_automation(
        &mut self,
        id: u64,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), NotDone>> {
        let Some((server, own)) = self.its_server(id) else {
            let found = self.set_automation_on(id, on, window, cx);
            return Task::ready(if found { Ok(()) } else { Err(NotDone::Gone) });
        };
        let answered = self.call_server(&server, &Call::SetOn { id: own, on });
        let servers = &mut self.automations.servers;
        if let Some(shown) = servers.shown.get_mut(&server)
            && let Some(e) = shown.entries.iter_mut().find(|e| e.automation.id == id)
        {
            e.automation.on = on;
            servers.changes += 1;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = answered.await.unwrap_or(Err(NotDone::Dropped));
            if done.is_err() {
                let _ = this.update(cx, |this, cx| {
                    let folders = Folders::of(&server, &this.projects);
                    this.automations.servers.show(&server, &folders);
                    cx.notify();
                });
            }
            done.map(|_| ())
        })
    }

    /// Runs the server's automation `id` there, about pull request `pull`
    /// when its trigger names none. Gives the run's id here.
    pub(super) fn run_on_server(
        &mut self,
        id: u64,
        pull: Option<u64>,
        command: Option<remote::Asker>,
        cx: &mut Context<Self>,
    ) -> Option<Task<Result<u64, String>>> {
        let (server, id) = self.its_server(id)?;
        let name = self.automation_server_name(&server);
        let answered = self.call_server(&server, &Call::Run { id, pull, command });
        let slot = self.automations.servers.slot(&server);
        Some(cx.background_executor().spawn(async move {
            let done = answered.await.unwrap_or(Err(NotDone::Dropped));
            let run = done.and_then(|done| {
                let run = done.run.and_then(|run| remote::id_here(slot, run));
                run.ok_or(NotDone::TooOld)
            });
            run.map_err(|why| why.describe(&name))
        }))
    }

    /// Stops run `run` of a server. False for one of this computer.
    pub(super) fn stop_server_run(&mut self, run: u64, cx: &mut Context<Self>) -> bool {
        let Some((server, own)) = self.its_server(run) else {
            return false;
        };
        let automation = self.automation_run(run).map(|r| r.automation);
        let name = self.automation_server_name(&server);
        let answered = self.call_server(&server, &Call::Stop { run: own });
        cx.spawn(async move |this, cx| {
            match answered.await.unwrap_or(Err(NotDone::Dropped)) {
                // One that ended meanwhile needs no stop.
                Ok(_) | Err(NotDone::Gone) => {}
                Err(why) => {
                    let _ = this.update(cx, |this, cx| {
                        let id = automation.unwrap_or_default();
                        this.tell_automation(id, &why.describe(&name), cx);
                    });
                }
            }
        })
        .detach();
        true
    }

    /// Tells the person when what was asked about automation `id` was not
    /// done.
    pub(super) fn tell_when_not_done(
        &self,
        id: u64,
        done: Task<Result<(), NotDone>>,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.automation_server(id) else {
            return;
        };
        let name = self.automation_server_name(&server);
        cx.spawn(async move |this, cx| {
            if let Err(why) = done.await {
                let _ = this.update(cx, |this, cx| {
                    this.tell_automation(id, &why.describe(&name), cx);
                });
            }
        })
        .detach();
    }

    /// Dials the server again, at once rather than when its next
    /// try is due.
    pub(super) fn server_automations_retry(
        &mut self,
        server: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = self.automations.servers.links.get_mut(server) {
            link.trying = true;
        }
        self.servers_try_again(server, window, cx);
        cx.notify();
    }

    fn its_server(&self, id: u64) -> Option<(String, u64)> {
        let (server, own) = self.automations.servers.whose(id)?;
        Some((server.to_string(), own))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Cause;
    use futures::executor::block_on;

    const SERVER: &str = "s1";

    fn folders() -> Folders {
        let folder = |project: &str, place: &str, main| ServerFolder {
            project: project.into(),
            place: place.into(),
            main,
        };
        Folders(vec![
            folder("/code/shop", "/srv/shop-fix", false),
            folder("/code/shop", "/srv/shop", true),
            folder("/code/notes", "/srv/notes", true),
        ])
    }

    fn entry(id: u64, project: &str) -> Entry {
        Entry {
            automation: Automation {
                id,
                name: format!("Number {id}"),
                project: Some(project.into()),
                ..Automation::default()
            },
            ..Entry::default()
        }
    }

    fn sync(list: &[Entry], runs: &[Run]) -> Value {
        json!({ "type": "automation_sync", "whole": true, "list": list, "runs": runs })
    }

    fn told(list: &[Entry], runs: &[Run]) -> ServerAutomations {
        let mut all = ServerAutomations::default();
        // Another server came first, with the same ids.
        all.slot("s0");
        all.connected(SERVER);
        let known = all.known.entry(SERVER.into()).or_default();
        known.take(&sync(list, runs));
        all.links.get_mut(SERVER).unwrap().heard = true;
        all.show(SERVER, &folders());
        all
    }

    #[test]
    fn a_servers_automation_is_under_the_project_here_and_goes_back_as_it_was() {
        let mut e = entry(7, "/srv/shop");
        e.automation.runs_in = RunsIn::Environment("/srv/shop-fix".into());
        let all = told(std::slice::from_ref(&e), &[]);
        let [shown] = all.entries(SERVER) else {
            panic!("one is listed");
        };
        let a = &shown.automation;
        assert_eq!(a.project.as_deref(), Some(Path::new("/code/shop")));
        assert_eq!(a.place, Place::Server(SERVER.into()));
        let env = Remote::env_path(SERVER, "/srv/shop-fix");
        assert_eq!(a.runs_in, RunsIn::Environment(env));
        assert_ne!(a.id, 7, "7 may be one of this computer");
        assert_eq!(all.whose(a.id), Some((SERVER, 7)));
        assert_eq!(all.entry(a.id), Some(shown));

        assert_eq!(there(a, 7, SERVER, &folders()), Ok(e.automation));
    }

    #[test]
    fn a_folder_the_server_does_not_list_still_goes_back() {
        let e = entry(1, "/srv/gone");
        let all = told(std::slice::from_ref(&e), &[]);
        let a = &all.entries(SERVER)[0].automation;
        let folder = a.project.as_deref().and_then(Path::file_name);
        assert_eq!(folder, Some("gone".as_ref()), "what its group is called");
        assert_eq!(there(a, 1, SERVER, &folders()), Ok(e.automation));
    }

    #[test]
    fn one_goes_to_a_server_only_with_its_folders() {
        let a = |project: &str, runs_in| Automation {
            project: Some(project.into()),
            runs_in,
            ..Automation::default()
        };
        let to = |a: &Automation| there(a, 0, SERVER, &folders());
        // The repository's main folder, though a worktree of it comes first.
        let sent = to(&a("/code/shop", RunsIn::NewEachTime)).unwrap();
        assert_eq!(sent.project.as_deref(), Some(Path::new("/srv/shop")));
        assert_eq!(sent.place, Place::ThisComputer, "there, it is its own");
        // Not on that server.
        let refused = to(&a("/code/other", RunsIn::Main));
        assert!(matches!(refused, Err(NotDone::Says(_))), "{refused:?}");
        // An environment of this computer.
        let refused = to(&a("/code/shop", RunsIn::Environment("/code/shop-2".into())));
        assert!(matches!(refused, Err(NotDone::Says(_))), "{refused:?}");
        // A reminder has no project.
        assert!(to(&Automation::default()).is_ok());
    }

    #[test]
    fn runs_are_found_by_their_ids_here() {
        let e = entry(7, "/srv/shop");
        let run = |id| Run::new(id, &e.automation, Cause::Schedule, id * 10);
        let all = told(std::slice::from_ref(&e), &[run(1), run(2)]);
        let id = all.entries(SERVER)[0].automation.id;
        let runs: Vec<u64> = all.history(id).map(|r| r.started).collect();
        assert_eq!(runs, [20, 10], "newest first");
        let newest = all.history(id).next().unwrap();
        assert_eq!(all.run(newest.id), Some(newest));
        assert_eq!(all.history(7).count(), 0, "7 is one of this computer");
    }

    #[test]
    fn a_server_that_is_away_stays_so_until_it_is_connected() {
        let mut all = ServerAutomations::default();
        assert_eq!(all.state(SERVER), ServerState::Reading);
        all.connected(SERVER);
        assert_eq!(all.state(SERVER), ServerState::Reading);
        assert!(!all.is_slow(SERVER), "nothing for the first 400 ms");
        all.links.get_mut(SERVER).unwrap().asked = Instant::now().checked_sub(QUIET);
        assert!(all.is_slow(SERVER));

        all.links.get_mut(SERVER).unwrap().heard = true;
        assert_eq!(all.state(SERVER), ServerState::Ready);
        // The connection drops, and a try fails.
        all.dropped(SERVER, false);
        assert_eq!(all.state(SERVER), ServerState::Reading);
        all.dropped(SERVER, true);
        let away = ServerState::Away { trying: false };
        assert_eq!(all.state(SERVER), away);
        // The next try is not news.
        all.dropped(SERVER, false);
        assert_eq!(all.state(SERVER), away);
        // But the person's own is.
        all.links.get_mut(SERVER).unwrap().trying = true;
        all.dropped(SERVER, false);
        assert_eq!(all.state(SERVER), ServerState::Away { trying: true });
        all.dropped(SERVER, true);
        assert_eq!(all.state(SERVER), away);
        all.connected(SERVER);
        assert_eq!(all.state(SERVER), ServerState::Reading);
    }

    #[test]
    fn an_answer_reaches_who_asked_and_a_drop_tells_them() {
        let mut all = ServerAutomations::default();
        let (first, mut one) = all.ask(SERVER);
        let (second, mut two) = all.ask(SERVER);
        let (_, mut other) = all.ask("s0");
        let done = Done {
            id: Some(3),
            run: None,
        };
        all.answered("s0", first, Err(NotDone::Gone));
        assert_eq!(one.try_recv(), Ok(None), "another server's word");
        all.answered(SERVER, first, Ok(done.clone()));
        assert_eq!(one.try_recv(), Ok(Some(Ok(done))));
        all.dropped(SERVER, false);
        assert_eq!(two.try_recv(), Ok(Some(Err(NotDone::Dropped))));
        assert_eq!(other.try_recv(), Ok(None));
        // Too late: nobody waits.
        all.answered(SERVER, second, Err(NotDone::Gone));
    }

    #[test]
    fn what_a_server_took_shows_before_it_sends_its_list() {
        let mut all = told(&[entry(1, "/srv/shop")], &[]);
        let names = |all: &ServerAutomations| -> Vec<String> {
            let list = all.entries(SERVER).iter();
            list.map(|e| e.automation.name.clone()).collect()
        };
        all.put(SERVER, entry(2, "/srv/notes").automation);
        let mut changed = entry(1, "/srv/shop").automation;
        changed.name = "Changed".into();
        all.put(SERVER, changed);
        all.show(SERVER, &folders());
        assert_eq!(names(&all), ["Changed", "Number 2"]);
        all.drop_one(SERVER, 1);
        all.show(SERVER, &folders());
        assert_eq!(names(&all), ["Number 2"]);
    }

    /// Notes what [`move_to`] does, and refuses what the test says.
    #[derive(Default)]
    struct Fake {
        did: Vec<String>,
        remove: Option<NotDone>,
        add: Option<NotDone>,
        on: Option<NotDone>,
    }

    impl Homes for Fake {
        async fn add(&mut self, a: Automation) -> Result<u64, NotDone> {
            let state = if a.on { "on" } else { "off" };
            self.did.push(format!("add {} {state}", a.id));
            self.add.take().map_or(Ok(20), Err)
        }

        async fn remove(&mut self, id: u64) -> Result<(), NotDone> {
            self.did.push(format!("remove {id}"));
            self.remove.take().map_or(Ok(()), Err)
        }

        async fn turn_on(&mut self, id: u64) -> Result<(), NotDone> {
            self.did.push(format!("turn on {id}"));
            self.on.take().map_or(Ok(()), Err)
        }

        fn name(&self, place: &Place) -> String {
            format!("{place:?}")
        }
    }

    fn moved(mut homes: Fake, on: bool) -> (Result<Kept, String>, String) {
        let a = Automation {
            id: 7,
            on,
            place: Place::Server(SERVER.into()),
            ..Automation::default()
        };
        let kept = block_on(move_to(&mut homes, a, &Place::ThisComputer));
        (kept, homes.did.join(", "))
    }

    #[test]
    fn moving_one_never_has_it_on_twice_nor_loses_it() {
        let done = Ok(Kept { id: 20, note: None });
        let (kept, did) = moved(Fake::default(), true);
        assert_eq!(kept, done);
        assert_eq!(did, "add 0 off, remove 7, turn on 20");
        let (kept, did) = moved(Fake::default(), false);
        assert_eq!(kept, done);
        assert_eq!(did, "add 0 off, remove 7", "one that was off stays off");

        // Not saved there: nothing changes here.
        let add = Some(NotDone::Away);
        let (kept, did) = moved(
            Fake {
                add,
                ..Fake::default()
            },
            true,
        );
        assert!(kept.is_err());
        assert_eq!(did, "add 0 off");

        // Still where it was: the copy goes.
        let remove = Some(NotDone::Says("no".into()));
        let (kept, did) = moved(
            Fake {
                remove,
                ..Fake::default()
            },
            true,
        );
        assert_eq!(kept, Err("no".into()));
        assert_eq!(did, "add 0 off, remove 7, remove 20");

        // Nobody knows whether it is gone: the copy stays, off.
        let remove = Some(NotDone::Dropped);
        let (kept, did) = moved(
            Fake {
                remove,
                ..Fake::default()
            },
            true,
        );
        assert!(kept.is_ok_and(|k| k.id == 20 && k.note.is_some()));
        assert_eq!(did, "add 0 off, remove 7");

        // Someone removed it there meanwhile: it is moved all the same.
        let remove = Some(NotDone::Gone);
        let (kept, _) = moved(
            Fake {
                remove,
                ..Fake::default()
            },
            true,
        );
        assert_eq!(kept, Ok(Kept { id: 20, note: None }));

        let on = Some(NotDone::Dropped);
        let (kept, _) = moved(
            Fake {
                on,
                ..Fake::default()
            },
            true,
        );
        assert!(kept.is_ok_and(|k| k.id == 20 && k.note.is_some()));
    }
}
