//! The Artifacts tab: the pages of the environment's `artifacts/` folder, one
//! of them showing live. The page draws itself and its own controls; the tab
//! lists, asks an agent for a new one or a change, reloads and exports.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::artifacts::ask::{self, Ask};
use crate::artifacts::list::{self, Artifact};
use crate::artifacts::starters::{self, Starter};
use crate::artifacts::{self, DIR, export, server};
use crate::browser::{self, BrowserEvent, BrowserView};
use crate::input::{InputEvent, TextInput};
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
    fn label(self) -> &'static str {
        match self {
            Kind::Html => "Export HTML",
            Kind::Png => "Export PNG",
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
    pub fn new(cx: &mut Context<Self>) -> Self {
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
                let root = self.root.as_ref().ok_or("No environment is open")?;
                artifacts::url(root, &a.path)
            }
            Some(Entry::Starter { starter, .. }) => server::starter_url(starter.file),
            None => Err("No artifact to show".into()),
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
            "Describe the change"
        } else {
            "Describe the artifact"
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
        let root = self.root.clone().ok_or("No environment is open")?;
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
            .ok_or("That artifact is gone; pick it again")?;
        match entry {
            Entry::Page(a) => Ok(Ask::Change {
                path: rel(&a.path),
                words,
                copied_from: None,
            }),
            // The copy would be written here, not on the server.
            Entry::Starter { .. } if self.on_server => Err(
                "An artifact that ships with Arakun can be changed in a project on this \
                 computer only. Ask for a new artifact instead."
                    .into(),
            ),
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
                let reply = shot.await.map_err(|_| "The page is gone".to_string())??;
                let data = reply
                    .get("data")
                    .and_then(|d| d.as_str())
                    .ok_or("The page gave no picture")?;
                base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .map_err(|e| format!("The page's picture could not be read: {e}"))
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
            "New artifact",
            ButtonKind::Outline,
            true,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_ask(false, window, cx)));
        let change = ui::button_with(
            "artifact-change",
            Some("pencil-edit01"),
            "Change",
            ButtonKind::Outline,
            entry.is_some(),
        )
        .when(entry.is_some(), |b| {
            b.on_click(cx.listener(|this, _, window, cx| this.open_ask(true, window, cx)))
        })
        .when(ships, |b| {
            b.tooltip(ui::tip(
                "This artifact ships with Arakun. Change works on a copy in the project.",
            ))
        });
        let can_reload = address.is_ok() && self.page.is_some();
        let reload = ui::button_with(
            "artifact-reload",
            Some("refresh01"),
            "Reload",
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
            "Open in your browser",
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
                Exporting::Busy(k) if *k == kind => "Exporting…",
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
                b.tooltip(ui::tip(
                    "This build cannot draw pages, so it has no picture to save",
                ))
            })
        });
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
                "This artifact cannot be shown",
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
                            .children(exports),
                    ),
            )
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

    #[test]
    fn export_names() {
        assert_eq!(export_name("flow.html", Kind::Html), "flow.html");
        assert_eq!(export_name("flow.html", Kind::Png), "flow.png");
        assert_eq!(export_name("", Kind::Png), "artifact.png");
    }
}
