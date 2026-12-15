//! The Marketplace tab. Browse lists the plugins and MCP servers there are to
//! add (`market`). Installed shows what the agents load in the visible
//! environment, one row per item for every agent: Claude Code's MCP servers
//! with their health and scope, plugins, skills and permission rules
//! (`agent::claude_ext`), and Droid's MCP servers, plugins and skills
//! (`agent::extensions`, `agent::plugins`). Show for picks whose state the
//! cells say and never changes the layout (`agents`). Arakun's own optional
//! tabs are turned on in Settings › Tabs; this view keeps their state
//! (`sidebar::OptionalTabs`) because the shell already reads it here.

use std::collections::HashSet;
use std::convert::Infallible;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, px, relative, rgb,
};

use crate::agent::claude_ext::{self, ClaudeExtensions, Health, RuleKind, Scope, Server};
use crate::agent::extensions::{self, Extensions, McpServer};
use crate::agent::plugins::{self, Installed, Plugins, Runtime};
use crate::input::{InputEvent, TextInput};
use crate::loadable::Loadable;
use crate::logos;
use crate::sidebar::{self, View};
use crate::subnav::{Entry, Lead, Line};
use crate::t;
use crate::theme::{self, FontSans as _};
use crate::ui::Typography as _;
use crate::ui::{self, ButtonKind, Tone, Type, icon};

mod agents;
pub mod connection;
mod cost;
mod manage;
mod market;
mod remote;
mod signin;
mod v5;
mod widget_index;
mod widgets;

use agents::{Agent, Show, Use, Uses};
use market::{Market, MarketState};
pub use remote::ServerTarget;
use v5::{Page, PageState};

/// Reopening the tab rereads what is older than this.
const STALE: Duration = Duration::from_secs(5 * 60);
/// While a sign-in may be running in a terminal, reread this often...
const WATCH_EVERY: Duration = Duration::from_secs(12);
/// ...for this long.
const WATCH_FOR: Duration = Duration::from_secs(4 * 60);
/// Rows a long group shows before "Show all".
const FOLD: usize = 8;

pub enum ExtensionsEvent {
    /// A command to run in a terminal of the visible environment.
    Run(String),
    /// A file to show beside the chat.
    Open(PathBuf),
    /// An optional tab was turned on or off: the sidebar shows it, or not.
    Toggled(View, bool),
    /// Connect to the paired servers, if that has not happened yet: Browse
    /// is about to install on one.
    ConnectServers,
    /// A message for the paired server with this id (the phone's `ClientMsg`).
    Server(String, serde_json::Value),
    /// Something changed on this computer: the paired servers get what they lack.
    Mirror,
    /// A community widget was added, by id, and where it shows.
    WidgetAdded(String, crate::widget::store::Place),
    /// Load a widget from a folder: the window asks which.
    LoadWidget,
}

/// What the page lists.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Servers,
    Plugins,
    Skills,
    Permissions,
    /// Plugins and MCP servers to add.
    Marketplace,
}

/// A way out for a server that needs you.
#[derive(Clone, Copy, PartialEq)]
enum Fix {
    SignIn,
    Connect,
    /// Drop the rejected token and sign in with OAuth.
    UseSignIn,
    ReplaceToken,
    /// Take it off the folder's list of turned-off servers.
    TurnOn,
    Approve,
    RunCommand,
    Retry,
    Remove,
}

impl Fix {
    fn label(self) -> SharedString {
        match self {
            Fix::SignIn => t!("extensions-fix-sign-in"),
            Fix::Connect => t!("extensions-fix-connect"),
            Fix::UseSignIn => t!("extensions-fix-use-sign-in"),
            Fix::ReplaceToken => t!("extensions-fix-replace-token"),
            Fix::TurnOn => t!("extensions-fix-turn-on"),
            Fix::Approve => t!("extensions-fix-approve"),
            Fix::RunCommand => t!("extensions-fix-run-command"),
            Fix::Retry => t!("extensions-fix-retry"),
            Fix::Remove => t!("extensions-fix-remove"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Fix::SignIn | Fix::Connect | Fix::UseSignIn => "user",
            Fix::ReplaceToken => "square-lock02",
            Fix::Approve => "checkmark-circle02",
            Fix::RunCommand => "computer-terminal01",
            Fix::Retry | Fix::TurnOn => "refresh01",
            Fix::Remove => "delete02",
        }
    }
}

/// Why a server needs you, and what to do about it (best first).
fn diagnose(s: &Server) -> Option<(String, Vec<Fix>)> {
    let token = s.token_header().is_some();
    let mut fixes = Vec::new();
    let why = match &s.health {
        Health::Connected => return None,
        Health::Failed(state) => match &s.diagnosis {
            Some(d) if matches!(d.status, 401 | 403) && token => {
                if d.oauth && s.editable() {
                    fixes.push(Fix::UseSignIn);
                }
                if s.editable() {
                    fixes.push(Fix::ReplaceToken);
                }
                let mut why = d.explain(true);
                if d.oauth {
                    why.push(' ');
                    why.push_str(&t!("extensions-why-oauth-too"));
                }
                why
            }
            Some(d) if matches!(d.status, 401 | 403) => {
                fixes.push(Fix::SignIn);
                d.explain(false)
            }
            Some(d) => {
                fixes.push(Fix::Retry);
                d.explain(token)
            }
            None if s.transport == "stdio" => {
                if s.runnable() {
                    fixes.push(Fix::RunCommand);
                }
                fixes.push(Fix::Retry);
                t!("extensions-why-command-exits", state = state.as_str()).to_string()
            }
            None => {
                fixes.push(Fix::SignIn);
                fixes.push(Fix::Retry);
                t!("extensions-why-failed", state = state.as_str()).to_string()
            }
        },
        Health::NeedsAuth if s.unused_connector() => {
            fixes.push(Fix::Connect);
            t!("extensions-why-connector").to_string()
        }
        Health::NeedsAuth => {
            fixes.push(Fix::SignIn);
            t!("extensions-why-needs-auth").to_string()
        }
        Health::Pending => {
            fixes.push(Fix::Approve);
            t!("extensions-why-pending").to_string()
        }
        Health::Off => {
            fixes.push(Fix::TurnOn);
            t!("extensions-why-off").to_string()
        }
        Health::Unknown => {
            fixes.push(Fix::Retry);
            t!("extensions-why-unknown").to_string()
        }
    };
    if s.editable() && !matches!(s.health, Health::Off | Health::Unknown) {
        fixes.push(Fix::Remove);
    }
    Some((why, fixes))
}

#[derive(Clone, PartialEq)]
enum Busy {
    Server(String),
    Skill(String),
}

pub struct ExtensionsView {
    cwd: Option<PathBuf>,
    /// Whose state the cells say. It never changes which sections show.
    show: Show,
    kind: Kind,
    market: Market,
    ms: MarketState,
    /// What each installed item costs in tokens, and its Turn off.
    cs: cost::CostState,
    /// Community widgets in Discover.
    ws: widgets::WidgetState,
    query: Entity<TextInput>,
    scroll: ScrollHandle,
    error: Option<SharedString>,
    /// The row whose details are open (`mcp:<name>`, `plugin:<id>`).
    open: Option<String>,
    /// Groups showing every row (`skills:<source>`, `rules`).
    unfolded: HashSet<String>,

    /// What Claude Code loads here. Reading it has no error of its own: a
    /// server that fails shows so in the answer.
    claude: Loadable<ClaudeExtensions, Infallible>,
    claude_at: Option<Instant>,
    plugin_busy: Option<String>,
    /// The server a fix is running on.
    op: Option<String>,
    /// The server whose new token is being typed.
    token_for: Option<String>,
    token: Entity<TextInput>,
    /// The server, or `plugin:<id>`, `skill:<path>` or `widget:<id>`, whose
    /// Remove was clicked once.
    confirm_remove: Option<String>,
    /// What the job in `op` does, when it removes or updates.
    op_doing: Option<SharedString>,
    notice: Option<SharedString>,
    /// Until when to reread now and then: a sign-in runs in a terminal.
    watch_until: Option<Instant>,
    /// The last sign-in started here, until it is dismissed.
    sign_in: Option<signin::SignIn>,
    _token: Subscription,
    _poll: Task<()>,

    droid: Option<Extensions>,
    droid_at: Option<Instant>,
    droid_error: Option<SharedString>,
    droid_busy: Option<Busy>,
    /// Droid isn't installed: nothing is in it, and that is no error.
    droid_absent: bool,
    plugins: Option<Plugins>,
    _droid_task: Option<Task<()>>,
    _plugins_task: Option<Task<()>>,
    _query: Subscription,

    /// The optional tabs turned on, which the sidebar shows.
    views: sidebar::OptionalTabs,
    /// Where Browse installs, and what the paired servers said they hold.
    targets: remote::Targets,
    /// The page shown, and what the pages keep (`v5`).
    pages: PageState,
}

impl EventEmitter<ExtensionsEvent> for ExtensionsView {}

impl ExtensionsView {
    pub fn new(views: sidebar::OptionalTabs, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextInput::new(t!("extensions-search-all"), cx));
        let sub = cx.subscribe(&query, |this, input, ev: &InputEvent, cx| match ev {
            InputEvent::Changed => {
                this.page_query_changed(cx);
                this.query_changed(cx);
                cx.notify()
            }
            InputEvent::Cancel => input.update(cx, |i, cx| i.set_text("", cx)),
            _ => {}
        });
        let token = cx.new(|cx| TextInput::new(t!("extensions-token-placeholder"), cx).secret());
        let token_sub = cx.subscribe(&token, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Submit => this.save_token(cx),
            InputEvent::Cancel => {
                this.token_for = None;
                cx.notify();
            }
            _ => {}
        });
        let poll = crate::poll::poll_every(cx, WATCH_EVERY, WATCH_EVERY, |this, cx| {
            let watching = this.watch_until.is_some_and(|t| Instant::now() < t);
            if watching && !this.claude.loading() && this.op.is_none() {
                this.load_claude(cx);
            }
            // The wait ran out with no read since: say so, with the last read.
            if !watching && this.sign_in.as_ref().is_some_and(|s| s.waiting()) {
                this.update_sign_in();
                cx.notify();
            }
        });
        Self {
            cwd: None,
            show: Show::All,
            kind: Kind::Marketplace,
            market: Market::Plugins,
            ms: MarketState::default(),
            cs: Default::default(),
            ws: Default::default(),
            query,
            scroll: ScrollHandle::new(),
            error: None,
            open: None,
            unfolded: HashSet::new(),
            claude: Loadable::default(),
            claude_at: None,
            plugin_busy: None,
            op: None,
            token_for: None,
            token,
            confirm_remove: None,
            op_doing: None,
            notice: None,
            watch_until: None,
            sign_in: None,
            _token: token_sub,
            _poll: poll,
            droid: None,
            droid_at: None,
            droid_error: None,
            droid_busy: None,
            droid_absent: false,
            plugins: None,
            _droid_task: None,
            _plugins_task: None,
            _query: sub,
            views,
            targets: remote::Targets::default(),
            pages: PageState::default(),
        }
    }

    /// Whether the sidebar shows `view`: the core always, an optional tab once on.
    pub fn shows(&self, view: View) -> bool {
        self.views.shows(view)
    }

    /// Opens Claude Code's installed MCP servers, plugins or skills, where the
    /// Usage tab sends a finding about them.
    pub fn show_claude(&mut self, place: &crate::usage_where::Place, cx: &mut Context<Self>) {
        use crate::usage_where::Place;
        let kind = match place {
            Place::Servers => Kind::Servers,
            Place::Plugins => Kind::Plugins,
            Place::Skills => Kind::Skills,
            Place::File(_) | Place::Nothing => return,
        };
        // The finding is about Claude Code: its state, not Droid's.
        if self.show != Show::All {
            self.show = Show::Only(Agent::Claude);
        }
        self.set_kind(kind, cx);
    }

    /// Opens an installed MCP server's row, and starts its sign-in when it
    /// needs one: what Connect on a plan's card does for a server Claude Code
    /// already has.
    pub fn show_server(&mut self, name: &str, sign_in: bool, cx: &mut Context<Self>) {
        if self.show != Show::All {
            self.show = Show::Only(Agent::Claude);
        }
        self.set_kind(Kind::Servers, cx);
        self.open = Some(format!("mcp:{name}"));
        if sign_in {
            self.start_sign_in(name, cx);
        }
        cx.notify();
    }

    /// Turns an optional tab on or off, as its switch in Settings › Tabs does.
    pub fn set_view(&mut self, view: View, on: bool, cx: &mut Context<Self>) {
        if self.views.set(view, on) {
            self.views.save();
            cx.emit(ExtensionsEvent::Toggled(view, on));
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.query.focus_handle(cx), cx);
    }

    /// Shows what the agents load in `cwd`; a new folder rereads everything.
    pub fn set_dir(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        if self.cwd.as_ref() == Some(&cwd) {
            return;
        }
        self.cwd = Some(cwd);
        // A Turn off asked in the last folder must not apply in this one.
        self.cs.clear_confirm();
        self.ms.repo_has = None;
        self.load_repo_has(cx);
        // The last folder's read would be dropped when it came; this one starts now.
        self.claude.reset();
        self.claude_at = None;
        self.droid = None;
        self.droid_at = None;
        self.open = None;
        self.error = None;
        // A sign-in belongs to the folder it started in.
        self.sign_in = None;
        self.watch_until = None;
        cx.notify();
    }

    /// MCP servers of Claude Code failing or waiting for a sign-in, as last read.
    pub fn problems(&self) -> usize {
        self.claude
            .data
            .as_ref()
            .map_or(0, ClaudeExtensions::problems)
    }

    /// Something was removed outside the tab (`arakun marketplace remove`):
    /// read what is installed again.
    pub fn removed_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.load_claude(cx);
        self.load_repo_has(cx);
        self.read_installed_widgets();
        cx.notify();
    }

    pub fn refresh_if_stale(&mut self, cx: &mut Context<Self>) {
        let stale = |at: Option<Instant>| at.is_none_or(|t| t.elapsed() > STALE);
        // Every agent's, whichever Show for picks: each row says how every
        // agent stands with it.
        if stale(self.claude_at) && !self.claude.loading() {
            self.load_claude(cx)
        }
        if stale(self.droid_at) && self.droid_busy.is_none() && self._droid_task.is_none() {
            self.load_droid(cx)
        }
        if self.kind == Kind::Marketplace {
            self.open_market(cx);
        }
        self.load_costs(false, cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        // Refresh is on Installed now: a failed widget index read is asked
        // again when Home or Community shows next.
        self.ws.cards.error = None;
        if self.kind == Kind::Marketplace {
            self.ask_remote(true, cx);
            // Asked for, a failed load is tried again at once.
            self.ms.failed_at = None;
            // A failed skills.sh search too, for the same words.
            self.ms.skills.error = None;
            self.open_market(cx);
        }
        self.load_claude(cx);
        self.load_droid(cx);
        self.load_costs(true, cx);
    }

    fn load_claude(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        let first = self.claude.data.is_none();
        if let Some(c) = &mut self.claude.data {
            c.checking = true;
        }
        // Asked again (a fix ran, Retry), the read on its way is old: start over.
        self.claude.cancel();
        let dir = cwd.clone();
        self.claude.start_streaming(
            cx,
            |this| &mut this.claude,
            // The files and the last check first, at once; the slow check after.
            move |early| async move {
                if first {
                    let quick =
                        crate::guard::task_or_default(async { claude_ext::load_quick(&dir) }).await;
                    let _ = early.unbounded_send(quick);
                }
                Some(claude_ext::load(&dir))
            },
            {
                let cwd = cwd.clone();
                move |this, quick, _| {
                    if this.cwd.as_ref() == Some(&cwd) && this.claude.data.is_none() {
                        this.claude.data = Some(quick);
                    }
                }
            },
            move |this, found, cx| {
                if this.cwd.as_ref() != Some(&cwd) {
                    return;
                }
                // A panic in the check shows nothing found, as a panic in the
                // quick read does.
                let found = found.unwrap_or_default();
                // A sign-in finished while watching (it runs in a terminal):
                // the servers get it now, not at the next install.
                let waiting = |c: &ClaudeExtensions| {
                    c.servers
                        .iter()
                        .filter(|s| s.health == claude_ext::Health::NeedsAuth)
                        .count()
                };
                let signed_in = this.claude.data.as_ref().map(waiting) > Some(waiting(&found));
                this.claude.data = Some(found);
                this.update_sign_in();
                if signed_in {
                    cx.emit(ExtensionsEvent::Mirror);
                }
                this.claude_at = Some(Instant::now());
            },
        );
    }

    /// Rereads Claude's files only, keeping the health already checked.
    fn reload_files(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        cx.spawn(async move |this, cx| {
            let dir = cwd.clone();
            let mut quick = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    claude_ext::load_quick(&dir)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.cwd.as_ref() != Some(&cwd) {
                    return;
                }
                quick.checking = this.claude.loading();
                this.claude.data = Some(quick);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_plugin(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        if self.plugin_busy.is_some() {
            return;
        }
        self.plugin_busy = Some(id.clone());
        self.error = None;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    claude_ext::set_plugin(&cwd, &id, enabled)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.plugin_busy = None;
                match result {
                    // A plugin's switch is in the files: no need to check every server again.
                    Ok(()) => this.reload_files(cx),
                    Err(e) => {
                        let error = format!("{e:#}");
                        this.error = Some(t!("extensions-plugin-change-failed", error = error))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Runs a fix on `name` in the background, rereads, then runs `then` in a
    /// terminal. `done` is the whole notice once it worked.
    fn run_op(
        &mut self,
        name: String,
        done: impl Into<SharedString>,
        job: impl FnOnce() -> anyhow::Result<()> + Send + 'static,
        then: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.op.is_some() {
            return;
        }
        self.op = Some(name.clone());
        self.error = None;
        self.notice = None;
        self.confirm_remove = None;
        let done = done.into();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move { job() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.op = None;
                this.op_doing = None;
                match result {
                    Ok(()) => {
                        this.notice = Some(done);
                        this.token_for = None;
                        if let Some(command) = then {
                            this.watch();
                            cx.emit(ExtensionsEvent::Run(command));
                        }
                        this.load_claude(cx);
                        this.load_repo_has(cx);
                        cx.emit(ExtensionsEvent::Mirror);
                    }
                    Err(e) => {
                        this.error = Some(format!("{}: {e:#}", display_name(&name)).into());
                        // The sign-in that was to follow never started.
                        if this.signing_in(&name) {
                            this.sign_in = None;
                            this.watch_until = None;
                        }
                        // A job that did part of its work (a package with one
                        // skill that failed) still changed what is installed.
                        this.load_claude(cx);
                        this.load_repo_has(cx);
                        cx.emit(ExtensionsEvent::Mirror);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn watch(&mut self) {
        self.watch_until = Some(Instant::now() + WATCH_FOR);
    }

    /// Follows a sign-in to `name`, whose URL or command is `target`, from
    /// its terminal opening to Claude connecting.
    fn track_sign_in(&mut self, name: &str, target: &str) {
        self.sign_in = Some(signin::SignIn::new(name, target, Instant::now(), WATCH_FOR));
        self.watch();
    }

    /// Runs the sign-in to `name` in a terminal and follows it.
    fn start_sign_in(&mut self, name: &str, cx: &mut Context<Self>) {
        let target = self
            .claude
            .data
            .as_ref()
            .and_then(|x| x.servers.iter().find(|s| s.name == name))
            .map(|s| s.target.clone())
            .unwrap_or_default();
        self.track_sign_in(name, &target);
        cx.emit(ExtensionsEvent::Run(claude_ext::login_command(name)));
        cx.notify();
    }

    /// Checks the sign-in against the last read; an ended one stops the rereads.
    fn update_sign_in(&mut self) {
        let Some(sign_in) = &mut self.sign_in else {
            return;
        };
        let servers = self
            .claude
            .data
            .as_ref()
            .map_or(&[][..], |x| x.servers.as_slice());
        if sign_in.update(servers, Instant::now()) {
            self.watch_until = None;
        } else if sign_in.outdated(servers) {
            // What it ended as is no longer true: the server's own state shows.
            self.sign_in = None;
        }
    }

    /// Stops following the sign-in. Its terminal stays open.
    fn drop_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.sign_in.take().is_some_and(|s| s.waiting()) {
            self.watch_until = None;
        }
        cx.notify();
    }

    /// The sign-in `name` is in now, if one was started here.
    fn sign_in_of(&self, name: &str) -> Option<&signin::SignIn> {
        self.sign_in.as_ref().filter(|s| s.server == name)
    }

    /// Whether `name`'s sign-in runs now.
    fn signing_in(&self, name: &str) -> bool {
        self.sign_in_of(name).is_some_and(signin::SignIn::waiting)
    }

    /// A server's state in a word, a sign-in running here first.
    fn server_badge(&self, s: &Server) -> (SharedString, Tone) {
        if self.signing_in(&s.name) {
            return (t!("extensions-state-signing-in"), Tone::Info);
        }
        match (&s.health, &s.diagnosis) {
            (Health::Failed(_), Some(d)) if matches!(d.status, 401 | 403) && d.oauth => {
                if s.token_header().is_some() {
                    (t!("extensions-state-token-rejected"), Tone::Danger)
                } else {
                    (t!("extensions-state-sign-in-expired"), Tone::Warning)
                }
            }
            _ => health_badge(&s.health),
        }
    }

    /// Runs a command in a terminal that may change what Claude reaches.
    fn run_and_watch(&mut self, command: String, cx: &mut Context<Self>) {
        self.watch();
        cx.emit(ExtensionsEvent::Run(command));
    }

    fn fix(&mut self, s: &Server, action: Fix, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        let (name, scope) = (s.name.clone(), s.scope.clone());
        match action {
            Fix::SignIn | Fix::Connect => self.start_sign_in(&name, cx),
            Fix::Approve => self.run_and_watch("claude".into(), cx),
            Fix::RunCommand => cx.emit(ExtensionsEvent::Run(s.target.clone())),
            Fix::Retry => self.load_claude(cx),
            Fix::UseSignIn => {
                let header = s.token_header().unwrap_or("Authorization").to_string();
                let login = claude_ext::login_command(&name);
                let n = name.clone();
                // A busy job means this one won't start.
                if self.op.is_none() {
                    self.track_sign_in(&name, &s.target);
                }
                let done = t!("extensions-done-use-sign-in", name = display_name(&name));
                self.run_op(
                    name,
                    done,
                    move || claude_ext::use_sign_in(&cwd, &n, &scope, &header),
                    Some(login),
                    cx,
                );
            }
            Fix::TurnOn => {
                let n = name.clone();
                let done = t!("extensions-done-turned-on", name = display_name(&name));
                self.run_op(name, done, move || claude_ext::turn_on(&cwd, &n), None, cx);
            }
            Fix::ReplaceToken => {
                self.token_for = Some(name);
                self.token.update(cx, |i, cx| i.set_text("", cx));
                window.focus(&self.token.focus_handle(cx), cx);
                cx.notify();
            }
            Fix::Remove => {
                if self.confirm_remove.as_ref() != Some(&name) {
                    self.confirm_remove = Some(name);
                    cx.notify();
                    return;
                }
                let n = name.clone();
                let done = t!("extensions-done-removed", name = display_name(&name));
                self.run_op(
                    name,
                    done,
                    move || claude_ext::remove(&cwd, &n, &scope),
                    None,
                    cx,
                );
            }
        }
    }

    fn save_token(&mut self, cx: &mut Context<Self>) {
        let (Some(cwd), Some(name)) = (self.cwd.clone(), self.token_for.clone()) else {
            return;
        };
        let Some(s) = self
            .claude
            .data
            .as_ref()
            .and_then(|x| x.servers.iter().find(|s| s.name == name))
        else {
            return;
        };
        let (scope, header) = (
            s.scope.clone(),
            s.token_header().unwrap_or("Authorization").to_string(),
        );
        let token = self.token.read(cx).text().to_string();
        self.token.update(cx, |i, cx| i.set_text("", cx));
        let n = name.clone();
        let done = t!("extensions-done-token", name = display_name(&name));
        self.run_op(
            name,
            done,
            move || claude_ext::replace_token(&cwd, &n, &scope, &header, &token),
            None,
            cx,
        );
    }

    fn load_droid(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        self.droid_absent = !extensions::installed();
        if self.droid_absent {
            self.droid = Some(Extensions::default());
            self.droid_error = None;
            self.droid_at = Some(Instant::now());
        } else {
            // What the last look found shows until the new one answers.
            if self.droid.is_none() {
                self.droid = extensions::cached(&cwd);
            }
            self.run_droid(None, move || extensions::load(&cwd), cx);
        }
        self._plugins_task = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task_or_default(
                    async move { plugins::load() },
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.plugins = Some(found);
                cx.notify();
            });
        }));
    }

    fn run_droid(
        &mut self,
        busy: Option<Busy>,
        job: impl FnOnce() -> anyhow::Result<Extensions> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.droid_busy = busy;
        self.droid_error = None;
        self._droid_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move { job() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.droid_busy = None;
                this._droid_task = None;
                this.droid_at = Some(Instant::now());
                match result {
                    Ok(data) => this.droid = Some(data),
                    Err(e) => this.droid_error = Some(format!("{e:#}").into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_droid_server(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        if self.droid_busy.is_some() {
            return;
        }
        let n = name.clone();
        self.run_droid(
            Some(Busy::Server(name)),
            move || extensions::set_server(&cwd, &n, enabled),
            cx,
        );
    }

    fn toggle_droid_skill(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        if self.droid_busy.is_some() {
            return;
        }
        let n = name.clone();
        self.run_droid(
            Some(Busy::Skill(name)),
            move || extensions::set_skill(&cwd, &n, enabled),
            cx,
        );
    }

    fn install_seo(&mut self, cx: &mut Context<Self>) {
        if cfg!(windows) {
            self.error = Some(t!("extensions-seo-windows"));
            cx.notify();
            return;
        }
        let claude = self.plugins.as_ref().is_some_and(|p| p.claude_cli);
        match plugins::write_seo_script(&crate::state::data_dir(), claude) {
            Ok(command) => cx.emit(ExtensionsEvent::Run(command)),
            Err(e) => {
                self.error = Some(t!("extensions-seo-script-failed", error = e.to_string()));
                cx.notify();
            }
        }
    }

    fn toggle_open(&mut self, key: String, cx: &mut Context<Self>) {
        self.open = if self.open.as_ref() == Some(&key) {
            None
        } else {
            Some(key)
        };
        cx.notify();
    }

    fn words(&self, cx: &App) -> Vec<String> {
        self.query
            .read(cx)
            .text()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    }

    // -----------------------------------------------------------------------
    // Claude Code.

    /// Installed: one row per item, whichever agents have it. Show for changes
    /// what the cells say, never which sections show.
    fn render_installed(&self, x: &ClaudeExtensions, cx: &mut Context<Self>) -> Div {
        let words = self.words(cx);
        let shown = |hay: &str| {
            let hay = hay.to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        };
        let filtering = !words.is_empty();
        let kind = self.kind;
        let wants = |k: Kind| kind == k;
        let mut body = div().flex().flex_col().gap(crate::ui::sp(28.));
        if !x.cli {
            body = body.child(note(t!("extensions-no-claude-cli"), Tone::Warning));
        }
        if let Some(e) = &self.droid_error {
            body = body.child(note(format!("Droid: {e}"), Tone::Danger));
        }
        if self.droid_absent && self.show == Show::Only(Agent::Droid) {
            body = body.child(note(t!("extensions-no-droid-cli"), Tone::Info));
        }
        let droid = self.droid.as_ref();
        let droid_servers: &[McpServer] = droid.map_or(&[], |d| &d.servers);
        let droid_skills: &[extensions::Skill] = droid.map_or(&[], |d| &d.skills);
        // Until Droid answers, no row would show its mark.
        let asking = (self.droid.is_none() || self._droid_task.is_some()) && !self.droid_absent;
        let asking_aside = || {
            asking.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(ui::spinner(12., theme::text_faint()))
                    .child(t!("extensions-asking-droid"))
            })
        };

        if wants(Kind::Servers) && !filtering {
            body = body.children(self.render_attention(x, cx));
        }

        if wants(Kind::Servers) {
            let (offered, used): (Vec<&Server>, Vec<&Server>) =
                x.servers.iter().partition(|s| s.unused_connector());
            let droid_refs: Vec<&McpServer> = droid_servers.iter().collect();
            let merged: Vec<_> = agents::merge(
                &used,
                |s| display_name(&s.name),
                &droid_refs,
                |d| d.name.clone(),
            )
            .into_iter()
            .filter(|(c, d)| {
                let mut hay = String::new();
                if let Some(s) = c {
                    hay += &format!(
                        "{} {} {} {} ",
                        s.name,
                        s.scope.label(),
                        s.target,
                        health_label(&s.health)
                    );
                }
                if let Some(d) = d {
                    hay += &format!("{} {} {}", d.name, d.source, d.status);
                }
                shown(&hay)
            })
            .collect();
            let mut merged = merged;
            self.arrange_rows(&mut merged, |costs, (c, _)| costs.server(&c.as_ref()?.name));
            // Unused narrows to what the report has: connectors not connected never loaded.
            let offered: Vec<&Server> = if self.cs.unused { Vec::new() } else { offered };
            let offered: Vec<&Server> = offered
                .into_iter()
                .filter(|s| shown(&format!("{} {}", s.name, s.target)))
                .collect();
            if !merged.is_empty() || !offered.is_empty() || !filtering {
                let mut rows: Vec<AnyElement> = merged
                    .iter()
                    .map(|(c, d)| match c {
                        Some(s) => self.server_row(s, d.map(|d| &**d), cx).into_any_element(),
                        None => d
                            .map(|d| self.droid_server_row(d, cx).into_any_element())
                            .unwrap_or_else(|| div().into_any_element()),
                    })
                    .collect();
                if !offered.is_empty() {
                    let all = filtering || self.unfolded.contains("connectors");
                    rows.push(
                        group_row(
                            t!("extensions-connectors-offered", count = offered.len()).to_string(),
                            (!all).then(|| {
                                self.show_all("connectors".into(), offered.len(), cx)
                                    .into_any_element()
                            }),
                        )
                        .into_any_element(),
                    );
                    if all {
                        rows.extend(
                            offered
                                .iter()
                                .map(|s| self.server_row(s, None, cx).into_any_element()),
                        );
                    }
                }
                if rows.is_empty() {
                    let empty = self
                        .unused_empty()
                        .unwrap_or_else(|| t!("extensions-servers-empty").to_string());
                    rows.push(empty_row(&empty).into_any_element());
                }
                let healthy = x
                    .servers
                    .iter()
                    .filter(|s| s.health == Health::Connected)
                    .count();
                let mine = x.servers.iter().filter(|s| !s.unused_connector()).count();
                let problems = x.problems();
                let aside = if x.checking {
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(ui::spinner(12., theme::text_faint()))
                        .child(t!("extensions-servers-checking"))
                        .into_any_element()
                } else if let Some(a) = asking_aside() {
                    a.into_any_element()
                } else if self.show == Show::Only(Agent::Droid) {
                    let on = droid_servers.iter().filter(|s| s.enabled()).count();
                    ui::status_dot(
                        t!(
                            "extensions-servers-on-for-droid",
                            on = on,
                            count = droid_servers.len()
                        ),
                        Tone::Success,
                    )
                    .into_any_element()
                } else if problems > 0 {
                    ui::status_dot(
                        t!("extensions-servers-need-you", count = problems),
                        Tone::Warning,
                    )
                    .into_any_element()
                } else {
                    ui::status_dot(
                        t!(
                            "extensions-servers-connected",
                            healthy = healthy,
                            count = mine
                        ),
                        Tone::Success,
                    )
                    .into_any_element()
                };
                for w in &x.warnings {
                    rows.push(
                        div()
                            .px(crate::ui::sp(16.))
                            .py(crate::ui::sp(8.))
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .child(note(w.clone(), Tone::Warning))
                            .into_any_element(),
                    );
                }
                body = body.child(section(
                    t!("extensions-servers-title"),
                    t!("extensions-servers-about"),
                    Some(aside),
                    table(&SERVER_COLS, rows),
                ));
            }
        }

        if wants(Kind::Plugins) {
            let droid_plugins: &[Installed] = self.plugins.as_ref().map_or(&[], |p| &p.droid);
            let mut merged: Vec<_> = agents::merge(
                &x.plugins,
                |p| p.short().to_string(),
                droid_plugins,
                |i| droid_short(&i.id).to_string(),
            );
            // Claude SEO has an install of its own, for both agents: it keeps
            // a row while neither has it.
            let seo = self.plugins.is_some()
                && !merged
                    .iter()
                    .any(|(c, d)| c.is_some_and(is_seo_claude) || d.is_some_and(is_seo_droid));
            merged.retain(|(c, d)| {
                let mut hay = String::new();
                if let Some(p) = c {
                    hay += &format!("{} {} ", p.id, p.servers.join(" "));
                }
                if let Some(i) = d {
                    hay += &i.id;
                }
                shown(&hay)
            });
            self.arrange_rows(&mut merged, |costs, (c, _)| costs.plugin(&c.as_ref()?.id));
            let seo = seo && shown(SEO_WORDS) && !self.cs.unused;
            if !merged.is_empty() || seo || !filtering {
                let mut rows: Vec<AnyElement> = merged
                    .iter()
                    .map(|(c, d)| self.plugin_row(*c, *d, cx).into_any_element())
                    .collect();
                if seo {
                    rows.push(self.seo_row(cx).into_any_element());
                }
                if rows.is_empty() {
                    let empty = self
                        .unused_empty()
                        .unwrap_or_else(|| t!("extensions-plugins-empty").to_string());
                    rows.push(empty_row(&empty).into_any_element());
                }
                let aside = match asking_aside().filter(|_| self.plugins.is_none()) {
                    Some(a) => a.into_any_element(),
                    None => {
                        let (on, all) = match self.show {
                            Show::Only(Agent::Droid) => (
                                droid_plugins.iter().filter(|p| p.enabled).count(),
                                droid_plugins.len(),
                            ),
                            _ => (
                                x.plugins.iter().filter(|p| p.enabled).count(),
                                x.plugins.len(),
                            ),
                        };
                        let text = match self.show {
                            Show::All => t!("extensions-plugins-on", on = on, count = all),
                            Show::Only(a) => t!(
                                "extensions-plugins-on-for",
                                on = on,
                                count = all,
                                agent = a.name()
                            ),
                        };
                        ui::status_dot(text, Tone::Success).into_any_element()
                    }
                };
                body = body.child(section(
                    t!("extensions-plugins-title"),
                    t!("extensions-plugins-about"),
                    Some(aside),
                    table(&PLUGIN_COLS, rows),
                ));
            }
        }

        if wants(Kind::Skills) {
            let merged: Vec<_> = agents::merge(
                &x.skills,
                |s| skill_short(&s.name).to_string(),
                droid_skills,
                |s| s.name.clone(),
            )
            .into_iter()
            .filter(|(c, d)| {
                let mut hay = String::new();
                if let Some(s) = c {
                    hay += &format!("{} {} {} ", s.name, s.source, s.description);
                }
                if let Some(s) = d {
                    hay += &format!("{} {} {}", s.name, s.location, s.description);
                }
                shown(&hay)
            })
            .collect();
            let mut merged = merged;
            self.arrange_rows(&mut merged, |costs, (c, _)| costs.skill(&c.as_ref()?.name));
            let by_cost = self.cs.by_cost;
            if !merged.is_empty() || !filtering {
                let mut rows: Vec<AnyElement> = Vec::new();
                let mut n = 0;
                for (src, group) in skill_groups(&merged, by_cost) {
                    let key = format!("skills:{src}");
                    let all = filtering || self.unfolded.contains(&key);
                    let fold = FOLD * 2;
                    let header = if by_cost {
                        t!("extensions-cost-sort-by-cost").to_string()
                    } else {
                        src.clone()
                    };
                    rows.push(
                        group_row(
                            format!("{header} · {}", group.len()),
                            (!all && group.len() > fold).then(|| {
                                self.show_all(key.clone(), group.len(), cx)
                                    .into_any_element()
                            }),
                        )
                        .into_any_element(),
                    );
                    for (c, d) in group.iter().take(if all { usize::MAX } else { fold }) {
                        // Each row keeps its own source, even when the list is one group.
                        let own = skill_source(*c, *d);
                        rows.push(self.skill_row(n, &own, *c, *d, cx).into_any_element());
                        let cost = c.and_then(|s| self.cs.get()?.skill(&s.name));
                        if self.cost_open(cost) {
                            rows.push(
                                detail_panel()
                                    .children(self.render_cost(cost, false, cx))
                                    .into_any_element(),
                            );
                        }
                        n += 1;
                    }
                }
                if rows.is_empty() {
                    let empty = self
                        .unused_empty()
                        .unwrap_or_else(|| t!("extensions-skills-empty").to_string());
                    rows.push(empty_row(&empty).into_any_element());
                }
                let aside = match asking_aside() {
                    Some(a) => a.into_any_element(),
                    None => {
                        let personal = x.skills.iter().filter(|s| s.source == "personal").count();
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(match self.show {
                                Show::Only(Agent::Droid) => t!(
                                    "extensions-skills-on-for-droid",
                                    on = droid_skills.iter().filter(|s| s.enabled).count(),
                                    count = droid_skills.len()
                                ),
                                _ => t!(
                                    "extensions-skills-count",
                                    personal = personal,
                                    plugins = x.skills.len() - personal
                                ),
                            })
                            .into_any_element()
                    }
                };
                body = body.child(section(
                    t!("extensions-skills-title"),
                    t!("extensions-skills-about"),
                    Some(aside),
                    table(&SKILL_COLS, rows),
                ));
            }
        }

        if wants(Kind::Permissions) {
            let rules: Vec<_> = x
                .permissions
                .rules
                .iter()
                .filter(|r| shown(&format!("{} {} {}", r.kind.label(), r.rule, r.source)))
                .collect();
            if !rules.is_empty() || !filtering {
                body = body.child(self.render_permissions(x, rules, filtering, cx));
            }
        }
        body
    }

    /// The Status cell: the picked agent's state, or the item's own.
    fn status_cell(&self, uses: &Uses, own: (SharedString, Tone)) -> Div {
        match agents::state_for(self.show, uses) {
            Some(words) => agents::pill(words, Tone::Neutral, true),
            None => agents::pill(own.0, own.1, false),
        }
    }

    /// A switch that turns an item on or off for one agent, or its spinner.
    fn agent_switch(
        &self,
        id: String,
        label: String,
        on: bool,
        busy: bool,
        locked: bool,
        flip: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if busy || locked {
            return switch_or_spinner(on, busy, locked);
        }
        div()
            .id(SharedString::from(id))
            .map(|d| ui::as_switch(d, label, on))
            .cursor_pointer()
            .child(ui::switch(on))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                flip(this, !on, cx)
            }))
            .into_any_element()
    }

    /// Makes an Agents card switch out of a method of the view.
    fn toggle_for(
        &self,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> Option<agents::Toggle> {
        let this = cx.entity().downgrade();
        Some(Box::new(move |on, _, cx| {
            let _ = this.update(cx, |this, cx| flip(this, on, cx));
        }))
    }

    /// Droid's line in an Agents card, for an item in its MCP config.
    fn droid_server_line(&self, d: Option<&McpServer>, cx: &mut Context<Self>) -> agents::Line {
        let uses = d.map_or(Use::Missing, |d| Use::on(d.enabled()));
        let toggle = d.filter(|d| !d.managed).and_then(|d| {
            let name = d.name.clone();
            self.toggle_for(cx, move |this, on, cx| {
                this.toggle_droid_server(name.clone(), on, cx)
            })
        });
        agents::Line {
            agent: Agent::Droid,
            uses,
            file: d.map_or_else(|| DROID_MCP.to_string(), |d| droid_server_file(&d.source)),
            toggle,
            busy: d.is_some_and(|d| self.droid_busy == Some(Busy::Server(d.name.clone()))),
        }
    }

    /// An MCP server only Droid has.
    fn droid_server_row(&self, s: &McpServer, cx: &mut Context<Self>) -> Div {
        let key = format!("droid-mcp:{}", s.name);
        let open = self.open.as_ref() == Some(&key);
        let on = s.enabled();
        let uses: Uses = [Use::Missing, Use::on(on)];
        let mut tags: Vec<(String, u32)> = vec![(s.server_type.to_uppercase(), CAT_BLUE)];
        if s.tools > 0 {
            tags.push((format!("{} tools", s.tools), CAT_GREEN));
        }
        if s.managed {
            tags.push(("managed".into(), CAT_AMBER));
        }
        let name = s.name.clone();
        let spinning = self.droid_busy == Some(Busy::Server(name.clone()));
        let switch = self.agent_switch(
            format!("droid-server-switch-{name}"),
            t!("extensions-for-droid", name = name.as_str()).to_string(),
            on,
            spinning,
            s.managed,
            move |this, on, cx| this.toggle_droid_server(name.clone(), on, cx),
            cx,
        );
        let header = row_base(SharedString::from(format!("ext-{key}")), ROW_H)
            .map(|d| ui::labelled(d, gpui::Role::Button, s.name.clone()))
            .when(open, |d| d.bg(theme::fill_hover()))
            .child(name_cell(
                logos::mark(&s.name, ""),
                32.,
                s.name.clone(),
                format!("{} · {}", s.server_type, s.source),
                !on,
            ))
            .child(cell(Some(STATUS_W)).child(self.status_cell(&uses, droid_server_state(s))))
            .child(cell(Some(AGENTS_W)).child(agents::cell(self.show, &uses)))
            .child(cell(Some(SOURCE_W)).child(ui::tag(s.source.clone(), Tone::Neutral)))
            .child(cell(Some(TAGS_W)).child(tag_list(&tags, 3)))
            .child(
                cell(Some(ACTIONS_W))
                    .justify_end()
                    .gap(crate::ui::sp(8.))
                    .child(switch)
                    .child(
                        icon(if open { "arrow-up01" } else { "arrow-down01" }, 14.)
                            .text_color(theme::text_faint()),
                    ),
            )
            .on_click({
                let key = key.clone();
                cx.listener(move |this, _, _, cx| this.toggle_open(key.clone(), cx))
            });
        let detail = open.then(|| {
            let lines = vec![
                agents::Line {
                    agent: Agent::Claude,
                    uses: Use::Missing,
                    file: CLAUDE_MCP.into(),
                    toggle: None,
                    busy: false,
                },
                self.droid_server_line(Some(s), cx),
            ];
            detail_panel()
                .child(agents::card(&key, lines))
                .child(facts_grid(vec![
                    (
                        t!("extensions-fact-transport"),
                        s.server_type.clone(),
                        false,
                    ),
                    (t!("extensions-fact-status"), s.status.clone(), false),
                    (t!("extensions-fact-tools"), s.tools.to_string(), false),
                ]))
        });
        div().flex().flex_col().child(header).children(detail)
    }

    fn server_row(&self, s: &Server, droid: Option<&McpServer>, cx: &mut Context<Self>) -> Div {
        let key = format!("mcp:{}", s.name);
        let open = self.open.as_ref() == Some(&key);
        let checking = self.claude.data.as_ref().is_some_and(|c| c.checking);
        let uses = server_uses(s, droid);
        let (word, tone) = match droid {
            // Droid picked: its state, not Claude Code's health.
            Some(d) if self.show == Show::Only(Agent::Droid) => droid_server_state(d),
            _ if checking && s.health == Health::Unknown => {
                (t!("extensions-state-checking"), Tone::Neutral)
            }
            _ => self.server_badge(s),
        };
        let mut tags: Vec<(String, u32)> = vec![(s.transport.to_uppercase(), CAT_BLUE)];
        if s.scope == Scope::ClaudeAi {
            tags.push(("OAuth".into(), CAT_GREEN));
        } else if !s.headers.is_empty() {
            tags.push(("Token".into(), CAT_AMBER));
        }
        if !s.env.is_empty() {
            tags.push((format!("{} env", s.env.len()), CAT_SAND));
        }
        if !s.rules.is_empty() {
            tags.push((format!("{} rules", s.rules.len()), CAT_VIOLET));
        }
        // Claude Code's fixes, in its cells: with Droid picked, Droid's state shows.
        let claude_cells = self.show != Show::Only(Agent::Droid);
        let quick: Option<(Fix, bool)> = match &s.health {
            _ if !claude_cells => None,
            Health::NeedsAuth if s.unused_connector() => Some((Fix::Connect, false)),
            Health::NeedsAuth => Some((Fix::SignIn, true)),
            Health::Pending => Some((Fix::Approve, false)),
            _ => None,
        };
        let failing = claude_cells && matches!(s.health, Health::Failed(_));
        let server = s.clone();
        let quick = quick.map(|(fix, primary)| {
            ui::button(
                SharedString::from(format!("ext-quick-{}", s.name)),
                fix.label(),
                if primary {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Outline
                },
                true,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.fix(&server, fix, window, cx)
            }))
        });
        let fix_key = key.clone();
        let fix_button = failing.then(|| {
            ui::button_with(
                SharedString::from(format!("ext-fix-{}", s.name)),
                Some("wrench01"),
                "Fix",
                ButtonKind::Primary,
                true,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if this.open.as_ref() != Some(&fix_key) {
                    this.toggle_open(fix_key.clone(), cx)
                }
            }))
        });
        let dim = matches!(s.health, Health::Off) || s.unused_connector();
        let cost = self.cost_text(self.cs.get().and_then(|c| c.server(&s.name)));
        let header = row_base(SharedString::from(format!("ext-{key}")), ROW_H)
            .when(open, |d| d.bg(theme::fill_hover()))
            .child(name_cell_with(
                logos::mark(&s.name, &s.target),
                32.,
                display_name(&s.name),
                s.target.clone(),
                dim,
                cost,
            ))
            .child(cell(Some(STATUS_W)).child(self.status_cell(&uses, (word, tone))))
            .child(cell(Some(AGENTS_W)).child(agents::cell(self.show, &uses)))
            .child(cell(Some(SOURCE_W)).child(ui::tag(s.scope.label(), Tone::Neutral)))
            .child(cell(Some(TAGS_W)).child(tag_list(&tags, 3)))
            .child(
                cell(Some(ACTIONS_W))
                    .justify_end()
                    .gap(crate::ui::sp(4.))
                    .children(quick)
                    .children(fix_button)
                    .child(
                        icon(if open { "arrow-up01" } else { "arrow-down01" }, 14.)
                            .text_color(theme::text_faint()),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(key.clone(), cx)));
        div()
            .flex()
            .flex_col()
            .child(header)
            .when(open, |d| d.child(self.server_detail(s, droid, cx)))
    }

    fn server_detail(&self, s: &Server, droid: Option<&McpServer>, cx: &mut Context<Self>) -> Div {
        let uses = server_uses(s, droid);
        let droid_line = match &uses[Agent::Droid.index()] {
            Use::Cannot(why) => agents::Line {
                agent: Agent::Droid,
                uses: Use::Cannot(*why),
                file: String::new(),
                toggle: None,
                busy: false,
            },
            _ => self.droid_server_line(droid, cx),
        };
        let lines = vec![
            agents::Line {
                agent: Agent::Claude,
                uses: uses[Agent::Claude.index()].clone(),
                file: claude_server_file(&s.scope),
                // Claude Code turns a server off per folder, from /mcp.
                toggle: None,
                busy: false,
            },
            droid_line,
        ];
        let mut facts = vec![
            (
                t!("extensions-fact-where"),
                s.scope.about().to_string(),
                false,
            ),
            (t!("extensions-fact-transport"), s.transport.clone(), false),
        ];
        facts.push((
            if s.transport == "stdio" {
                t!("extensions-fact-command")
            } else {
                t!("extensions-fact-url")
            },
            s.target.clone(),
            true,
        ));
        if !s.headers.is_empty() {
            facts.push((
                t!("extensions-fact-headers"),
                t!(
                    "extensions-fact-values-hidden",
                    names = s.headers.join(", ")
                )
                .to_string(),
                false,
            ));
        }
        if !s.env.is_empty() {
            facts.push((
                t!("extensions-fact-environment"),
                t!("extensions-fact-values-hidden", names = s.env.join(", ")).to_string(),
                false,
            ));
        }
        facts.push((
            t!("extensions-fact-tool-names"),
            format!("{}__<tool>", s.tool_prefix()),
            true,
        ));
        let rules = if s.rules.is_empty() {
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(t!("extensions-server-no-rules"))
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap(crate::ui::sp(6.))
                .children(s.rules.iter().map(rule_chip))
        };
        let cost = self.cs.get().and_then(|c| c.server(&s.name));
        detail_panel()
            .children(self.fix_box(s, cx))
            .children(self.render_cost(cost, matches!(s.health, Health::Off), cx))
            .child(agents::card(&format!("mcp-{}", s.name), lines))
            .child(facts_grid(facts))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(8.))
                    .child(ui::overline(&t!("extensions-server-permissions")))
                    .child(rules),
            )
            .children(
                self.browse_item_for_server(s).map(|item| {
                    self.details_button(format!("ext-details-mcp:{}", s.name), item, cx)
                }),
            )
    }

    /// A sign-in as it goes: three steps that fill in, and Cancel. Once it
    /// ended, Ready or why it failed, with Try again.
    fn sign_in_card(&self, sign_in: &signin::SignIn, cx: &mut Context<Self>) -> Div {
        use signin::{Mark, State};
        let name = display_name(&sign_in.server);
        let (title, tone, mark) = match &sign_in.state {
            State::Waiting => (
                t!("extensions-sign-in-waiting", name = name.as_str()),
                Tone::Info,
                "user",
            ),
            State::Done => (
                t!("extensions-sign-in-done", name = name.as_str()),
                Tone::Success,
                "checkmark-circle02",
            ),
            State::Failed(_) => (
                t!("extensions-sign-in-failed", name = name.as_str()),
                Tone::Danger,
                "alert-circle",
            ),
        };
        let id = |what: &str| SharedString::from(format!("ext-sign-in-{what}-{}", sign_in.server));
        let mut steps = div().flex().flex_col().gap(crate::ui::sp(6.));
        for (i, (text, m)) in sign_in.steps().into_iter().enumerate() {
            let (mark_el, color, word) = match m {
                Mark::Done => (
                    icon("checkmark-circle02", 14.)
                        .text_color(Tone::Success.color())
                        .into_any_element(),
                    theme::text(),
                    t!("extensions-sign-in-step-done"),
                ),
                Mark::Running => (
                    ui::spinner(14., Tone::Info.color()).into_any_element(),
                    theme::text(),
                    t!("extensions-sign-in-step-running"),
                ),
                Mark::Failed => (
                    icon("alert-circle", 14.)
                        .text_color(Tone::Danger.color())
                        .into_any_element(),
                    theme::text(),
                    t!("extensions-sign-in-step-failed"),
                ),
                Mark::Waiting => (
                    div()
                        .size(px(12.))
                        .m(px(1.))
                        .rounded_full()
                        .border_1()
                        .border_color(theme::border())
                        .into_any_element(),
                    theme::text_subtle(),
                    t!("extensions-sign-in-step-waiting"),
                ),
            };
            let again = i == 1 && m == Mark::Running;
            steps = steps.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .min_h(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(14.))
                            .child(mark_el),
                    )
                    .child(
                        div()
                            .id(id(&format!("step{i}")))
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Body)
                            .text_color(color)
                            .aria_label(SharedString::from(format!("{text}: {word}")))
                            .child(text),
                    )
                    .when(again, |d| {
                        let server = sign_in.server.clone();
                        d.child(
                            ui::button_with(
                                id("again"),
                                Some("link-square02"),
                                t!("extensions-sign-in-open-again"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.start_sign_in(&server, cx);
                                },
                            )),
                        )
                    }),
            );
        }
        let mut buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(8.));
        if let State::Failed(_) = sign_in.state {
            let server = sign_in.server.clone();
            buttons = buttons.child(
                ui::button_with(
                    id("retry"),
                    Some("user"),
                    t!("extensions-sign-in-retry"),
                    ButtonKind::Primary,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.start_sign_in(&server, cx);
                })),
            );
        }
        let (close, close_icon) = if sign_in.waiting() {
            (t!("extensions-sign-in-cancel"), "cancel01")
        } else {
            (t!("extensions-sign-in-close"), "checkmark-circle02")
        };
        buttons = buttons.child(
            ui::button_with(
                id("close"),
                Some(close_icon),
                close,
                ButtonKind::Outline,
                true,
            )
            .when(sign_in.waiting(), |b| {
                b.tooltip(ui::tip_text(t!("extensions-sign-in-cancel-tip")))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.drop_sign_in(cx);
            })),
        );
        div()
            .flex()
            .gap(crate::ui::sp(12.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(tone.color().opacity(0.35))
            .bg(tone.color().opacity(0.06))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .bg(tone.color().opacity(0.16))
                    .child(icon(mark, 15.).text_color(tone.color())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(8.))
                    .child(div().ty(Type::Body).text_color(theme::text()).child(title))
                    .child(steps)
                    .when_some(
                        match &sign_in.state {
                            State::Failed(why) => Some(why.clone()),
                            _ => None,
                        },
                        |d, why| {
                            d.child(
                                div()
                                    .ty(Type::Body)
                                    .text_color(theme::text_muted())
                                    .child(why),
                            )
                        },
                    )
                    .child(buttons),
            )
    }

    /// Why the server needs you and the buttons that fix it; none when it's fine.
    fn fix_box(&self, s: &Server, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(sign_in) = self.sign_in_of(&s.name) {
            return Some(self.sign_in_card(sign_in, cx));
        }
        let (why, fixes) = diagnose(s)?;
        let (_, tone) = health_badge(&s.health);
        let busy = self.op.as_ref() == Some(&s.name);
        let typing = self.token_for.as_ref() == Some(&s.name);
        let confirming = self.confirm_remove.as_ref() == Some(&s.name);
        let mut buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(8.));
        for (i, fix) in fixes.iter().copied().enumerate() {
            let label = if fix == Fix::Remove && confirming {
                t!("extensions-fix-remove-confirm")
            } else {
                fix.label()
            };
            let kind = match fix {
                Fix::Remove => ButtonKind::Danger,
                _ if i == 0 => ButtonKind::Primary,
                _ => ButtonKind::Outline,
            };
            let server = s.clone();
            buttons = buttons.child(
                ui::button_with(
                    SharedString::from(format!("ext-fix-{}-{i}", s.name)),
                    Some(fix.icon()),
                    label,
                    kind,
                    !busy,
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.fix(&server, fix, window, cx)
                    }))
                }),
            );
        }
        if busy {
            buttons = buttons.child(ui::spinner(14., theme::text_faint()));
        }
        let header_name = s.token_header().unwrap_or("Authorization").to_string();
        // A project server lives in the repo's `.mcp.json`, which is shared and
        // often committed: say so before the token goes in.
        let shared = s.scope == Scope::Project;
        let save_label = if shared {
            t!("extensions-token-save-shared")
        } else {
            t!("extensions-token-save")
        };
        let token_note = if shared {
            note(
                t!("extensions-token-shared-note", example = "${NAME}"),
                Tone::Warning,
            )
        } else {
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(t!("extensions-token-private-note"))
        };
        Some(
            div()
                .flex()
                .gap(crate::ui::sp(12.))
                .p(crate::ui::sp(12.))
                .rounded(crate::ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(tone.color().opacity(0.35))
                .bg(tone.color().opacity(0.06))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(28.))
                        .rounded(crate::ui::rad(ui::RADIUS))
                        .bg(tone.color().opacity(0.16))
                        .child(
                            icon(
                                if tone == Tone::Danger {
                                    "alert-circle"
                                } else {
                                    "help-circle"
                                },
                                15.,
                            )
                            .text_color(tone.color()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(crate::ui::sp(8.))
                        .child(div().ty(Type::Body).text_color(theme::text()).child(why))
                        .when(typing, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(crate::ui::sp(8.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_1()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .h(px(ui::BUTTON_H))
                                            .px(crate::ui::sp(8.))
                                            .rounded(crate::ui::rad(ui::RADIUS))
                                            .border_1()
                                            .border_color(theme::border_strong())
                                            .bg(theme::background())
                                            .ty(Type::Body)
                                            .child(
                                                icon("square-lock02", 13.)
                                                    .text_color(theme::text_subtle()),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .ty(Type::Caption)
                                                    .text_color(theme::text_subtle())
                                                    .child(format!("{header_name}:")),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(self.token.clone()),
                                            ),
                                    )
                                    .child(
                                        ui::button(
                                            "ext-token-save",
                                            save_label,
                                            ButtonKind::Primary,
                                            !busy,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.save_token(cx)),
                                        ),
                                    )
                                    .child(
                                        ui::button(
                                            "ext-token-cancel",
                                            "Cancel",
                                            ButtonKind::Ghost,
                                            true,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.token_for = None;
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            )
                            .child(token_note)
                        })
                        .when(!fixes.is_empty() && !typing, |d| d.child(buttons)),
                ),
        )
    }

    /// The servers that need you, each with its fix, above everything else.
    fn render_attention(&self, x: &ClaudeExtensions, cx: &mut Context<Self>) -> Option<Div> {
        let needy: Vec<&Server> = x
            .servers
            .iter()
            .filter(|s| {
                matches!(s.health, Health::Failed(_) | Health::Pending)
                    || (s.health == Health::NeedsAuth && !s.unused_connector())
                    // Its sign-in card stays until dismissed, even once it worked.
                    || self.sign_in_of(&s.name).is_some()
            })
            .collect();
        if needy.is_empty() {
            return None;
        }
        let mut cards = div().flex().flex_col().gap(crate::ui::sp(8.));
        for (i, s) in needy.into_iter().enumerate() {
            let (word, tone) = self.server_badge(s);
            cards = cards.child(
                div()
                    .id(("ext-needy", i))
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(12.))
                    .p(crate::ui::sp(16.))
                    .rounded(crate::ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::fill_raised())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(12.))
                            .child(logos::tile(logos::mark(&s.name, &s.target), 36.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .child(
                                                div()
                                                    .ty(Type::Heading)
                                                    .text_color(theme::text())
                                                    .child(display_name(&s.name)),
                                            )
                                            .child(status_pill(word, tone))
                                            .child(ui::tag(s.scope.label(), Tone::Neutral)),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .ty(Type::Caption)
                                            .text_color(theme::text_subtle())
                                            .child(s.target.clone()),
                                    ),
                            ),
                    )
                    .children(self.fix_box(s, cx)),
            );
        }
        Some(section(
            t!("extensions-attention-title"),
            t!("extensions-attention-about"),
            None,
            cards,
        ))
    }

    /// A plugin, for whichever agents have it: Claude Code's from its
    /// settings, Droid's from ~/.factory.
    fn plugin_row(
        &self,
        c: Option<&claude_ext::Plugin>,
        d: Option<&Installed>,
        cx: &mut Context<Self>,
    ) -> Div {
        let short = c.map_or_else(
            || d.map_or("", |d| droid_short(&d.id)).to_string(),
            |p| p.short().to_string(),
        );
        let key = format!("plugin:{short}");
        let open = self.open.as_ref() == Some(&key);
        let uses: Uses = [
            c.map_or(Use::Missing, |p| Use::on(p.enabled)),
            d.map_or(Use::Missing, |p| Use::on(p.enabled)),
        ];
        let mut tags: Vec<(String, u32)> = Vec::new();
        if let Some(p) = c {
            if p.skills > 0 {
                let n = t!("extensions-tag-skills", count = p.skills);
                tags.push((n.to_string(), CAT_BLUE));
            }
            if p.agents > 0 {
                let n = t!("extensions-tag-agents", count = p.agents);
                tags.push((n.to_string(), CAT_VIOLET));
            }
            if p.commands > 0 {
                let n = t!("extensions-tag-commands", count = p.commands);
                tags.push((n.to_string(), CAT_CYAN));
            }
            if !p.servers.is_empty() {
                tags.push(("MCP".into(), CAT_CORAL));
            }
            if p.hooks {
                tags.push((t!("extensions-tag-hooks").to_string(), CAT_AMBER));
            }
            if p.short().ends_with("-lsp") {
                tags.push((t!("extensions-tag-language-server").to_string(), CAT_SAND));
            }
        }
        // The picked agent's switch; with every agent, Claude Code's (Droid's
        // plugins have none here: its CLI turns them on and off).
        let on = match (self.show, c, d) {
            (Show::Only(Agent::Droid), _, Some(d)) => d.enabled,
            (_, Some(p), _) => p.enabled,
            (_, None, Some(d)) => d.enabled,
            _ => false,
        };
        let switch = c
            .filter(|_| self.show != Show::Only(Agent::Droid))
            .map(|p| {
                let id = p.id.clone();
                self.agent_switch(
                    format!("ext-switch-{id}"),
                    p.short().to_string(),
                    p.enabled,
                    self.plugin_busy.as_ref() == Some(&p.id),
                    false,
                    move |this, on, cx| this.set_plugin(id.clone(), on, cx),
                    cx,
                )
            });
        let seo = c.is_some_and(is_seo_claude) || d.is_some_and(is_seo_droid);
        let seo_button = seo.then(|| self.seo_button(cx)).flatten();
        let subtitle = match (c, d) {
            (Some(p), _) => format!("v{} · {}", p.version, p.marketplace()),
            (None, Some(i)) => format!(
                "v{} · {}",
                i.version,
                i.id.split_once('@').map_or("", |(_, m)| m)
            ),
            _ => String::new(),
        };
        let cost = c.and_then(|p| self.cs.get()?.plugin(&p.id));
        let header = row_base(SharedString::from(format!("ext-{key}")), ROW_H)
            .map(|d| ui::labelled(d, gpui::Role::Button, short.clone()))
            .when(open, |d| d.bg(theme::fill_hover()))
            .child(name_cell_with(
                logos::mark(&short, ""),
                32.,
                short.clone(),
                subtitle,
                !on,
                self.cost_text(cost),
            ))
            .child(cell(Some(STATUS_W)).child(self.status_cell(
                &uses,
                if on {
                    (t!("extensions-state-on"), Tone::Success)
                } else {
                    (t!("extensions-state-off"), Tone::Neutral)
                },
            )))
            .child(cell(Some(AGENTS_W)).child(agents::cell(self.show, &uses)))
            .child(cell(Some(SOURCE_W)).child(ui::tag(
                c.map_or("user", |p| p.scope.as_str()).to_string(),
                Tone::Neutral,
            )))
            .child(cell(Some(TAGS_W)).child(tag_list(&tags, 2)))
            .child(
                cell(Some(ACTIONS_W))
                    .justify_end()
                    .gap(crate::ui::sp(8.))
                    .children(seo_button)
                    .children(switch)
                    .child(
                        icon(if open { "arrow-up01" } else { "arrow-down01" }, 14.)
                            .text_color(theme::text_faint()),
                    ),
            )
            .on_click({
                let key = key.clone();
                cx.listener(move |this, _, _, cx| this.toggle_open(key.clone(), cx))
            });
        let detail = open.then(|| {
            let claude_toggle = c.and_then(|p| {
                let id = p.id.clone();
                self.toggle_for(cx, move |this, on, cx| this.set_plugin(id.clone(), on, cx))
            });
            let lines = vec![
                agents::Line {
                    agent: Agent::Claude,
                    uses: uses[0].clone(),
                    file: CLAUDE_SETTINGS.into(),
                    toggle: claude_toggle,
                    busy: c.is_some_and(|p| self.plugin_busy.as_ref() == Some(&p.id)),
                },
                agents::Line {
                    agent: Agent::Droid,
                    uses: uses[1].clone(),
                    file: d.map_or_else(|| DROID_PLUGINS.to_string(), |i| short_path(&i.path)),
                    toggle: None,
                    busy: false,
                },
            ];
            let mut facts = Vec::new();
            if let Some(p) = c {
                facts.push((t!("extensions-fact-id"), p.id.clone(), true));
                if !p.servers.is_empty() {
                    facts.push((t!("extensions-fact-servers"), p.servers.join(", "), false));
                }
                facts.push((
                    t!("extensions-fact-installed-in"),
                    short_path(&p.path),
                    true,
                ));
            } else if let Some(i) = d {
                facts.push((t!("extensions-fact-id"), i.id.clone(), true));
            }
            if seo && let Some(p) = &self.plugins {
                // l10n: a plugin's name.
                facts.push(("Claude SEO".into(), seo_state(p).0, false));
            }
            let manage = c.filter(|p| p.from_marketplace()).map(|p| {
                let (id, scope) = (p.id.clone(), p.scope.clone());
                let (up_id, up_scope) = (id.clone(), scope.clone());
                self.manage_buttons(
                    &format!("ext-{key}"),
                    &manage::plugin_name(&p.id),
                    &manage::remove_key("plugin", &p.id),
                    Some(Box::new(move |this, cx| {
                        this.update_plugin(up_id.clone(), up_scope.clone(), cx)
                    })),
                    Box::new(move |this, cx| this.remove_plugin(id.clone(), scope.clone(), cx)),
                    cx,
                )
            });
            let details = c
                .and_then(|p| self.browse_item_for_plugin(&p.id))
                .map(|item| self.details_button(format!("ext-details-{key}"), item, cx));
            detail_panel()
                .children(self.render_cost(cost, c.is_none_or(|p| !p.enabled), cx))
                .child(agents::card(&key, lines))
                .child(facts_grid(facts))
                .children(manage)
                .children(details)
        });
        div().flex().flex_col().child(header).children(detail)
    }

    /// Claude SEO while neither agent has it: its own install sets it up for both.
    fn seo_row(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let uses: Uses = [Use::Missing, Use::Missing];
        row_base("ext-plugin-seo".into(), ROW_H)
            .child(name_cell(
                logos::mark("seo", ""),
                32.,
                "claude-seo".into(),
                t!("extensions-seo-about").to_string(),
                true,
            ))
            .child(cell(Some(STATUS_W)).child(
                self.status_cell(&uses, (t!("extensions-seo-not-installed"), Tone::Neutral)),
            ))
            .child(cell(Some(AGENTS_W)).child(agents::cell(self.show, &uses)))
            .child(cell(Some(SOURCE_W)).child(ui::tag("user", Tone::Neutral)))
            .child(cell(Some(TAGS_W)).child(tag_list(
                &[(t!("extensions-seo-agents").to_string(), CAT_GREEN)],
                1,
            )))
            .child(
                cell(Some(ACTIONS_W))
                    .justify_end()
                    .children(self.seo_button(cx)),
            )
    }

    /// Install, Set up or Update for Claude SEO; none when it can't run here.
    fn seo_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.plugins.as_ref()?;
        let (status, action) = seo_state(p);
        let action = action?;
        let enabled = self.cwd.is_some();
        let kind = if matches!(action, SeoAction::Install | SeoAction::SetUp) {
            ButtonKind::Primary
        } else {
            ButtonKind::Outline
        };
        Some(
            ui::button("seo-install", action.label(), kind, enabled)
                .tooltip(ui::tip_text(t!("extensions-seo-tip", status = status)))
                .when(enabled, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.install_seo(cx)
                    }))
                })
                .into_any_element(),
        )
    }

    /// A skill, for whichever agents have it. Claude Code's opens its SKILL.md;
    /// Droid's has a switch.
    fn skill_row(
        &self,
        i: usize,
        source: &str,
        c: Option<&claude_ext::Skill>,
        d: Option<&extensions::Skill>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = c.map_or_else(|| d.map_or("", |d| d.name.as_str()), |s| s.name.as_str());
        let short = skill_short(name).to_string();
        let description = c.map_or_else(
            || d.map_or(String::new(), |d| d.description.clone()),
            |s| s.description.clone(),
        );
        let uses: Uses = [
            c.map_or(Use::Missing, |_| Use::On),
            d.map_or(Use::Missing, |d| Use::on(d.enabled)),
        ];
        let mark = if matches!(source, "personal" | "project") || c.is_none() {
            logos::mark(name, "")
        } else {
            logos::mark(source, "")
        };
        let dim = match self.show {
            Show::All => !uses.contains(&Use::On),
            Show::Only(a) => uses[a.index()] != Use::On,
        };
        let path = c.map(|s| s.path.join("SKILL.md"));
        let open_button = path.clone().map(|open_path| {
            ui::icon_button(
                SharedString::from(format!("skill-open-{source}-{i}")),
                "file01",
                14.,
                t!("extensions-skill-open-file"),
            )
            .aria_label(t!("extensions-skill-open-file-of", name = short.as_str()))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(ExtensionsEvent::Open(open_path.clone()))
            }))
        });
        // Droid's switch where its state is what the row is about.
        let switch = d
            .filter(|_| c.is_none() || self.show == Show::Only(Agent::Droid))
            .map(|d| {
                let n = d.name.clone();
                self.agent_switch(
                    format!("droid-skill-switch-{source}-{i}"),
                    t!("extensions-for-droid", name = d.name.as_str()).to_string(),
                    d.enabled,
                    self.droid_busy == Some(Busy::Skill(d.name.clone())),
                    false,
                    move |this, on, cx| this.toggle_droid_skill(n.clone(), on, cx),
                    cx,
                )
            });
        let cost = c.and_then(|s| self.cs.get()?.skill(&s.name));
        let off_button = self.skill_off_button(
            cost,
            SharedString::from(format!("skill-off-{source}-{i}")),
            cx,
        );
        let cost_line = self.cost_text(cost);
        let height = if cost_line.is_some() { ROW_H } else { 52. };
        // A plugin's skill goes with its plugin.
        let remove_button = c
            .filter(|_| matches!(source, "personal" | "project"))
            .map(|s| {
                let key = manage::remove_key("skill", &s.path.to_string_lossy());
                let confirming = self.confirm_remove.as_deref() == Some(key.as_str());
                let label = if confirming {
                    t!("extensions-fix-remove-confirm")
                } else {
                    t!("extensions-skill-remove", name = short.as_str())
                };
                let (name, path) = (short.clone(), s.path.clone());
                ui::icon_button(
                    SharedString::from(format!("skill-remove-{source}-{i}")),
                    "delete02",
                    14.,
                    label,
                )
                .when(confirming, |b| b.text_color(theme::error()))
                // action: none, acts on the installed item this tab shows.
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_skill(name.clone(), path.clone(), cx)
                }))
            });
        let busy = c.is_some() && self.doing(&short).is_some();
        let row = row_base(SharedString::from(format!("skill-{source}-{i}")), height)
            .child(name_cell_with(
                mark,
                28.,
                short.clone(),
                description,
                dim,
                cost_line,
            ))
            .child(cell(Some(AGENTS_W)).child(agents::cell(self.show, &uses)))
            .child(cell(Some(SOURCE_W)).child(ui::tag(source.to_string(), Tone::Neutral)))
            .child(
                cell(Some(SKILL_ACTIONS_W))
                    .justify_end()
                    .gap(crate::ui::sp(8.))
                    .children(off_button)
                    .children(switch)
                    .when(busy, |d| d.child(ui::spinner(14., theme::text_faint())))
                    .when(!busy, |d| d.children(remove_button))
                    .children(open_button),
            );
        match (path, d) {
            (Some(path), _) => row
                .map(|r| {
                    ui::labelled(
                        r,
                        gpui::Role::Button,
                        t!("extensions-skill-open", name = short.as_str()),
                    )
                })
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(ExtensionsEvent::Open(path.clone()))),
                ),
            (None, Some(d)) => {
                let (n, on) = (d.name.clone(), d.enabled);
                row.map(|r| ui::as_switch(r, t!("extensions-for-droid", name = short.as_str()), on))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_droid_skill(n.clone(), !on, cx)
                    }))
            }
            (None, None) => row,
        }
    }

    fn render_permissions(
        &self,
        x: &ClaudeExtensions,
        rules: Vec<&claude_ext::Rule>,
        filtering: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = &x.permissions;
        let (mode, about) = match &p.mode {
            Some((m, source)) => (
                m.clone(),
                t!(
                    "extensions-permissions-mode-set",
                    source = source.to_string()
                ),
            ),
            // l10n: Claude Code's name for the mode.
            None => (
                "default".to_string(),
                t!("extensions-permissions-mode-default"),
            ),
        };
        let mut files = div().flex().flex_wrap().gap(crate::ui::sp(6.));
        for (i, (source, path)) in p.files.iter().enumerate() {
            let path = path.clone();
            files =
                files.child(
                    div()
                        .id(("ext-settings", i))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(ui::BUTTON_H))
                        .px(crate::ui::sp(8.))
                        .rounded(crate::ui::rad(ui::RADIUS))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::background())
                        .cursor_pointer()
                        .hover(|d| d.bg(theme::fill_hover()))
                        .ty(Type::Label)
                        .text_color(theme::text_muted())
                        .child(icon("file01", 13.).text_color(theme::text_subtle()))
                        .child(div().text_color(theme::text()).child(source.to_string()))
                        .child(short_path(&path))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ExtensionsEvent::Open(path.clone()))
                        })),
                );
        }
        let banner = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(12.))
            .px(crate::ui::sp(16.))
            .py(crate::ui::sp(12.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(crate::ui::rad(ui::RADIUS))
                    .bg(theme::fill_selected())
                    .child(icon("shield-alert", 16.).text_color(theme::text())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(
                                div()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(t!("extensions-permissions-mode")),
                            )
                            .child(ui::tag(mode, Tone::Accent)),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(about),
                    ),
            )
            .child(files);

        let all = filtering || self.unfolded.contains("rules");
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut ordered: Vec<&&claude_ext::Rule> = Vec::new();
        for kind in [RuleKind::Deny, RuleKind::Ask, RuleKind::Allow] {
            ordered.extend(rules.iter().filter(|r| r.kind == kind));
        }
        let fold = 30;
        for (i, r) in ordered
            .iter()
            .take(if all { usize::MAX } else { fold })
            .enumerate()
        {
            let (tool, target) = split_rule(&r.rule);
            let tone = rule_tone(r.kind);
            let lead = match tool.strip_prefix("mcp__") {
                Some(server) => logos::tile(
                    logos::mark(
                        &server
                            .split("__")
                            .next()
                            .unwrap_or(server)
                            .replace('_', " "),
                        "",
                    ),
                    24.,
                ),
                None => div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(24.))
                    .rounded(crate::ui::rad(ui::RADIUS_SM))
                    .bg(theme::fill_selected())
                    .child(icon(tool_icon(tool), 13.).text_color(theme::text_muted())),
            };
            rows.push(
                div()
                    .id(("ext-rule", i))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(16.))
                    .h(px(44.))
                    .px(crate::ui::sp(16.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .child(
                        cell(None)
                            .gap(crate::ui::sp(8.))
                            .child(lead)
                            .child(
                                div()
                                    .flex_none()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tool.to_string()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .ty(Type::Mono)
                                    .text_color(theme::text_subtle())
                                    .child(target.to_string()),
                            ),
                    )
                    .child(cell(Some(STATUS_W)).child(status_pill(rule_word(r.kind), tone)))
                    .child(cell(Some(AGENTS_W)).child(agents::cell(self.show, &RULE_USES)))
                    .child(cell(Some(SOURCE_W)).child(ui::tag(r.source, Tone::Neutral)))
                    .into_any_element(),
            );
        }
        if !all && ordered.len() > fold {
            rows.push(
                group_row(
                    String::new(),
                    Some(
                        self.show_all("rules".into(), ordered.len(), cx)
                            .into_any_element(),
                    ),
                )
                .into_any_element(),
            );
        }
        if ordered.is_empty() {
            rows.push(empty_row(&t!("extensions-permissions-empty")).into_any_element());
        }
        let n = |k: RuleKind| p.rules.iter().filter(|r| r.kind == k).count();
        let aside = div()
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .child(t!(
                "extensions-permissions-count",
                allow = n(RuleKind::Allow),
                ask = n(RuleKind::Ask),
                deny = n(RuleKind::Deny)
            ));
        section(
            t!("extensions-permissions-title"),
            t!("extensions-permissions-about"),
            Some(aside.into_any_element()),
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(12.))
                .child(banner)
                .child(table(&RULE_COLS, rows)),
        )
    }

    fn show_all(&self, key: String, n: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("ext-all-{key}")))
            .flex()
            .items_center()
            .gap(crate::ui::sp(4.))
            .h(px(24.))
            .px(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS_SM))
            .cursor_pointer()
            .ty(Type::Label)
            .text_color(theme::text_muted())
            .hover(|d| d.bg(theme::fill_selected()).text_color(theme::text()))
            .child(t!("extensions-show-all", count = n))
            .child(icon("arrow-down01", 12.).text_color(theme::text_subtle()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.unfolded.insert(key.clone());
                cx.notify();
            }))
    }
}

// ---------------------------------------------------------------------------
// The table.

struct Col {
    label: &'static str,
    width: Option<f32>,
}

const STATUS_W: f32 = 136.;
const AGENTS_W: f32 = 150.;
const SOURCE_W: f32 = 104.;
const TAGS_W: f32 = 210.;
const ACTIONS_W: f32 = 100.;
/// A skill's actions: Turn off beside Open SKILL.md.
const SKILL_ACTIONS_W: f32 = 140.;
const ROW_H: f32 = 60.;

const SERVER_COLS: [Col; 6] = [
    Col {
        label: "Name",
        width: None,
    },
    Col {
        label: "Status",
        width: Some(STATUS_W),
    },
    Col {
        label: "Agents",
        width: Some(AGENTS_W),
    },
    Col {
        label: "Scope",
        width: Some(SOURCE_W),
    },
    Col {
        label: "Details",
        width: Some(TAGS_W),
    },
    Col {
        label: "",
        width: Some(ACTIONS_W),
    },
];
const PLUGIN_COLS: [Col; 6] = [
    Col {
        label: "Name",
        width: None,
    },
    Col {
        label: "Status",
        width: Some(STATUS_W),
    },
    Col {
        label: "Agents",
        width: Some(AGENTS_W),
    },
    Col {
        label: "Scope",
        width: Some(SOURCE_W),
    },
    Col {
        label: "Brings",
        width: Some(TAGS_W),
    },
    Col {
        label: "",
        width: Some(ACTIONS_W),
    },
];
const SKILL_COLS: [Col; 4] = [
    Col {
        label: "Name",
        width: None,
    },
    Col {
        label: "Agents",
        width: Some(AGENTS_W),
    },
    Col {
        label: "Source",
        width: Some(SOURCE_W),
    },
    Col {
        label: "",
        width: Some(SKILL_ACTIONS_W),
    },
];
const RULE_COLS: [Col; 4] = [
    Col {
        label: "Rule",
        width: None,
    },
    Col {
        label: "Effect",
        width: Some(STATUS_W),
    },
    Col {
        label: "Agents",
        width: Some(AGENTS_W),
    },
    Col {
        label: "Source",
        width: Some(SOURCE_W),
    },
];
const CAT_BLUE: u32 = theme::CATEGORY[0];
const CAT_AMBER: u32 = theme::CATEGORY[1];
const CAT_GREEN: u32 = theme::CATEGORY[2];
const CAT_VIOLET: u32 = theme::CATEGORY[3];
const CAT_CORAL: u32 = theme::CATEGORY[4];
const CAT_CYAN: u32 = theme::CATEGORY[5];
const CAT_SAND: u32 = theme::CATEGORY[7];

/// The name column's least width: below it the table scrolls sideways
/// instead of squeezing names to nothing under the fixed columns.
const NAME_MIN_W: f32 = 180.;

fn table(cols: &[Col], rows: Vec<AnyElement>) -> Stateful<Div> {
    // Cells, the gaps between them and the padding at both ends.
    let min_w = cols
        .iter()
        .map(|c| match c.width {
            None => NAME_MIN_W,
            Some(TAGS_W) => TAGS_MIN_W,
            Some(w) => w,
        })
        .sum::<f32>()
        + 16. * (cols.len() as f32 - 1.)
        + 32.;
    let id: SharedString = format!(
        "ext-table-{}",
        cols.iter().map(|c| c.label).collect::<String>()
    )
    .into();
    let header = div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(16.))
        .h(px(36.))
        .px(crate::ui::sp(16.))
        .bg(theme::fill_raised())
        .children(cols.iter().map(|c| {
            cell(c.width)
                .ty(Type::Label)
                .text_color(theme::text_subtle())
                .child(c.label)
        }));
    div()
        .id(id)
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border())
        .bg(theme::background())
        .overflow_x_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(min_w))
                .child(header)
                .children(rows),
        )
}

/// How narrow the tags column gets: beside the left column the table is often
/// narrower than its columns, and the tags give way before the name does.
const TAGS_MIN_W: f32 = 64.;

fn cell(width: Option<f32>) -> Div {
    match width {
        Some(TAGS_W) => div()
            .flex()
            .flex_shrink(1.)
            .min_w(px(TAGS_MIN_W))
            .overflow_hidden()
            .items_center()
            .w(px(TAGS_W)),
        Some(w) => div().flex().flex_none().items_center().w(px(w)),
        None => div().flex().flex_1().min_w(px(NAME_MIN_W)).items_center(),
    }
}

fn row_base(id: SharedString, height: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(crate::ui::sp(16.))
        // A row grows when its cost line wraps in a narrow Name column.
        .min_h(px(height))
        .py(crate::ui::sp(6.))
        .px(crate::ui::sp(16.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .cursor_pointer()
        .hover(|d| d.bg(theme::fill_hover()))
}

fn name_cell(mark: logos::Mark, size: f32, title: String, subtitle: String, dim: bool) -> Div {
    name_cell_with(mark, size, title, subtitle, dim, None)
}

/// [`name_cell`] with a quiet third line: what the item costs in tokens.
/// Where a skill comes from, as its row and group say.
fn skill_source(c: Option<&claude_ext::Skill>, d: Option<&extensions::Skill>) -> String {
    match (c, d) {
        (Some(s), _) => s.source.clone(),
        (None, Some(s)) if !s.location.is_empty() => s.location.clone(),
        _ => "other".to_string(),
    }
}

type SkillPair<'a> = (Option<&'a claude_ext::Skill>, Option<&'a extensions::Skill>);

/// The skills in the groups the list shows. Sorted by cost it is one group in
/// the order given, so the sort only reorders rows.
fn skill_groups<'a, 'b>(
    merged: &'b [SkillPair<'a>],
    by_cost: bool,
) -> Vec<(String, Vec<&'b SkillPair<'a>>)> {
    if by_cost {
        return vec![(String::new(), merged.iter().collect())];
    }
    let mut groups: Vec<(String, Vec<&SkillPair>)> = Vec::new();
    for pair in merged {
        let src = skill_source(pair.0, pair.1);
        match groups.iter_mut().find(|(g, _)| *g == src) {
            Some((_, rows)) => rows.push(pair),
            None => groups.push((src, vec![pair])),
        }
    }
    groups
}

fn name_cell_with(
    mark: logos::Mark,
    size: f32,
    title: String,
    subtitle: String,
    dim: bool,
    cost: Option<String>,
) -> Div {
    cell(None)
        .gap(crate::ui::sp(12.))
        .child(logos::tile(mark, size).when(dim, |d| d.opacity(0.55)))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(crate::ui::sp(1.))
                .child(
                    div()
                        .truncate()
                        .ty(Type::Body)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if dim {
                            theme::text_muted()
                        } else {
                            theme::text()
                        })
                        .child(title),
                )
                .when(!subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(subtitle),
                    )
                })
                .when_some(cost, |d, cost| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(cost),
                    )
                }),
        )
}

/// A state in an outlined pill: a dot in the state's color and the word.
fn status_pill(word: impl Into<SharedString>, tone: Tone) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(6.))
        .h(px(24.))
        .px(crate::ui::sp(8.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border())
        .bg(theme::fill_raised())
        .ty(Type::Label)
        .text_color(theme::text())
        .child(div().size(px(6.)).rounded_full().bg(tone.color()))
        .child(word.into())
}

/// Colored chips, the first `max` of them and a "+N" for the rest.
fn tag_list(tags: &[(String, u32)], max: usize) -> Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(4.))
        .overflow_hidden()
        .children(
            tags.iter()
                .take(max)
                .map(|(t, c)| ui::tag(t.clone(), rgb(*c))),
        )
        .when(tags.len() > max, |d| {
            d.child(ui::tag(format!("+{}", tags.len() - max), Tone::Neutral))
        })
}

fn group_row(label: String, action: Option<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .h(px(36.))
        .px(crate::ui::sp(16.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .bg(theme::fill_raised())
        .when(!label.is_empty(), |d| d.child(ui::overline(&label)))
        .child(div().flex_1())
        .children(action)
}

fn empty_row(text: &str) -> Div {
    div()
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(16.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .ty(Type::Body)
        .text_color(theme::text_subtle())
        .child(text.to_string())
}

fn detail_panel() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(16.))
        .pl(crate::ui::sp(60.))
        .pr(crate::ui::sp(16.))
        .py(crate::ui::sp(16.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .bg(theme::fill_raised())
}

/// Label over value, two to a line.
fn facts_grid(facts: Vec<(SharedString, String, bool)>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap_y(crate::ui::sp(12.))
        .children(facts.into_iter().map(|(label, value, mono)| {
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(4.))
                .w(relative(0.5))
                .pr(crate::ui::sp(16.))
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .ty(if mono { Type::Mono } else { Type::Body })
                        .text_color(theme::text())
                        .child(value),
                )
        }))
}

fn section(
    title: SharedString,
    about: SharedString,
    aside: Option<AnyElement>,
    content: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(12.))
        .child(
            div()
                .flex()
                .items_end()
                .gap(crate::ui::sp(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(crate::ui::sp(2.))
                        .child(ui::heading(title))
                        .child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(about),
                        ),
                )
                .children(aside),
        )
        .child(content)
}

fn switch_or_spinner(on: bool, busy: bool, locked: bool) -> AnyElement {
    if busy {
        div()
            .w(px(30.))
            .flex()
            .justify_center()
            .child(ui::spinner(14., theme::text_faint()))
            .into_any_element()
    } else {
        div()
            .when(locked, |d| d.opacity(0.4))
            .child(ui::switch(on))
            .into_any_element()
    }
}

/// Where each agent reads an item from, for the Agents card.
const CLAUDE_MCP: &str = "~/.claude.json or .mcp.json";
const CLAUDE_SETTINGS: &str = "~/.claude/settings.json";
const DROID_MCP: &str = "~/.factory/mcp.json";
const DROID_PLUGINS: &str = "~/.factory/plugins";

/// Why Droid can't use an item Claude Code has: keys in `locales/en.arb`,
/// which `agents` looks up when it shows them.
const CONNECTOR_NOT_FOR_DROID: crate::l10n::Text =
    crate::l10n::Text::Key("extensions-cannot-connector");
const RULES_NOT_FOR_DROID: crate::l10n::Text = crate::l10n::Text::Key("extensions-cannot-rules");

/// A permission rule is Claude Code's alone.
const RULE_USES: Uses = [Use::On, Use::Cannot(RULES_NOT_FOR_DROID)];

/// What a search for Claude SEO's row matches.
const SEO_WORDS: &str =
    // l10n: search words for a plugin with an English name and README.
    "claude-seo Claude SEO audits schema core web vitals geo sitemap backlinks local";

fn claude_server_file(scope: &Scope) -> String {
    match scope {
        Scope::User | Scope::Local => "~/.claude.json".into(),
        Scope::Project => ".mcp.json".into(),
        Scope::Plugin(p) => t!("extensions-file-plugin", plugin = p.as_str()).to_string(),
        Scope::ClaudeAi => t!("extensions-file-claude-ai").to_string(),
    }
}

fn droid_server_file(source: &str) -> String {
    match source {
        "project" => ".factory/mcp.json".into(),
        "user" | "" => DROID_MCP.into(),
        other => other.to_string(),
    }
}

/// How Claude Code and Droid stand with an MCP server Claude Code has.
fn server_uses(s: &Server, droid: Option<&McpServer>) -> Uses {
    let claude = Use::on(s.health != Health::Off);
    let droid = match droid {
        Some(d) => Use::on(d.enabled()),
        None if s.scope == Scope::ClaudeAi => Use::Cannot(CONNECTOR_NOT_FOR_DROID),
        None => Use::Missing,
    };
    [claude, droid]
}

fn droid_server_state(s: &McpServer) -> (SharedString, Tone) {
    match s.status.as_str() {
        "disabled" => (t!("extensions-state-off"), Tone::Neutral),
        "failed" => (t!("extensions-state-failing"), Tone::Danger),
        "connected" | "running" | "ready" => (t!("extensions-state-connected"), Tone::Success),
        _ if s.tools > 0 => (t!("extensions-state-connected"), Tone::Success),
        _ => (t!("extensions-state-on"), Tone::Info),
    }
}

/// `claude-seo@claude-seo` → `claude-seo`.
fn droid_short(id: &str) -> &str {
    id.split('@').next().unwrap_or(id)
}

/// `claude-seo:seo-audit` → `seo-audit`: a plugin's skill and Droid's of the
/// same name are one row.
fn skill_short(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn is_seo_claude(p: &claude_ext::Plugin) -> bool {
    p.id == plugins::SEO_CLAUDE
}

fn is_seo_droid(i: &Installed) -> bool {
    i.id == plugins::SEO_DROID
}

/// What Claude SEO's button does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum SeoAction {
    Install,
    SetUp,
    Update,
}

impl SeoAction {
    fn label(self) -> SharedString {
        match self {
            SeoAction::Install => t!("extensions-seo-install"),
            SeoAction::SetUp => t!("extensions-seo-set-up"),
            SeoAction::Update => t!("extensions-seo-update"),
        }
    }
}

/// Claude SEO's status line and button (none when it can't run).
fn seo_state(p: &Plugins) -> (String, Option<SeoAction>) {
    if !p.python {
        return (t!("extensions-seo-needs-python").to_string(), None);
    }
    let Some((droid, droid_rt)) = &p.seo_droid else {
        return (
            t!("extensions-seo-not-installed").to_string(),
            Some(SeoAction::Install),
        );
    };
    let ready = |rt: &Option<Runtime>| rt.as_ref().is_some_and(|r| r.ready && r.browser);
    if !ready(droid_rt) || p.seo_claude.as_ref().is_some_and(|(_, rt)| !ready(rt)) {
        return (
            t!("extensions-seo-needs-setup").to_string(),
            Some(SeoAction::SetUp),
        );
    }
    let status = match &p.seo_claude {
        Some((c, _)) => t!(
            "extensions-seo-ready-both",
            droid = droid.version.as_str(),
            claude = c.version.as_str()
        ),
        None if p.claude_cli => t!(
            "extensions-seo-ready-not-claude",
            droid = droid.version.as_str()
        ),
        None => t!("extensions-seo-ready", droid = droid.version.as_str()),
    };
    (status.to_string(), Some(SeoAction::Update))
}

/// A server's state in lower case, for a search and a line of text.
fn health_label(h: &Health) -> SharedString {
    match h {
        Health::Connected => t!("extensions-health-connected"),
        Health::NeedsAuth => t!("extensions-health-needs-auth"),
        Health::Pending => t!("extensions-health-pending"),
        Health::Failed(_) => t!("extensions-health-failing"),
        Health::Off => t!("extensions-health-off"),
        Health::Unknown => t!("extensions-health-unknown"),
    }
}

fn health_badge(h: &Health) -> (SharedString, Tone) {
    match h {
        Health::Connected => (t!("extensions-state-connected"), Tone::Success),
        Health::NeedsAuth => (t!("extensions-state-needs-auth"), Tone::Warning),
        Health::Pending => (t!("extensions-state-pending"), Tone::Info),
        Health::Failed(_) => (t!("extensions-state-failing"), Tone::Danger),
        Health::Off => (t!("extensions-state-turned-off"), Tone::Neutral),
        Health::Unknown => (t!("extensions-state-no-answer"), Tone::Neutral),
    }
}

/// `plugin:posthog:posthog` → `posthog`, `claude.ai Gmail` → `Gmail`.
fn display_name(name: &str) -> String {
    let name = name.strip_prefix("claude.ai ").unwrap_or(name);
    name.rsplit(':').next().unwrap_or(name).to_string()
}

fn rule_tone(kind: RuleKind) -> Tone {
    match kind {
        RuleKind::Allow => Tone::Success,
        RuleKind::Ask => Tone::Warning,
        RuleKind::Deny => Tone::Danger,
    }
}

fn rule_chip(r: &claude_ext::Rule) -> Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .max_w(px(420.))
        .h(px(24.))
        .px(crate::ui::sp(8.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border())
        .bg(theme::background())
        .child(
            div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(rule_tone(r.kind).color()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .ty(Type::Mono)
                .text_color(theme::text_muted())
                .child(r.rule.clone()),
        )
        .child(
            div()
                .flex_none()
                .ty(Type::Caption)
                .text_color(theme::text_faint())
                .child(r.source),
        )
}

/// `Bash(git push:*)` → (`Bash`, `git push:*`); `mcp__posthog__*` → (`mcp__posthog__*`, ``).
fn split_rule(rule: &str) -> (&str, &str) {
    match rule.split_once('(') {
        Some((tool, rest)) => (tool, rest.strip_suffix(')').unwrap_or(rest)),
        None => (rule, ""),
    }
}

fn tool_icon(tool: &str) -> &'static str {
    match tool {
        "Bash" | "PowerShell" => "computer-terminal01",
        "Read" | "Glob" | "Grep" => "file01",
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "pencil-edit01",
        "WebFetch" | "WebSearch" => "globe",
        "Task" | "Agent" => "bot",
        "Skill" => "sparkles",
        _ => "wrench01",
    }
}

fn rule_word(kind: RuleKind) -> SharedString {
    match kind {
        RuleKind::Allow => t!("extensions-rule-allow"),
        RuleKind::Ask => t!("extensions-rule-ask"),
        RuleKind::Deny => t!("extensions-rule-deny"),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

fn note(text: impl Into<SharedString>, tone: Tone) -> Div {
    div()
        .px(crate::ui::sp(12.))
        .py(crate::ui::sp(8.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .bg(tone.color().opacity(0.1))
        .ty(Type::Body)
        .text_color(tone.color())
        .child(text.into())
}

/// `~/.claude/settings.json` rather than the whole home path.
fn short_path(p: &std::path::Path) -> String {
    let home = crate::platform::home();
    match p.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

impl ExtensionsView {
    /// Picks whose state the cells say. The sections stay as they are.
    fn set_show(&mut self, show: Show, cx: &mut Context<Self>) {
        self.show = show;
        self.refresh_if_stale(cx);
        cx.notify();
    }

    /// Shows one list of Installed, or Browse, with the search box worded for it.
    fn set_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.kind = kind;
        if kind != Kind::Marketplace {
            self.pages.page = Page::Installed;
        }
        self.open = None;
        let hint = match kind {
            Kind::Marketplace => t!("extensions-search-all"),
            Kind::Servers => t!("extensions-filter-servers"),
            Kind::Plugins => t!("extensions-filter-plugins"),
            Kind::Skills => t!("extensions-filter-skills"),
            Kind::Permissions => t!("extensions-filter-rules"),
        };
        self.query.update(cx, |q, cx| q.set_placeholder(hint, cx));
        cx.notify();
    }

    /// The pages, as tabs over the view (`crate::subnav`): what there is to
    /// add, then what is installed. Where to install and the categories are
    /// `filters`.
    pub fn nav(&self) -> Vec<Line> {
        // Home, Community and an item's page have no tabs over them; the pages
        // that still draw Browse's lists or Installed's have theirs.
        let installed_page = self.pages.page == Page::Installed;
        // An item's page is a page of its own, with no list tabs over it.
        let detail_page = matches!(self.pages.page, Page::Detail { .. });
        if !installed_page && (!self.pages.page.browses() || detail_page) {
            return Vec::new();
        }
        let mut out = Vec::new();
        if installed_page {
            self.installed_nav(&mut out);
            return out;
        }
        out.push(Line::Heading(t!("extensions-nav-browse")));
        for (m, key, label, icon_name) in [
            (
                Market::Plugins,
                "market:plugins",
                t!("extensions-nav-plugins"),
                "cube",
            ),
            (
                Market::Registry,
                "market:registry",
                t!("extensions-nav-servers"),
                "link01",
            ),
            (
                Market::Skills,
                "market:skills",
                t!("extensions-nav-skills"),
                "sparkles",
            ),
            (
                Market::Widgets,
                "market:widgets",
                t!("extensions-nav-widgets"),
                "dashboard-square01",
            ),
        ] {
            let on = self.kind == Kind::Marketplace && self.market == m;
            out.push(Line::Entry(
                Entry::new(key, Lead::Icon(icon_name), label)
                    .count(self.browse_count(m))
                    .on(on),
            ));
        }

        out
    }

    /// Installed's lists, as tabs over its page.
    fn installed_nav(&self, out: &mut Vec<Line>) {
        // The same pages for every agent: Show for changes the words only.
        out.push(Line::Heading(t!("extensions-nav-installed")));
        let problems = match self.show {
            Show::Only(Agent::Droid) => 0,
            _ => self.problems(),
        };
        let [servers, plugins, skills, rules] = self.installed_counts();
        let rows: [(Kind, SharedString, &str, Option<usize>); 4] = [
            (
                Kind::Servers,
                t!("extensions-nav-servers"),
                "link01",
                servers,
            ),
            (Kind::Plugins, t!("extensions-nav-plugins"), "cube", plugins),
            (
                Kind::Skills,
                t!("extensions-nav-skills"),
                "sparkles",
                skills,
            ),
            (
                Kind::Permissions,
                t!("extensions-nav-permissions"),
                "shield-alert",
                rules,
            ),
        ];
        for (k, label, icon_name, n) in rows {
            let entry = Entry::new(kind_key(k), Lead::Icon(icon_name), label).on(self.kind == k);
            // Servers that need you say how many, not how many there are.
            let entry = if k == Kind::Servers && problems > 0 {
                entry.count(Some(problems)).tone(Some(Tone::Warning))
            } else {
                entry.count(n)
            };
            out.push(Line::Entry(entry));
        }
    }

    /// How many rows each Installed page has, every agent's items once.
    fn installed_counts(&self) -> [Option<usize>; 4] {
        let Some(x) = self.claude.data.as_ref() else {
            return [None; 4];
        };
        let droid = self.droid.as_ref();
        let used: Vec<&Server> = x.servers.iter().filter(|s| !s.unused_connector()).collect();
        let droid_servers: Vec<&McpServer> =
            droid.map_or(Vec::new(), |d| d.servers.iter().collect());
        let servers = agents::merge(
            &used,
            |s| display_name(&s.name),
            &droid_servers,
            |d| d.name.clone(),
        )
        .len();
        let plugins = agents::merge(
            &x.plugins,
            |p| p.short().to_string(),
            self.plugins.as_ref().map_or(&[][..], |p| &p.droid),
            |i| droid_short(&i.id).to_string(),
        )
        .len();
        let skills = agents::merge(
            &x.skills,
            |s| skill_short(&s.name).to_string(),
            droid.map_or(&[][..], |d| &d.skills),
            |s| s.name.clone(),
        )
        .len();
        [
            Some(servers),
            Some(plugins),
            Some(skills),
            Some(x.permissions.rules.len()),
        ]
    }

    /// What narrows the page, in a quieter row under the tabs: where to
    /// install and, in Browse, its categories.
    pub fn filters(&self) -> Vec<Line> {
        let mut out = self.target_lines();
        if self.kind == Kind::Marketplace {
            out.extend(self.category_lines());
        }
        out
    }

    /// Opens the page `key` of `nav` names.
    pub fn pick_nav(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "market:plugins" => self.show_market(Market::Plugins, cx),
            "market:registry" => self.show_market(Market::Registry, cx),
            "market:skills" => self.show_market(Market::Skills, cx),
            "market:widgets" => self.show_market(Market::Widgets, cx),
            "target:" => self.pick_target(None, cx),
            "cat:" => self.pick_category(None, cx),
            _ => {
                if let Some(id) = key.strip_prefix("target:") {
                    self.pick_target(Some(id.to_string()), cx);
                } else if let Some(g) = key.strip_prefix("cat:") {
                    self.pick_category(Some(g.to_string()), cx);
                } else if let Some(k) = [
                    Kind::Servers,
                    Kind::Plugins,
                    Kind::Skills,
                    Kind::Permissions,
                ]
                .into_iter()
                .find(|k| kind_key(*k) == key)
                {
                    self.set_kind(k, cx);
                }
            }
        }
    }

    /// The last error and what the last action did.
    fn render_notes(&self) -> Option<Div> {
        (self.error.is_some() || self.notice.is_some()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .when_some(self.error.clone(), |d, e| d.child(note(e, Tone::Danger)))
                .when_some(self.notice.clone(), |d, n| d.child(note(n, Tone::Success)))
        })
    }
}

/// The key of an Installed page in `nav`.
fn kind_key(k: Kind) -> &'static str {
    match k {
        Kind::Servers => "kind:servers",
        Kind::Plugins => "kind:plugins",
        Kind::Skills => "kind:skills",
        Kind::Permissions => "kind:permissions",
        Kind::Marketplace => "market",
    }
}

impl Render for ExtensionsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.render_header(cx);
        let page = self.render_page(cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::background())
            .font_sans()
            .text_color(theme::content())
            .child(header)
            .child(div().flex().flex_1().min_h_0().child(page))
    }
}

fn ago(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        t!("extensions-ago-now").to_string()
    } else if s < 3600 {
        t!("extensions-ago-minutes", count = s / 60).to_string()
    } else {
        t!("extensions-ago-hours", count = s / 3600).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::plugins::Installed;

    fn seo(version: &str, ready: bool) -> (Installed, Option<Runtime>) {
        let installed = Installed {
            id: "x".into(),
            version: version.into(),
            path: "/x".into(),
            enabled: true,
        };
        (
            installed,
            Some(Runtime {
                ready,
                browser: true,
                version: "2.4.2".into(),
            }),
        )
    }

    #[test]
    fn seo_card_states() {
        let mut p = Plugins {
            python: true,
            claude_cli: true,
            ..Default::default()
        };
        assert_eq!(
            seo_state(&p),
            ("Not installed".into(), Some(SeoAction::Install))
        );
        p.seo_droid = Some(seo("4b99de2", true));
        assert_eq!(
            seo_state(&p),
            (
                "Ready · Droid 4b99de2 · not in Claude Code".into(),
                Some(SeoAction::Update)
            )
        );
        p.seo_claude = Some(seo("2.4.2", false));
        assert_eq!(
            seo_state(&p),
            (
                "Installed · runtime needs setup".into(),
                Some(SeoAction::SetUp)
            )
        );
        p.seo_claude = Some(seo("2.4.2", true));
        assert_eq!(
            seo_state(&p),
            (
                "Ready · Droid 4b99de2 · Claude Code 2.4.2".into(),
                Some(SeoAction::Update)
            )
        );
        p.python = false;
        assert_eq!(seo_state(&p).1, None);
    }

    #[test]
    fn cost_sort_only_reorders_skills() {
        let mk = |n: &str, src: &str| claude_ext::Skill {
            name: n.into(),
            description: String::new(),
            source: src.into(),
            path: PathBuf::new(),
        };
        let (a, b, c) = (mk("a", "personal"), mk("b", "project"), mk("c", "personal"));
        let merged: Vec<SkillPair> = vec![(Some(&a), None), (Some(&b), None), (Some(&c), None)];
        let by_source = skill_groups(&merged, false);
        assert_eq!(by_source.len(), 2);
        assert_eq!(by_source[0].0, "personal");
        assert_eq!(by_source[0].1.len(), 2);
        let by_cost = skill_groups(&merged, true);
        assert_eq!(by_cost.len(), 1);
        let names: Vec<_> = by_cost[0]
            .1
            .iter()
            .map(|p| p.0.unwrap().name.clone())
            .collect();
        assert_eq!(names, ["a", "b", "c"]);
        // Each row still reads its own source.
        assert_eq!(skill_source(by_cost[0].1[1].0, None), "project");
    }

    #[test]
    fn splits_rules() {
        assert_eq!(split_rule("Bash(git push:*)"), ("Bash", "git push:*"));
        assert_eq!(split_rule("mcp__posthog__*"), ("mcp__posthog__*", ""));
        assert_eq!(display_name("plugin:posthog:posthog"), "posthog");
        assert_eq!(display_name("claude.ai Google Drive"), "Google Drive");
    }
}
