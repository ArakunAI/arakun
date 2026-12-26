//! The Artifacts tab: the pages of the environment's `artifacts/` folder, one
//! of them showing live. The page draws itself and its own controls; the tab
//! lists, asks an agent for a new one or a change, reloads, exports and
//! shares one by link.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::arakun_teams::Teams;

use crate::artifacts::ask::{self, Ask};
use crate::artifacts::list::{self, Artifact};
use crate::artifacts::starters::{self, Starter};
use crate::artifacts::{self, DIR, export, server};
use crate::browser::{self, BrowserEvent, BrowserView};
use crate::cloud::{self, ArtifactShare, CloudAccess};
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type};

/// How long a failed export stays on screen.
const ERROR_SHOWS: Duration = Duration::from_secs(4);

/// A page the tab can show: one of the project's, or one that ships with
/// Arakun.
enum Entry {
    Page(Artifact),
    Starter {
        starter: &'static Starter,
        title: String,
        about: String,
    },
}

impl Entry {
    fn title(&self) -> &str {
        match self {
            Entry::Page(a) => &a.title,
            Entry::Starter { title, .. } => title,
        }
    }

    fn about(&self) -> &str {
        match self {
            Entry::Page(a) => &a.about,
            Entry::Starter { about, .. } => about,
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Entry::Page(a) => Some(&a.path),
            Entry::Starter { .. } => None,
        }
    }

    /// The file's name, which is what tells two entries apart.
    fn file(&self) -> String {
        match self {
            Entry::Page(a) => a
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Entry::Starter { starter, .. } => starter.file.to_string(),
        }
    }
}

/// The project's pages, then the starters. A page with a starter's file name
/// stands in for it: that is the copy Change made.
fn order(pages: Vec<Artifact>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = pages.into_iter().map(Entry::Page).collect();
    let taken: Vec<String> = entries.iter().map(Entry::file).collect();
    for starter in starters::ALL {
        if taken.iter().any(|f| f == starter.file) {
            continue;
        }
        let (title, about) = list::meta(starter.source);
        entries.push(Entry::Starter {
            starter,
            title: title.unwrap_or_else(|| starter.file.to_string()),
            about: about.unwrap_or_default(),
        });
    }
    entries
}

/// The first of `pending` that is among `files` now, taken out of `pending`.
fn take_arrived(pending: &mut Vec<PathBuf>, files: &[Option<&Path>]) -> Option<usize> {
    let found = pending
        .iter()
        .enumerate()
        .find_map(|(p, path)| Some((p, files.iter().position(|f| *f == Some(path.as_path()))?)));
    let (p, index) = found?;
    pending.remove(p);
    Some(index)
}

pub struct ArtifactsView {
    entries: Vec<Entry>,
    selected: usize,
    /// The environment whose `artifacts/` folder is listed.
    root: Option<PathBuf>,
    /// The folder as last read; a change on disk reads it again.
    loaded: Vec<(PathBuf, Option<SystemTime>)>,
    /// The page, made the first time the tab draws: it needs a window.
    page: Option<Page>,
    /// The address the page was last sent to.
    showing: Option<String>,
    /// A file of the folder changed since the page loaded.
    stale: bool,
    /// On screen in a window in front. Hidden, the folder is not polled and
    /// the page does not draw.
    shown: bool,
    focus: FocusHandle,
    /// The New artifact or Change prompt, while it is open.
    asking: Option<Asking>,
    /// Files asked for and not written yet; the first of them to appear is
    /// selected.
    pending: Vec<PathBuf>,
    /// Why the last request could not be sent.
    ask_error: Option<String>,
    /// The environment is on a server: `root` holds a copy of its folder
    /// that the shell keeps in step, and its sessions start there.
    on_server: bool,
    /// What the shell says about that copy: the server is away, or too old.
    note: Option<String>,
    exporting: Exporting,
    /// The account, whose session shares an artifact.
    teams: Entity<Teams>,
    sharing: Sharing,
    /// Where the account's request to share stands, once it was needed.
    access: Access,
    /// Counts what `sharing` is about: an answer for an earlier artifact, or
    /// for a row since closed, is dropped.
    share_turn: u64,
    /// The file name of the artifact `sharing` is about: with another one on
    /// screen, the row closes.
    share_for: String,
    /// The service and session `sharing` and `access` belong to. Under
    /// another account, or signed out, both are forgotten.
    share_session: Option<(String, String)>,
    /// Links made too late to show, which could not be taken down.
    leftovers: Vec<Leftover>,
    _account: Subscription,
    _watch: gpui::Task<()>,
}

struct Page {
    view: Entity<BrowserView>,
    _events: Subscription,
}

/// The open prompt row: whether it changes the artifact on screen, and its
/// input.
struct Asking {
    /// For Change, the file name of the artifact on screen when the row
    /// opened: picking another meanwhile must not move the request to it.
    change: Option<String>,
    input: Entity<TextInput>,
    _sub: Subscription,
}

/// The two exports of an artifact.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Html,
    Png,
}

impl Kind {
    fn label(self) -> SharedString {
        match self {
            Kind::Html => t!("artifacts-view-export-html"),
            Kind::Png => t!("artifacts-view-export-png"),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Kind::Html => "html",
            Kind::Png => "png",
        }
    }
}

enum Exporting {
    Idle,
    Busy(Kind),
    Failed(String, Instant),
}

/// Sharing the artifact on screen by link, shown as a row under the toolbar.
enum Sharing {
    Idle,
    /// Asked first: once made, the link is open to anyone who has it.
    Confirm,
    Busy,
    Shared {
        share: ArtifactShare,
        removing: bool,
        /// Why the link could not be removed.
        error: Option<String>,
    },
    /// The account may not share yet; `access` says where its request stands.
    NeedsAccess,
    /// The upload got no answer, and the shares could not be read either: the
    /// page may be up. Sharing again would make a second one, so the row
    /// offers to look again instead.
    Unsure {
        upload: Upload,
        /// What went wrong, in the server's or the network's words.
        said: String,
        checking: bool,
    },
    Failed(String),
}

/// What tells an upload's share from the account's others when its answer was
/// lost: the page's size and when it was sent.
#[derive(Clone, Copy)]
struct Upload {
    size: u64,
    since: u64,
}

/// How an upload ended, when not with its link.
enum Lost {
    Refused(cloud::Error),
    /// No answer, and no list of shares to look in.
    Unsure(Upload, cloud::Error),
}

/// A link made for a row that had closed by then, which could not be taken
/// down. It stays on screen until it is: the page is open to anyone with it.
struct Leftover {
    share: ArtifactShare,
    removing: bool,
    error: Option<String>,
}

/// How long before a link nobody saw is taken down a second time.
const CLEANUP_RETRY: Duration = Duration::from_secs(5);

/// The share an upload made, when it failed in a way that leaves that open:
/// found in the account's shares, known not to be there, or still unknown.
fn after_lost_answer(
    upload: Upload,
    e: cloud::Error,
    shares: Result<Vec<ArtifactShare>, cloud::Error>,
) -> Result<ArtifactShare, Lost> {
    match shares {
        Ok(list) => match cloud::find_share(&list, upload.size, upload.since) {
            Some(share) => Ok(share.clone()),
            None => Err(Lost::Refused(e)),
        },
        Err(cloud::Error::SignedOut) => Err(Lost::Refused(cloud::Error::SignedOut)),
        Err(_) => Err(Lost::Unsure(upload, e)),
    }
}

/// The account's request to share artifacts.
#[derive(Default)]
struct Access {
    /// Where it stands, once the server answered.
    access: Option<CloudAccess>,
    /// Asking, or reading where it stands.
    busy: bool,
    error: Option<String>,
}

/// What a call about the Share row was made for. Its answer counts only while
/// all three still hold: the row was not put in another state, the same
/// artifact is on screen, and the same account is signed in.
struct Ticket {
    turn: u64,
    file: String,
    session: (String, String),
}

/// Whether the answer to `ticket` is still about what is on screen.
fn holds(ticket: &Ticket, turn: u64, file: &str, session: Option<&(String, String)>) -> bool {
    ticket.turn == turn && ticket.file == file && session == Some(&ticket.session)
}

/// The Share row's words when the account must sign in first.
fn sign_in() -> String {
    t!("artifacts-view-share-sign-in").into()
}

/// What sharing is and where the account's request stands. Until the account
/// has asked, the line starts by saying what sharing is.
fn access_line(access: Option<&CloudAccess>, now: u64) -> String {
    let by_hand = || t!("artifacts-view-access-by-hand").into();
    let Some(a) = access else {
        return by_hand();
    };
    match a.status.as_str() {
        "pending" => t!("artifacts-view-access-pending").into(),
        "granted" => t!("artifacts-view-access-granted").into(),
        _ if !a.github => t!("artifacts-view-access-needs-github").into(),
        "declined" => match a.retry_at.filter(|t| *t > now) {
            Some(t) => {
                let days = (t - now).div_ceil(86_400);
                t!("artifacts-view-access-declined-wait", days = days).into()
            }
            None => t!("artifacts-view-access-declined").into(),
        },
        _ => by_hand(),
    }
}

/// Whether the account may ask now. Before the server said where the request
/// stands, asking is allowed: the server refuses what it must.
fn can_ask(access: Option<&CloudAccess>, now: u64) -> bool {
    access.is_none_or(|a| a.github && crate::servers_view::can_ask(a, now))
}

/// The fixture's account: no sharing yet, and a pending request once asked.
fn fixture_access(asked: bool) -> CloudAccess {
    CloudAccess {
        status: if asked { "pending" } else { "none" }.into(),
        github: true,
        ..Default::default()
    }
}

/// What the tab asks the shell for.
pub enum ArtifactsEvent {
    /// A session with this title and first prompt.
    Ask { title: String, prompt: String },
    /// Bring the copy of a server's folder up to date: the tab is on screen.
    Sync,
    /// A link of the page that opens in a tab of its own.
    Browse(String),
}

impl EventEmitter<ArtifactsEvent> for ArtifactsView {}

impl ArtifactsView {
    pub fn new(teams: Entity<Teams>, cx: &mut Context<Self>) -> Self {
        // Saving a page shows it: the folder is checked twice a second, while
        // the tab is on screen. A server's is asked for every two seconds.
        let watch = cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                tick = tick.wrapping_add(1);
                let alive = this.update(cx, |v, cx| {
                    if v.shown && v.on_server && tick.is_multiple_of(4) {
                        cx.emit(ArtifactsEvent::Sync);
                    }
                    if v.shown && v.changed_on_disk() {
                        v.reload();
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // A link belongs to the account that made it: under another one, or
        // signed out, the row closes and the request is read again.
        let account = cx.observe(&teams, |v, teams, cx| {
            let now = teams.read(cx).session();
            v.account_changed(now, cx);
        });
        let mut view = Self {
            entries: Vec::new(),
            selected: 0,
            root: None,
            loaded: Vec::new(),
            page: None,
            showing: None,
            stale: false,
            shown: false,
            focus: cx.focus_handle(),
            asking: None,
            pending: Vec::new(),
            ask_error: None,
            on_server: false,
            note: None,
            exporting: Exporting::Idle,
            teams,
            sharing: Sharing::Idle,
            access: Access::default(),
            share_turn: 0,
            share_for: String::new(),
            share_session: None,
            leftovers: Vec::new(),
            _account: account,
            _watch: watch,
        };
        view.reload();
        view
    }

    pub fn focus(&self, window: &mut Window, cx: &mut gpui::App) {
        window.focus(&self.focus, cx);
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// The shell says whether this tab is on screen in a window in front.
    /// Coming back, it catches up with what was saved meanwhile.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        if let Some(page) = &self.page {
            page.view.update(cx, |p, cx| p.set_visible(shown, cx));
        }
        if shown && self.changed_on_disk() {
            self.reload();
        }
        if shown && self.on_server {
            cx.emit(ArtifactsEvent::Sync);
        }
        cx.notify();
    }

    /// Lists the artifacts of `root`'s `artifacts/` folder. `on_server`:
    /// `root` is the copy of a server's environment.
    pub fn set_root(&mut self, root: PathBuf, on_server: bool, cx: &mut Context<Self>) {
        if self.root.as_ref() != Some(&root) {
            // Requests belong to the environment they were made in.
            self.pending.clear();
            self.asking = None;
            self.ask_error = None;
            self.note = None;
            self.root = Some(root);
            self.on_server = on_server;
            // Another environment's list: start at its first artifact, not at
            // the one of the same name.
            self.entries.clear();
            self.reload();
            if on_server && self.shown {
                cx.emit(ArtifactsEvent::Sync);
            }
            cx.notify();
        }
    }

    /// What the shell says about the copy of a server's folder, or nothing
    /// once it is up to date.
    pub fn set_note(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        if self.note != note {
            self.note = note;
            cx.notify();
        }
    }

    /// The folder this tab lists, when it is the copy of a server's.
    pub fn server_copy(&self) -> Option<&Path> {
        self.root.as_deref().filter(|_| self.on_server)
    }

    /// Shows the page `file` of the folder. One the agent has not written
    /// yet shows once it appears.
    pub fn show_file(&mut self, file: &Path, cx: &mut Context<Self>) {
        if self.changed_on_disk() {
            self.reload();
        }
        match self.entries.iter().position(|e| e.path() == Some(file)) {
            Some(i) => self.select(i),
            None if !self.pending.iter().any(|p| p == file) => self.pending.push(file.into()),
            None => {}
        }
        cx.notify();
    }

    fn dir(&self) -> Option<PathBuf> {
        self.root.as_ref().map(|r| r.join(DIR))
    }

    fn changed_on_disk(&self) -> bool {
        self.dir()
            .is_some_and(|dir| list::signature(&dir) != self.loaded)
    }

    fn reload(&mut self) {
        let current = self.entries.get(self.selected).map(Entry::file);
        let (pages, loaded) = match self.dir() {
            Some(dir) => (list::read(&dir), list::signature(&dir)),
            None => Default::default(),
        };
        // A reload only matters to a page that came from the folder.
        self.stale = loaded != self.loaded;
        self.loaded = loaded;
        let entries = order(pages);
        // Stay on the artifact that was showing, found by its file name.
        self.selected = current
            .and_then(|file| entries.iter().position(|e| e.file() == file))
            .unwrap_or(0);
        // Artifacts asked for have appeared: show the first, once.
        let files: Vec<Option<&Path>> = entries.iter().map(Entry::path).collect();
        if let Some(i) = take_arrived(&mut self.pending, &files) {
            self.selected = i;
        }
        self.entries = entries;
    }

    /// The address of the artifact on screen.
    fn address(&self) -> Result<String, String> {
        match self.entries.get(self.selected) {
            Some(Entry::Page(a)) => {
                let root = self
                    .root
                    .as_ref()
                    .ok_or_else(|| t!("artifacts-view-no-environment").to_string())?;
                artifacts::url(root, &a.path)
            }
            Some(Entry::Starter { starter, .. }) => server::starter_url(starter.file),
            None => Err(t!("artifacts-view-no-artifact").into()),
        }
    }

    /// Makes the page when it is missing, and sends it to the artifact on
    /// screen when it shows another, or the same before it was saved again.
    fn sync_page(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page.get_or_insert_with(|| {
            let view = cx.new(|cx| BrowserView::bare(String::new(), window, cx));
            let events = cx.subscribe(&view, |_, view, ev: &BrowserEvent, cx| match ev {
                BrowserEvent::OpenInNewTab(url) => cx.emit(ArtifactsEvent::Browse(url.clone())),
                // A page that follows `prefers-color-scheme` gets Arakun's, not
                // the desktop's: it sits inside the app. Said again on every
                // load, at its start so the page does not flash the other one.
                BrowserEvent::LoadingChanged(_) => {
                    let scheme = if theme::is_light() { "light" } else { "dark" };
                    view.update(cx, |p, _| {
                        // Nothing waits for the answer.
                        drop(p.devtools(
                            "Emulation.setEmulatedMedia",
                            serde_json::json!({
                                "features": [{ "name": "prefers-color-scheme", "value": scheme }]
                            }),
                        ));
                    });
                }
                _ => {}
            });
            Page {
                view,
                _events: events,
            }
        });
        let stale = std::mem::take(&mut self.stale);
        if self.showing.as_deref() != Some(address) {
            self.showing = Some(address.to_string());
            page.view.update(cx, |p, cx| p.navigate(address, cx));
            crate::telemetry::count(crate::telemetry::Counter::ArtifactOpened);
        } else if stale {
            page.view.update(cx, |p, cx| p.reload(cx));
        }
    }

    fn select(&mut self, i: usize) {
        self.selected = i;
        self.stale = false;
    }

    /// Opens the prompt row for a new artifact, or for a change to this one.
    fn open_ask(&mut self, change: bool, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if change {
            t!("artifacts-view-ask-change")
        } else {
            t!("artifacts-view-ask-new")
        };
        let input = cx.new(|cx| TextInput::new(placeholder, cx));
        let sub = cx.subscribe(&input, |this, input, ev: &InputEvent, cx| match ev {
            InputEvent::Submit => {
                let words = input.read(cx).text().trim().to_string();
                if !words.is_empty() {
                    this.send_ask(words, cx);
                }
            }
            InputEvent::Cancel => {
                this.asking = None;
                cx.notify();
            }
            _ => {}
        });
        window.focus(&input.focus_handle(cx), cx);
        let change = change
            .then(|| self.entries.get(self.selected))
            .flatten()
            .map(Entry::file);
        self.asking = Some(Asking {
            change,
            input,
            _sub: sub,
        });
        self.ask_error = None;
        cx.notify();
    }

    /// Works out the file, then asks the shell for a session that writes it.
    fn send_ask(&mut self, words: String, cx: &mut Context<Self>) {
        let change = self.asking.as_ref().and_then(|a| a.change.clone());
        match self.ask_for(words, change) {
            Ok(ask) => {
                self.asking = None;
                self.ask_error = None;
                cx.emit(ArtifactsEvent::Ask {
                    title: ask::title(&ask),
                    prompt: ask::prompt(&ask, self.on_server),
                });
            }
            Err(e) => self.ask_error = Some(e),
        }
        cx.notify();
    }

    fn ask_for(&mut self, words: String, change: Option<String>) -> Result<Ask, String> {
        let root = self
            .root
            .clone()
            .ok_or_else(|| t!("artifacts-view-no-environment").to_string())?;
        let dir = root.join(DIR);
        let rel = |p: &Path| p.strip_prefix(&root).unwrap_or(p).to_path_buf();
        let mkdir = || std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()));
        let Some(file) = change else {
            mkdir()?;
            let path = ask::free_path_except(&dir, &ask::slug(&words), &self.pending);
            self.pending.push(path.clone());
            return Ok(Ask::New {
                path: rel(&path),
                words,
            });
        };
        let entry = self
            .entries
            .iter()
            .find(|e| e.file() == file)
            .ok_or_else(|| t!("artifacts-view-ask-gone").to_string())?;
        match entry {
            Entry::Page(a) => Ok(Ask::Change {
                path: rel(&a.path),
                words,
                copied_from: None,
            }),
            // The copy would be written here, not on the server.
            Entry::Starter { .. } if self.on_server => {
                Err(t!("artifacts-view-ask-starter-on-server").into())
            }
            // Never edited where it ships: the project gets its own copy,
            // under the same file name, so it takes the starter's place.
            Entry::Starter { starter, title, .. } => {
                mkdir()?;
                let path = dir.join(starter.file);
                std::fs::write(&path, starter.source)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(Ask::Change {
                    path: rel(&path),
                    words,
                    copied_from: Some(title.clone()),
                })
            }
        }
    }

    /// Asks where to save, then writes the artifact on screen there.
    fn export(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(self.selected) else {
            return;
        };
        let name = export_name(&entry.file(), kind);
        let job = match (kind, entry) {
            (Kind::Html, Entry::Page(a)) => Job::Page(a.path.clone()),
            (Kind::Html, Entry::Starter { starter, .. }) => Job::Source(starter.source),
            (Kind::Png, _) => {
                let Some(page) = &self.page else {
                    return;
                };
                let shot = page.view.update(cx, |p, _| {
                    p.devtools(
                        "Page.captureScreenshot",
                        serde_json::json!({ "format": "png" }),
                    )
                });
                Job::Shot(shot)
            }
        };
        let dir = self.root.clone().unwrap_or_else(crate::platform::home);
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Some(path) = rx.await.ok().and_then(|r| r.ok()).flatten() else {
                return;
            };
            let _ = this.update(cx, |v, cx| {
                v.exporting = Exporting::Busy(kind);
                cx.notify();
            });
            let result = match job.bytes(cx).await {
                Ok(bytes) => {
                    cx.background_spawn(async move {
                        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |v, cx| {
                v.exporting = match result {
                    Ok(()) => Exporting::Idle,
                    Err(e) => Exporting::Failed(e, Instant::now()),
                };
                cx.notify();
            });
            // Comes back to clear the error once its time is up.
            cx.background_executor().timer(ERROR_SHOWS).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

impl ArtifactsView {
    /// Puts the Share row in a new state, for the artifact on screen. What a
    /// call started before it answers is dropped.
    fn set_sharing(&mut self, sharing: Sharing, cx: &mut Context<Self>) {
        self.share_turn += 1;
        self.share_for = self.on_screen();
        self.share_session = self.teams.read(cx).session();
        self.sharing = sharing;
        cx.notify();
    }

    /// The file name of the artifact on screen, or nothing.
    fn on_screen(&self) -> String {
        (self.entries.get(self.selected)).map_or_else(String::new, Entry::file)
    }

    /// The account signed in changed, or signed out: what the row shows was
    /// the other account's.
    fn account_changed(&mut self, now: Option<(String, String)>, cx: &mut Context<Self>) {
        if self.share_session == now {
            return;
        }
        self.share_turn += 1;
        self.share_session = now;
        self.sharing = Sharing::Idle;
        self.access = Access::default();
        // The other account's: its own list of shares still has them.
        self.leftovers.clear();
        cx.notify();
    }

    /// A ticket for a call made now, with `session`.
    fn ticket(&self, session: (String, String)) -> Ticket {
        Ticket {
            turn: self.share_turn,
            file: self.on_screen(),
            session,
        }
    }

    fn ticket_holds(&self, ticket: &Ticket, cx: &Context<Self>) -> bool {
        let session = self.teams.read(cx).session();
        holds(ticket, self.share_turn, &self.on_screen(), session.as_ref())
    }

    /// The Share button: asks first, or says what stands in the way.
    fn open_share(&mut self, cx: &mut Context<Self>) {
        let next = match (&self.sharing, self.teams.read(cx).session()) {
            // Pressed again, the row closes.
            (Sharing::Confirm | Sharing::Failed(_) | Sharing::NeedsAccess, _) => Sharing::Idle,
            // Not while it is unknown whether the last upload made a link:
            // another would be a second page.
            (Sharing::Busy | Sharing::Shared { .. } | Sharing::Unsure { .. }, _) => return,
            (Sharing::Idle, None) => Sharing::Failed(sign_in()),
            (Sharing::Idle, Some(_)) => Sharing::Confirm,
        };
        self.set_sharing(next, cx);
    }

    /// Uploads the artifact on screen as one file and copies its link.
    fn share(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(self.selected) else {
            return;
        };
        let Some((base, session)) = self.teams.read(cx).session() else {
            self.set_sharing(Sharing::Failed(sign_in()), cx);
            return;
        };
        let title = entry.title().to_string();
        let job = match entry {
            Entry::Page(a) => Job::Page(a.path.clone()),
            Entry::Starter { starter, .. } => Job::Source(starter.source),
        };
        self.set_sharing(Sharing::Busy, cx);
        let ticket = self.ticket((base.clone(), session.clone()));
        cx.spawn(async move |this, cx| {
            let result = match job.bytes(cx).await {
                Ok(page) => {
                    cx.background_spawn(async move {
                        // The fixture's session is made up: its account has
                        // not been given sharing.
                        if crate::arakun_teams::fixture().is_some() {
                            return Err(Lost::Refused(cloud::Error::Refused(
                                cloud::ARTIFACTS_ACCESS_REQUIRED.into(),
                            )));
                        }
                        let upload = Upload {
                            size: page.len() as u64,
                            since: crate::model::unix_now(),
                        };
                        match cloud::share_artifact(&base, &session, &title, page) {
                            Ok(share) => Ok(share),
                            // The page may be up all the same: look for it.
                            Err(e) if cloud::share_answer_lost(&e) => {
                                let shares = cloud::artifact_shares(&base, &session);
                                after_lost_answer(upload, e, shares)
                            }
                            Err(e) => Err(Lost::Refused(e)),
                        }
                    })
                    .await
                }
                Err(e) => Err(Lost::Refused(cloud::Error::Refused(e))),
            };
            let _ = this.update(cx, |v, cx| {
                if !v.ticket_holds(&ticket, cx) {
                    // The row closed, another artifact is on screen or
                    // another account is signed in. Nobody saw this link, so
                    // it is taken down rather than left open and unlisted.
                    if let Ok(share) = result {
                        v.take_down_unseen(share, ticket.session.clone(), cx);
                    }
                    // Still this call's row: "Sharing…" must not stay.
                    if v.share_turn == ticket.turn {
                        v.set_sharing(Sharing::Idle, cx);
                    }
                    return;
                }
                match result {
                    Ok(share) => {
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(share.url.clone()),
                        );
                        let shared = Sharing::Shared {
                            share,
                            removing: false,
                            error: None,
                        };
                        v.set_sharing(shared, cx);
                    }
                    Err(Lost::Unsure(upload, e)) => {
                        let said = crate::redact::text(&e.to_string()).into_owned();
                        let unsure = Sharing::Unsure {
                            upload,
                            said,
                            checking: false,
                        };
                        v.set_sharing(unsure, cx);
                    }
                    Err(Lost::Refused(e)) if cloud::needs_artifacts_access(&e) => {
                        v.set_sharing(Sharing::NeedsAccess, cx);
                        v.access_call(false, cx);
                    }
                    Err(Lost::Refused(cloud::Error::SignedOut)) => {
                        v.teams.update(cx, |t, cx| t.session_ended(cx));
                        v.set_sharing(Sharing::Failed(sign_in()), cx);
                    }
                    Err(Lost::Refused(e)) => {
                        // The server's words, which may hold what redaction hides.
                        let said = crate::redact::text(&e.to_string()).into_owned();
                        v.set_sharing(Sharing::Failed(said), cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Looks again for the share of an upload whose answer was lost.
    fn check_upload(&mut self, cx: &mut Context<Self>) {
        let Sharing::Unsure {
            upload, checking, ..
        } = &mut self.sharing
        else {
            return;
        };
        let Some((base, session)) = self.teams.read(cx).session() else {
            self.set_sharing(Sharing::Failed(sign_in()), cx);
            return;
        };
        let upload = *upload;
        *checking = true;
        cx.notify();
        let ticket = self.ticket((base.clone(), session.clone()));
        cx.spawn(async move |this, cx| {
            let shares = cx
                .background_spawn(async move { cloud::artifact_shares(&base, &session) })
                .await;
            let _ = this.update(cx, |v, cx| {
                if !v.ticket_holds(&ticket, cx) {
                    return;
                }
                match shares {
                    Ok(list) => match cloud::find_share(&list, upload.size, upload.since) {
                        Some(share) => {
                            cx.write_clipboard(
                                gpui::ClipboardKind::Standard,
                                ClipboardItem::new_string(share.url.clone()),
                            );
                            let shared = Sharing::Shared {
                                share: share.clone(),
                                removing: false,
                                error: None,
                            };
                            v.set_sharing(shared, cx);
                        }
                        None => v.set_sharing(
                            Sharing::Failed(t!("artifacts-view-share-lost").into()),
                            cx,
                        ),
                    },
                    Err(cloud::Error::SignedOut) => {
                        v.teams.update(cx, |t, cx| t.session_ended(cx));
                        v.set_sharing(Sharing::Failed(sign_in()), cx);
                    }
                    Err(e) => {
                        if let Sharing::Unsure { said, checking, .. } = &mut v.sharing {
                            *said = crate::redact::text(&e.to_string()).into_owned();
                            *checking = false;
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Takes down a link nobody saw: its row had closed, another artifact was
    /// on screen or another account signed in by the time it was made. Tried
    /// twice; a link that is still up then stays on screen until it is not,
    /// because its page is open to anyone who has it.
    fn take_down_unseen(
        &mut self,
        share: ArtifactShare,
        with: (String, String),
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut gone = false;
            for attempt in 0..2 {
                if attempt > 0 {
                    cx.background_executor().timer(CLEANUP_RETRY).await;
                }
                let (base, session, id) = (with.0.clone(), with.1.clone(), share.id.clone());
                gone = cx
                    .background_spawn(async move {
                        cloud::unshare_artifact(&base, &session, &id).is_ok()
                    })
                    .await;
                if gone {
                    break;
                }
            }
            if gone {
                return;
            }
            let _ = this.update(cx, |v, cx| {
                // Only for the account that made it; another one's shares are its own.
                if v.teams.read(cx).session().as_ref() != Some(&with) {
                    return;
                }
                v.leftovers.push(Leftover {
                    share,
                    removing: false,
                    error: None,
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Tries again to take down a link that could not be removed.
    fn remove_leftover(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(left) = self.leftovers.iter_mut().find(|l| l.share.id == id) else {
            return;
        };
        let Some((base, session)) = self.teams.read(cx).session() else {
            left.error = Some(sign_in());
            cx.notify();
            return;
        };
        left.removing = true;
        left.error = None;
        cx.notify();
        let asked = (base.clone(), session.clone());
        cx.spawn(async move |this, cx| {
            let call_id = id.clone();
            let result = cx
                .background_spawn(async move { cloud::unshare_artifact(&base, &session, &call_id) })
                .await;
            let _ = this.update(cx, |v, cx| {
                if v.teams.read(cx).session().as_ref() != Some(&asked) {
                    return;
                }
                match result {
                    Ok(()) => v.leftovers.retain(|l| l.share.id != id),
                    Err(e) => {
                        if let Some(left) = v.leftovers.iter_mut().find(|l| l.share.id == id) {
                            left.removing = false;
                            left.error = Some(crate::redact::text(&e.to_string()).into_owned());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// One row for each link that could not be taken down, whatever artifact
    /// is on screen.
    fn leftover_rows(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        (self.leftovers.iter().enumerate())
            .map(|(i, left)| {
                let (url, id) = (left.share.url.clone(), left.share.id.clone());
                let removing = left.removing;
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui::sp(10.))
                    .child(ui::text(
                        Type::Body,
                        theme::error().into(),
                        t!("artifacts-view-leftover", title = left.share.title.clone()),
                    ))
                    .child(div().flex_1().min_w_0().child(ui::text(
                        Type::Mono,
                        theme::text(),
                        url.clone(),
                    )))
                    .child(
                        ui::button_with(
                            ("artifact-leftover-copy", i),
                            Some("copy01"),
                            t!("artifacts-view-copy-link"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_clipboard(
                                gpui::ClipboardKind::Standard,
                                ClipboardItem::new_string(url.clone()),
                            );
                        }),
                    )
                    .child(
                        ui::button(
                            ("artifact-leftover-remove", i),
                            if removing {
                                t!("artifacts-view-removing")
                            } else {
                                t!("artifacts-view-remove-link")
                            },
                            ButtonKind::Outline,
                            !removing,
                        )
                        .when(!removing, |b| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_leftover(id.clone(), cx);
                            }))
                        }),
                    )
                    .when_some(left.error.clone(), |d, e| {
                        d.child(ui::text(Type::Caption, theme::error().into(), e))
                    })
            })
            .collect()
    }

    /// Removes the link just made: it stops working for everyone.
    fn stop_sharing(&mut self, cx: &mut Context<Self>) {
        let Sharing::Shared {
            share,
            removing,
            error,
        } = &mut self.sharing
        else {
            return;
        };
        let Some((base, session)) = self.teams.read(cx).session() else {
            *error = Some(sign_in());
            cx.notify();
            return;
        };
        *removing = true;
        *error = None;
        let id = share.id.clone();
        let ticket = self.ticket((base.clone(), session.clone()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { cloud::unshare_artifact(&base, &session, &id) })
                .await;
            let _ = this.update(cx, |v, cx| {
                if !v.ticket_holds(&ticket, cx) {
                    return;
                }
                match result {
                    Ok(()) => v.set_sharing(Sharing::Idle, cx),
                    Err(e) => {
                        if let Sharing::Shared {
                            removing, error, ..
                        } = &mut v.sharing
                        {
                            *removing = false;
                            *error = Some(crate::redact::text(&e.to_string()).into_owned());
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Reads where the account's request to share stands or, with `ask`,
    /// makes the request first. A refused ask (already pending, or granted
    /// since) reads where it stands instead, so the line is never stale.
    fn access_call(&mut self, ask: bool, cx: &mut Context<Self>) {
        if self.access.busy {
            return;
        }
        let Some((base, session)) = self.teams.read(cx).session() else {
            return;
        };
        self.access.busy = true;
        self.access.error = None;
        cx.notify();
        let asked = (base.clone(), session.clone());
        cx.spawn(async move |this, cx| {
            let answer = cx
                .background_spawn(async move {
                    if crate::arakun_teams::fixture().is_some() {
                        return Ok(fixture_access(ask));
                    }
                    let asked = if ask {
                        cloud::ask_artifacts_access(&base, &session, "")
                    } else {
                        cloud::artifacts_access(&base, &session)
                    };
                    match asked {
                        Err(cloud::Error::Refused(why)) if ask => {
                            cloud::artifacts_access(&base, &session)
                                .map_err(|_| cloud::Error::Refused(why))
                        }
                        other => other,
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                // An answer about another account's request says nothing here.
                if v.teams.read(cx).session().as_ref() != Some(&asked) {
                    return;
                }
                v.access.busy = false;
                match answer {
                    Ok(access) => v.access.access = Some(access),
                    Err(cloud::Error::SignedOut) => {
                        v.teams.update(cx, |t, cx| t.session_ended(cx));
                        v.access.error = Some(sign_in());
                    }
                    Err(cloud::Error::NeedsGitHub) => {
                        v.access.error = Some(t!("artifacts-view-ask-needs-github").into());
                    }
                    // Only an ask the person made says what went wrong.
                    Err(e) if ask => {
                        v.access.error = Some(crate::redact::text(&e.to_string()).into_owned());
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The row under the toolbar while the artifact on screen is being shared.
    fn share_row(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let row = || div().flex().flex_wrap().items_center().gap(ui::sp(10.));
        let words = |text: String| ui::text(Type::Body, theme::text_subtle(), text);
        let failed = |text: String| ui::text(Type::Caption, theme::error().into(), text);
        Some(match &self.sharing {
            Sharing::Idle | Sharing::Busy => return None,
            Sharing::Confirm => row()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(words(t!("artifacts-view-share-confirm").into())),
                )
                .child(
                    ui::button(
                        "artifact-share-make",
                        t!("artifacts-view-create-link"),
                        ButtonKind::Primary,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.share(cx))),
                )
                .child(
                    ui::button(
                        "artifact-share-cancel",
                        t!("artifacts-view-cancel"),
                        ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_sharing(Sharing::Idle, cx);
                    })),
                ),
            Sharing::Shared {
                share,
                removing,
                error,
            } => {
                let url = share.url.clone();
                row()
                    .child(words(t!("artifacts-view-link-copied").into()))
                    .child(div().flex_1().min_w_0().child(ui::text(
                        Type::Mono,
                        theme::text(),
                        share.url.clone(),
                    )))
                    .child(
                        ui::button_with(
                            "artifact-share-copy",
                            Some("copy01"),
                            t!("artifacts-view-copy-link"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_clipboard(
                                gpui::ClipboardKind::Standard,
                                ClipboardItem::new_string(url.clone()),
                            );
                        }),
                    )
                    .child(
                        ui::button(
                            "artifact-share-stop",
                            if *removing {
                                t!("artifacts-view-removing")
                            } else {
                                t!("artifacts-view-stop-sharing")
                            },
                            ButtonKind::Outline,
                            !removing,
                        )
                        .when(!removing, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.stop_sharing(cx)))
                        })
                        .tooltip(ui::tip_text(t!("artifacts-view-stop-sharing-tip"))),
                    )
                    .when_some(error.clone(), |d, e| d.child(failed(e)))
            }
            Sharing::NeedsAccess => {
                let now = crate::model::unix_now();
                let access = self.access.access.as_ref();
                let line = match &self.access.error {
                    Some(e) => e.clone(),
                    None => access_line(access, now),
                };
                let busy = self.access.busy;
                row()
                    .child(div().flex_1().min_w_0().child(words(line)))
                    .when(can_ask(access, now), |d| {
                        d.child(
                            ui::button(
                                "artifact-share-ask",
                                if busy {
                                    t!("artifacts-view-asking")
                                } else {
                                    t!("artifacts-view-request-access")
                                },
                                ButtonKind::Primary,
                                !busy,
                            )
                            .when(!busy, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| this.access_call(true, cx)))
                            }),
                        )
                    })
            }
            Sharing::Unsure { said, checking, .. } => {
                let checking = *checking;
                row()
                    .child(div().flex_1().min_w_0().child(failed(
                        t!("artifacts-view-share-unsure", said = said.clone()).into(),
                    )))
                    .child(
                        ui::button(
                            "artifact-share-check",
                            if checking {
                                t!("artifacts-view-checking")
                            } else {
                                t!("artifacts-view-check-again")
                            },
                            ButtonKind::Primary,
                            !checking,
                        )
                        .when(!checking, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.check_upload(cx)))
                        }),
                    )
            }
            Sharing::Failed(e) => row().child(failed(e.clone())),
        })
    }
}

/// What an export writes, worked out before the save dialog opens so it is
/// the artifact that was on screen then.
enum Job {
    /// A page of the project, with the files beside it written in.
    Page(PathBuf),
    /// A starter: one file as it ships.
    Source(&'static str),
    /// The page's own picture of itself, on its way.
    Shot(futures::channel::oneshot::Receiver<Result<serde_json::Value, String>>),
}

impl Job {
    async fn bytes(self, cx: &mut gpui::AsyncApp) -> Result<Vec<u8>, String> {
        match self {
            Job::Source(source) => Ok(source.as_bytes().to_vec()),
            Job::Page(path) => {
                cx.background_spawn(async move {
                    let html = std::fs::read_to_string(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    let dir = path.parent().unwrap_or(Path::new("."));
                    Ok(export::standalone(&html, dir).html.into_bytes())
                })
                .await
            }
            Job::Shot(shot) => {
                let reply = shot
                    .await
                    .map_err(|_| t!("artifacts-view-shot-gone").to_string())??;
                let data = reply
                    .get("data")
                    .and_then(|d| d.as_str())
                    .ok_or_else(|| t!("artifacts-view-shot-empty").to_string())?;
                base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|e| {
                        t!("artifacts-view-shot-unreadable", error = e.to_string()).to_string()
                    })
            }
        }
    }
}

/// The file name the save dialog starts with.
fn export_name(file: &str, kind: Kind) -> String {
    let stem = file
        .rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .to_string();
    let stem = if stem.is_empty() {
        "artifact".into()
    } else {
        stem
    };
    format!("{stem}.{}", kind.extension())
}

impl gpui::Focusable for ArtifactsView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ArtifactsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let address = self.address();
        if let Ok(address) = &address {
            self.sync_page(address, window, cx);
        }
        if let Exporting::Failed(_, at) = &self.exporting
            && at.elapsed() > ERROR_SHOWS
        {
            self.exporting = Exporting::Idle;
        }

        // The Share row is about one artifact: with another on screen it closes.
        if !matches!(self.sharing, Sharing::Idle) && self.share_for != self.on_screen() {
            self.share_turn += 1;
            self.sharing = Sharing::Idle;
        }
        let share_row = self.share_row(cx);
        let leftover_rows = self.leftover_rows(cx);

        let entry = self.entries.get(self.selected);
        let title = entry.map_or("Artifacts", Entry::title).to_string();
        let about = entry.map_or("", Entry::about).to_string();
        let file = entry.and_then(Entry::path).map(|p| {
            match self.root.as_ref().and_then(|r| p.strip_prefix(r).ok()) {
                Some(rel) => rel.display().to_string(),
                None => p.display().to_string(),
            }
        });
        let ships = matches!(entry, Some(Entry::Starter { .. }));

        // ---- toolbar -------------------------------------------------------------
        let mut picker = ui::segmented();
        for (i, e) in self.entries.iter().enumerate() {
            picker = picker.child(
                ui::segment(
                    ("artifact", i),
                    None,
                    e.title().to_string(),
                    i == self.selected,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select(i);
                    cx.notify();
                })),
            );
        }
        let new = ui::button_with(
            "artifact-new",
            Some("add01"),
            t!("artifacts-view-new"),
            ButtonKind::Outline,
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_ask(false, window, cx)));
        let change = ui::button_with(
            "artifact-change",
            Some("pencil-edit01"),
            t!("artifacts-view-change"),
            ButtonKind::Outline,
            entry.is_some(),
        )
        .when(entry.is_some(), |b| {
            b.on_click(cx.listener(|this, _, window, cx| this.open_ask(true, window, cx)))
        })
        .when(ships, |b| {
            b.tooltip(ui::tip_text(t!("artifacts-view-change-starter-tip")))
        });
        let can_reload = address.is_ok() && self.page.is_some();
        let reload = ui::button_with(
            "artifact-reload",
            Some("refresh01"),
            t!("artifacts-view-reload"),
            ButtonKind::Outline,
            can_reload,
        )
        .when(can_reload, |b| {
            b.on_click(cx.listener(|this, _, _, cx| {
                if let Some(page) = &this.page {
                    page.view.update(cx, |p, cx| p.reload(cx));
                }
            }))
        });
        let open_url = address.clone().ok();
        let open = ui::button_with(
            "artifact-open",
            Some("link-square02"),
            t!("artifacts-view-open-browser"),
            ButtonKind::Outline,
            open_url.is_some(),
        )
        .when_some(open_url, |b, url| {
            b.on_click(move |_, _, cx| cx.open_url(&url))
        });
        let busy = matches!(self.exporting, Exporting::Busy(_));
        let export_failed = match &self.exporting {
            Exporting::Failed(e, _) => Some(e.clone()),
            _ => None,
        };
        let exports = [Kind::Html, Kind::Png].map(|kind| {
            let label = match &self.exporting {
                Exporting::Busy(k) if *k == kind => t!("artifacts-view-exporting"),
                _ => kind.label(),
            };
            // A picture comes from the page, which only a build with the
            // browser draws.
            let possible = entry.is_some() && (kind == Kind::Html || browser::ENABLED);
            let enabled = possible && !busy;
            ui::button_with(
                ("artifact-export", kind as usize),
                Some("download04"),
                label,
                ButtonKind::Outline,
                enabled,
            )
            .when(enabled, |b| {
                b.on_click(cx.listener(move |this, _, _, cx| this.export(kind, cx)))
            })
            .when(!possible && entry.is_some(), |b| {
                b.tooltip(ui::tip_text(t!("artifacts-view-export-no-browser-tip")))
            })
        });
        let sharing = matches!(self.sharing, Sharing::Busy);
        let can_share = entry.is_some()
            && !sharing
            && !matches!(
                self.sharing,
                Sharing::Shared { .. } | Sharing::Unsure { .. }
            );
        let share = ui::button_with(
            "artifact-share",
            Some("share02"),
            if sharing {
                t!("artifacts-view-sharing")
            } else {
                t!("artifacts-view-share")
            },
            ButtonKind::Outline,
            can_share,
        )
        .when(can_share, |b| {
            b.on_click(cx.listener(|this, _, _, cx| this.open_share(cx)))
        })
        .tooltip(ui::tip_text(t!("artifacts-view-share-tip")));
        let ask_row = self.asking.as_ref().map(|a| {
            ui::field()
                .child(ui::icon("sparkles", 14.).text_color(theme::text_muted()))
                .child(div().flex_1().min_w_0().child(a.input.clone()))
        });
        let ask_error = self.ask_error.clone();
        let note = self.note.clone();

        // ---- the page ------------------------------------------------------------
        // Square corners: the page is painted as one picture, which a rounded
        // frame would not clip.
        let stage = div()
            .flex_1()
            .min_h(px(240.))
            .border_1()
            .border_color(theme::border_subtle())
            .overflow_hidden();
        let stage = match (&address, &self.page) {
            (Ok(_), Some(page)) => stage.child(page.view.clone()),
            (Err(e), _) => stage.child(ui::empty_state(
                "alert-circle",
                &t!("artifacts-view-cannot-show"),
                e,
                None,
            )),
            (Ok(_), None) => stage,
        };

        div()
            .id("artifacts-view")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .p(ui::sp(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(4.))
                    .child(ui::text(Type::Title, theme::text(), title))
                    .when(!about.is_empty(), |d| {
                        d.child(ui::text(Type::Body, theme::text_subtle(), about))
                    })
                    .when_some(file, |d, f| {
                        d.child(ui::text(Type::Mono, theme::text_faint(), f))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui::sp(10.))
                    // More artifacts than fit the line scroll sideways.
                    .child(
                        div()
                            .id("artifacts")
                            .flex()
                            .max_w_full()
                            .overflow_x_scroll()
                            .child(picker),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(ui::sp(10.))
                            .child(new)
                            .child(change)
                            .child(reload)
                            .child(open)
                            .children(exports)
                            .child(share),
                    ),
            )
            .when_some(share_row, |d, row| d.child(row))
            .children(leftover_rows)
            .when_some(export_failed, |d, e| {
                d.child(ui::text(Type::Caption, theme::error().into(), e))
            })
            .when_some(ask_row, |d, row| d.child(row))
            .when_some(ask_error, |d, e| {
                d.child(ui::text(Type::Caption, theme::error().into(), e))
            })
            .when_some(note, |d, n| {
                d.child(ui::text(Type::Caption, theme::text_muted(), n))
            })
            .child(stage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(file: &str) -> Artifact {
        Artifact {
            path: PathBuf::from("/p/artifacts").join(file),
            title: file.trim_end_matches(".html").to_string(),
            about: String::new(),
        }
    }

    #[test]
    fn order_puts_the_project_first() {
        let entries = order(vec![page("flow.html")]);
        let files: Vec<String> = entries.iter().map(Entry::file).collect();
        assert_eq!(files.first().map(String::as_str), Some("flow.html"));
        assert_eq!(files.len(), 1 + starters::ALL.len());
        assert!(matches!(entries.last(), Some(Entry::Starter { .. })));
    }

    #[test]
    fn a_project_copy_stands_in_for_its_starter() {
        let starter = starters::ALL[0].file;
        let entries = order(vec![page(starter)]);
        assert_eq!(entries.len(), starters::ALL.len());
        let copy = entries.iter().find(|e| e.file() == starter).unwrap();
        assert!(matches!(copy, Entry::Page(_)));
    }

    #[test]
    fn starters_show_their_own_titles() {
        let entries = order(Vec::new());
        assert!(!entries.is_empty());
        for e in &entries {
            assert!(!e.title().is_empty() && !e.title().ends_with(".html"));
            assert!(e.path().is_none());
        }
    }

    #[test]
    fn take_arrived_selects_each_request_once() {
        let (a, b) = (PathBuf::from("/p/a.html"), PathBuf::from("/p/b.html"));
        let mut pending = vec![a.clone(), b.clone()];
        let files = [None, Some(b.as_path())];
        assert_eq!(take_arrived(&mut pending, &files), Some(1));
        assert_eq!(pending, [a]);
        assert_eq!(take_arrived(&mut pending, &files), None);
    }

    fn access(status: &str, retry_at: Option<u64>, github: bool) -> CloudAccess {
        CloudAccess {
            status: status.into(),
            retry_at,
            github,
            ..Default::default()
        }
    }

    #[test]
    fn the_access_line_says_what_sharing_is_until_the_account_has_asked() {
        const SHARING: &str = "Sharing gives an artifact a link that anyone can open.";
        assert!(access_line(None, 0).starts_with(SHARING));
        assert!(access_line(Some(&access("none", None, true)), 0).starts_with(SHARING));
        assert!(!access_line(Some(&access("pending", None, true)), 0).contains(SHARING));
        let declined = access("declined", Some(100 + 86_400 - 5), true);
        let line = access_line(Some(&declined), 100);
        assert!(line.ends_with("ask again in 1 day."), "{line}");
    }

    #[test]
    fn an_answer_counts_only_for_the_row_artifact_and_account_it_was_asked_for() {
        let me = (
            "https://app.arakun.dev".to_string(),
            "session-a".to_string(),
        );
        let other = (me.0.clone(), "session-b".to_string());
        let ticket = Ticket {
            turn: 3,
            file: "a.html".into(),
            session: me.clone(),
        };
        assert!(holds(&ticket, 3, "a.html", Some(&me)));
        // The row was closed or changed since.
        assert!(!holds(&ticket, 4, "a.html", Some(&me)));
        // Another artifact is on screen: its row must not get this link.
        assert!(!holds(&ticket, 3, "b.html", Some(&me)));
        // Another account signed in, or none.
        assert!(!holds(&ticket, 3, "a.html", Some(&other)));
        assert!(!holds(&ticket, 3, "a.html", None));
    }

    #[test]
    fn a_lost_answer_ends_as_shared_refused_or_unsure() {
        let upload = Upload {
            size: 10,
            since: 5000,
        };
        let made = ArtifactShare {
            id: "new".into(),
            url: "https://artifacts.arakun.dev/new".into(),
            title: "x".into(),
            size: 10,
            created_at: 5001,
        };
        let lost = || cloud::Error::Unreachable("timed out".into());
        // The page went up: its share is in the list.
        let found = after_lost_answer(upload, lost(), Ok(vec![made.clone()]));
        assert_eq!(found.ok().map(|s| s.id), Some("new".to_string()));
        // The list has no such share: it did not go up.
        assert!(matches!(
            after_lost_answer(upload, lost(), Ok(Vec::new())),
            Err(Lost::Refused(cloud::Error::Unreachable(_)))
        ));
        // No list either: not known, and not to be shared a second time.
        assert!(matches!(
            after_lost_answer(upload, lost(), Err(lost())),
            Err(Lost::Unsure(..))
        ));
        assert!(matches!(
            after_lost_answer(upload, lost(), Err(cloud::Error::SignedOut)),
            Err(Lost::Refused(cloud::Error::SignedOut))
        ));
    }

    #[test]
    fn asks_to_share_only_when_the_server_would_take_it() {
        assert!(can_ask(None, 0));
        assert!(can_ask(Some(&access("none", None, true)), 0));
        assert!(!can_ask(Some(&access("pending", None, true)), 0));
        assert!(!can_ask(Some(&access("granted", None, true)), 0));
        assert!(!can_ask(Some(&access("declined", Some(200), true)), 100));
        assert!(can_ask(Some(&access("declined", Some(200), true)), 200));
        // Without GitHub the server answers 403: the line says to link it.
        let unlinked = access("none", None, false);
        assert!(!can_ask(Some(&unlinked), 0));
        assert!(access_line(Some(&unlinked), 0).contains("Link one in Settings › Account"));
    }

    #[test]
    fn export_names() {
        assert_eq!(export_name("flow.html", Kind::Html), "flow.html");
        assert_eq!(export_name("flow.html", Kind::Png), "flow.png");
        assert_eq!(export_name("", Kind::Png), "artifact.png");
    }
}
