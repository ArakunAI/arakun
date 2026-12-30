//! The Cloudflare tab: the signed-in account's problems, domains (traffic, DNS,
//! SSL), Tunnels, Workers and Pages, storage and activity (`cf` CLI sign-in,
//! read-only), with ways to hand a problem to the agent picked for new
//! sessions, open the dashboard, connect Cloudflare's MCP server to that agent
//! and share a local server through a Quick Tunnel only some emails can open.

use crate::ui::{Type, Typography as _};
use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, EventEmitter, FocusHandle,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, canvas, div, px, relative,
};

use crate::agent::AgentKind;
use crate::cloudflare::{
    self, Ask, Cert, Day, DnsRecord, Insight, Issue, LoadError, Mcp, Snapshot, Subject, Tunnel,
    Worker, Zone, bytes, count,
};
use crate::connection::{Connection as _, Watch};
use crate::input::{InputEvent, TextInput};
use crate::loadable::Loadable;
use crate::t;
use crate::theme::{self, FontSans as _};
use crate::ui::{self, ButtonKind, icon, icon_button};

/// Opening the tab reloads data older than this; the GraphQL API has a tight budget.
mod overview;

/// Under this width the page keeps less room at its sides.
const NARROW_UNDER: f32 = 760.;
/// The pages never get wider than this.
const PAGE_MAX: f32 = 1320.;

/// How the tab lays itself out at a width.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    /// The page is narrow: less room at its sides.
    narrow: bool,
    /// The page's padding at the sides.
    pad: f32,
    /// The width the page's content gets.
    content: f32,
}

/// The page's padding at the sides, before the Spacing setting scales it.
fn page_pad(narrow: bool) -> f32 {
    if narrow { 16. } else { 28. }
}

fn layout(w: f32) -> Layout {
    let narrow = w < NARROW_UNDER;
    let pad = f32::from(crate::ui::sp(page_pad(narrow)));
    Layout {
        narrow,
        pad,
        content: (w.min(PAGE_MAX) - 2. * pad).max(0.),
    }
}

/// Days of traffic the Overview charts (what `cloudflare` reads).
const DAYS: u64 = 7;
const STALE: u64 = 5 * 60;
/// While Arakun is open the account is read again this often, so the tab is
/// never opened cold; the first time a little after launch.
const WARM: Duration = Duration::from_secs(5 * 60);
const WARM_FIRST: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_secs(3);
/// How long Cloudflare's GraphQL budget takes to come back after running out.
const RATE_LIMIT_RESET: Duration = Duration::from_secs(5 * 60 + 15);

pub enum CloudflareEvent {
    /// Open a dashboard page in a browser tab.
    Open(String),
    /// Start a session of the agent picked for new sessions, in the project
    /// that deploys `ask.workers` when there is one.
    Ask(Ask),
    /// Add Cloudflare's MCP server to the agent (if missing) and sign in to it.
    ConnectMcp(AgentKind, Mcp),
    /// Share `localhost:port` with a Quick Tunnel only `emails` can open.
    Share { port: u16, emails: Vec<String> },
    /// Run `cf auth login` (installing `cf` first when `install`).
    SignIn { install: bool },
    /// Run a command in a terminal (granting the sign-in more read access).
    Run(String),
    /// Something broke since the last look: a desktop notification.
    Notify {
        title: String,
        body: String,
        critical: bool,
    },
    /// Show the project (on this machine) that deploys a Worker.
    OpenProject(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Summary,
    Domains,
    Tunnels,
    Workers,
    /// A Worker's requests as they happen (`wrangler tail`).
    Logs,
    Containers,
    Storage,
    Security,
    Email,
    Activity,
    Tools,
}

impl Page {
    const ALL: [Page; 11] = [
        Page::Summary,
        Page::Domains,
        Page::Tunnels,
        Page::Workers,
        Page::Logs,
        Page::Containers,
        Page::Storage,
        Page::Security,
        Page::Email,
        Page::Activity,
        Page::Tools,
    ];

    /// What the sidebar gets back when the page is picked.
    fn key(self) -> &'static str {
        match self {
            Page::Summary => "summary",
            Page::Domains => "domains",
            Page::Tunnels => "tunnels",
            Page::Workers => "workers",
            Page::Logs => "logs",
            Page::Containers => "containers",
            Page::Storage => "storage",
            Page::Security => "security",
            Page::Email => "email",
            Page::Activity => "activity",
            Page::Tools => "tools",
        }
    }

    fn label(self) -> SharedString {
        match self {
            Page::Summary => t!("cloudflare-view-page-overview"),
            Page::Logs => t!("cloudflare-view-page-logs"),
            Page::Containers => t!("cloudflare-view-page-containers"),
            Page::Security => t!("cloudflare-view-page-security"),
            Page::Email => t!("cloudflare-view-page-email"),
            Page::Domains => t!("cloudflare-view-page-domains"),
            Page::Tunnels => t!("cloudflare-view-page-tunnels"),
            Page::Workers => t!("cloudflare-view-page-workers"),
            Page::Storage => t!("cloudflare-view-page-storage"),
            Page::Activity => t!("cloudflare-view-page-activity"),
            Page::Tools => t!("cloudflare-view-page-tools"),
        }
    }
}

pub struct CloudflareView {
    page: Page,
    /// The account as last read, and what went wrong reading it.
    snap: Loadable<Snapshot, LoadError>,
    /// The quick answers are in; the analytics still on their way.
    analytics_pending: bool,
    /// The projects on this machine; their wrangler configs name D1 databases.
    roots: Vec<PathBuf>,
    /// The agent new sessions start with: it gets Investigate and the MCP server.
    agent: AgentKind,
    /// Zones whose full DNS list is open.
    dns_open: HashSet<String>,
    /// Kinds of issue whose group is open on the Overview.
    groups_open: HashSet<&'static str>,
    /// The fix whose confirmation is showing, the one being applied, and those done (by `Fix::key`).
    fix_confirm: Option<String>,
    fixing: Option<String>,
    fixed: HashSet<String>,
    fix_error: Option<(String, String)>,
    /// Problems already told about (or there before), so only new ones notify.
    alerted: Option<HashSet<String>>,
    /// The Worker being tailed, its newest events first, and what went wrong starting it.
    tail: Option<(String, cloudflare::tail::Tail)>,
    tail_events: std::collections::VecDeque<cloudflare::tail::TailEvent>,
    tail_errors_only: bool,
    tail_error: Option<String>,
    _tail_task: Option<Task<()>>,
    /// Zones whose traffic detail is open, and what was read for each.
    traffic_open: HashSet<String>,
    /// Worker → the project here whose wrangler config deploys it.
    homes: std::collections::HashMap<String, PathBuf>,
    traffic: std::collections::HashMap<String, Result<cloudflare::ZoneTraffic, String>>,
    chart: Entity<ui::AreaChart>,
    /// The width this view got last frame; it decides the layout of this one.
    width: Rc<Cell<f32>>,
    mcp: Mcp,
    /// Until when (unix seconds) to keep asking the agent about the MCP sign-in.
    mcp_watch: u64,
    mcp_task: Option<Task<()>>,
    cloudflared: bool,
    port: Entity<TextInput>,
    emails: Entity<TextInput>,
    share_note: Option<(SharedString, bool)>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _subs: [Subscription; 2],
    /// Whether the tab is on screen in a window in front; the MCP check only
    /// runs then.
    shown: bool,
    _poll: Task<()>,
    /// A reload waiting for Cloudflare's analytics rate limit to reset.
    _retry: Option<Task<()>>,
    _warm: Task<()>,
    /// A `cf` sign-in in a terminal, waited for until `cf` has one.
    sign_in: Option<Watch>,
    _sign_in: Option<Task<()>>,
}

impl EventEmitter<CloudflareEvent> for CloudflareView {}

impl CloudflareView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let port = cx.new(|cx| TextInput::new("3000", cx));
        let emails = cx.new(|cx| TextInput::new("you@example.com, *@team.dev", cx).redacted());
        let on_input = |this: &mut Self,
                        _: Entity<TextInput>,
                        ev: &InputEvent,
                        cx: &mut Context<Self>| match ev {
            InputEvent::Submit => this.share(cx),
            InputEvent::Changed => {
                this.share_note = None;
                cx.notify();
            }
            _ => {}
        };
        let subs = [
            cx.subscribe(&port, on_input),
            cx.subscribe(&emails, on_input),
        ];
        let poll = cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor().timer(POLL).await;
                tick += 1;
                let Ok((agent, shown)) = this.read_with(cx, |this, _| (this.agent, this.shown))
                else {
                    break;
                };
                // It parses `~/.claude.json`, often several MB.
                if !shown {
                    continue;
                }
                let configured = cx
                    .background_spawn(crate::guard::task(async move {
                        cloudflare::mcp_server(agent).is_some()
                    }))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    let watching =
                        this.mcp_watch > crate::model::unix_now() && this.mcp != Mcp::Connected;
                    // Without its CLI the agent isn't asked anything, so the
                    // check is cheap; it notices when one gets installed.
                    if this.mcp == Mcp::NoCli
                        || configured != (this.mcp != Mcp::Missing)
                        || (watching && tick.is_multiple_of(2))
                    {
                        this.check_mcp(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // Signed in before: keep the account warm in the background.
        let warm = crate::poll::poll_every(cx, WARM_FIRST, WARM, |this, cx| {
            if this.snap.data.is_some() {
                this.refresh_if_stale(cx);
            }
        });
        Self {
            page: Page::Summary,
            // What the last load found shows at once; a new one follows.
            snap: Loadable::new(cloudflare::cached()),
            analytics_pending: false,
            roots: Vec::new(),
            agent: AgentKind::Claude,
            dns_open: HashSet::new(),
            groups_open: HashSet::new(),
            fix_confirm: None,
            fixing: None,
            fixed: HashSet::new(),
            fix_error: None,
            alerted: cloudflare::cached().map(|s| alerts(&s).into_iter().map(|a| a.0).collect()),
            tail: None,
            tail_events: Default::default(),
            tail_errors_only: false,
            tail_error: None,
            _tail_task: None,
            traffic_open: HashSet::new(),
            homes: Default::default(),
            traffic: Default::default(),
            chart: cx.new(|_| overview::chart()),
            // Wide until measured, as most windows are.
            width: Rc::new(Cell::new(1200.)),
            mcp: cloudflare::mcp_configured(AgentKind::Claude),
            mcp_watch: 0,
            mcp_task: None,
            cloudflared: crate::agent::which("cloudflared").is_some(),
            port,
            emails,
            share_note: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _subs: subs,
            shown: false,
            _poll: poll,
            _retry: None,
            _warm: warm,
            sign_in: None,
            _sign_in: None,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// The shell says whether this tab is on screen in a window in front.
    pub fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
    }

    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        if self.roots != roots {
            // Which project deploys each Worker, from their wrangler configs.
            self.homes.clear();
            for root in &roots {
                for name in cloudflare::workers_in(root) {
                    self.homes.entry(name).or_insert_with(|| root.clone());
                }
            }
        }
        self.roots = roots;
    }

    /// Follows the agent picked for new sessions, and asks it about the MCP server.
    pub fn set_agent(&mut self, agent: AgentKind, cx: &mut Context<Self>) {
        if self.agent != agent {
            self.agent = agent;
            self.mcp = cloudflare::mcp_configured(agent);
            self.mcp_task = None;
            self.check_mcp(cx);
            cx.notify();
        }
    }

    /// Whether sessions of the agent can use Cloudflare's MCP server.
    pub fn mcp(&self) -> bool {
        self.mcp == Mcp::Connected
    }

    /// Keeps asking the agent for a while, so a sign-in finished in the terminal shows up.
    pub fn watch_mcp(&mut self) {
        self.mcp_watch = crate::model::unix_now() + 180;
    }

    fn check_mcp(&mut self, cx: &mut Context<Self>) {
        if self.mcp_task.is_some() {
            return;
        }
        let agent = self.agent;
        self.mcp_task = Some(cx.spawn(async move |this, cx| {
            let state = cx
                .background_spawn(crate::guard::task_or(
                    async move { cloudflare::mcp_status(agent) },
                    |panicked| cloudflare::Mcp::Failing(panicked.to_string()),
                ))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.mcp_task = None;
                if this.agent == agent && this.mcp != state {
                    this.mcp = state;
                    cx.notify();
                }
            });
        }));
    }

    pub fn refresh_if_stale(&mut self, cx: &mut Context<Self>) {
        let fresh = self
            .snap
            .data
            .as_ref()
            .is_some_and(|s| crate::model::unix_now().saturating_sub(s.fetched) < STALE);
        if !fresh && self.snap.error.is_none() && !self.waiting_for_sign_in() {
            self.refresh(cx);
        }
    }

    fn waiting_for_sign_in(&self) -> bool {
        self.sign_in.as_ref().is_some_and(Watch::waiting)
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.snap.loading() {
            return;
        }
        self.check_mcp(cx);
        let roots = self.roots.clone();
        self.snap.start_streaming(
            cx,
            |this| &mut this.snap,
            // The quick answers arrive first, the analytics with the result.
            move |early| async move {
                cloudflare::load(&roots, &move |s: &Snapshot| {
                    let _ = early.unbounded_send(s.clone());
                })
            },
            |this, mut snap, _| {
                // Keep the last analytics on screen until the new ones are in.
                if let Some(old) = &this.snap.data {
                    keep_analytics(&mut snap, old);
                }
                this.snap.settle(Ok(snap));
                this.analytics_pending = true;
            },
            |this, result, cx| {
                this.analytics_pending = false;
                if let Ok(snap) = &result {
                    if snap.problems.iter().any(|p| rate_limited(p)) {
                        this._retry = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(RATE_LIMIT_RESET).await;
                            let _ = this.update(cx, |this, cx| this.refresh(cx));
                        }));
                    }
                    if this.emails.read(cx).text().trim().is_empty() && !snap.email.is_empty() {
                        let email = snap.email.clone();
                        this.emails.update(cx, |i, cx| i.set_text(email, cx));
                    }
                    this.notify_new(snap, cx);
                }
                this.snap.settle(result);
            },
        );
    }

    /// Tells (on the desktop) what broke since the last look; the first look
    /// only learns what's already there.
    fn notify_new(&mut self, snap: &Snapshot, cx: &mut Context<Self>) {
        let now: Vec<(String, String, String, bool)> = alerts(snap);
        let Some(seen) = &mut self.alerted else {
            self.alerted = Some(now.into_iter().map(|a| a.0).collect());
            return;
        };
        let fresh: Vec<_> = now
            .iter()
            .filter(|a| !seen.contains(&a.0))
            .cloned()
            .collect();
        // What got fixed may break again and should tell again.
        seen.retain(|k| now.iter().any(|a| &a.0 == k));
        seen.extend(fresh.iter().map(|a| a.0.clone()));
        if fresh.len() > 3 {
            let critical = fresh.iter().any(|a| a.3);
            cx.emit(CloudflareEvent::Notify {
                title: t!("cloudflare-view-new-problems", count = fresh.len()).to_string(),
                body: fresh
                    .iter()
                    .take(3)
                    .map(|a| a.1.clone())
                    .collect::<Vec<_>>()
                    .join("\n"),
                critical,
            });
            return;
        }
        for (_, title, body, critical) in fresh {
            cx.emit(CloudflareEvent::Notify {
                title,
                body,
                critical,
            });
        }
    }

    /// A terminal for `cf auth login` (or the install before it) was opened:
    /// asks `cf` until it has a sign-in, then reads the account. When the
    /// wait runs out, the read says why there is still none.
    pub fn signing_in(&mut self, cx: &mut Context<Self>) {
        self.snap.error = None;
        self.sign_in = Some(Watch::new(Instant::now(), crate::connection::WAIT));
        self._sign_in = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(crate::connection::POLL)
                    .await;
                let ready = cx
                    .background_spawn(crate::guard::task_or(
                        async {
                            cloudflare::connection::Cloudflare::default()
                                .check()
                                .is_ready()
                        },
                        |_| false,
                    ))
                    .await;
                let ended = this.update(cx, |this, cx| {
                    let ended = this
                        .sign_in
                        .as_mut()
                        .is_none_or(|w| w.update(ready, Instant::now()));
                    if ended {
                        this.refresh(cx);
                        cx.notify();
                    }
                    ended
                });
                if !matches!(ended, Ok(false)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub fn shared(&mut self, note: String, error: bool, cx: &mut Context<Self>) {
        self.share_note = Some((note.into(), error));
        cx.notify();
    }

    fn share(&mut self, cx: &mut Context<Self>) {
        let port = self
            .port
            .read(cx)
            .text()
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0);
        let emails = cloudflare::share_emails(self.emails.read(cx).text());
        let note = match (port, emails.is_empty()) {
            (None, _) => Some(t!("cloudflare-view-share-no-port")),
            (_, true) => Some(t!("cloudflare-view-share-no-email")),
            _ => None,
        };
        if let Some(n) = note {
            self.share_note = Some((n, true));
            cx.notify();
            return;
        }
        if let Some(port) = port {
            cx.emit(CloudflareEvent::Share { port, emails });
        }
    }

    fn open(&self, path: &str, cx: &mut Context<Self>) {
        if let Some(s) = &self.snap.data {
            cx.emit(CloudflareEvent::Open(s.dash(path)));
        }
    }

    fn ask(&self, subject: &Subject, cx: &mut Context<Self>) {
        if let Some(a) = self
            .snap
            .data
            .as_ref()
            .and_then(|s| s.ask(subject, self.mcp(), crate::model::unix_now()))
        {
            cx.emit(CloudflareEvent::Ask(a));
        }
    }

    /// Hands `subject` to a new session of the agent.
    fn ask_button(
        &self,
        id: String,
        label: impl Into<SharedString>,
        subject: Subject,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tip = t!(
            "cloudflare-view-ask-tip",
            article = agent_article(self.agent),
            agent = agent_long_name(self.agent)
        );
        ui::button_with(
            SharedString::from(id),
            Some("sparkles"),
            label,
            ButtonKind::Outline,
            true,
        )
        .tooltip(ui::tip_text(tip))
        .on_click(cx.listener(move |this, _, _, cx| this.ask(&subject, cx)))
    }

    /// `what` names the resource for screen readers: every row has this
    /// button, and the row's text never reaches them.
    fn open_button(
        &self,
        id: String,
        path: String,
        what: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        icon_button(
            SharedString::from(id),
            "link-square02",
            13.,
            t!("cloudflare-view-open"),
        )
        .aria_label(t!("cloudflare-view-open-named", what = what))
        .on_click(cx.listener(move |this, _, _, cx| this.open(&path, cx)))
    }

    fn layout(&self) -> Layout {
        layout(self.width.get())
    }

    fn render_body(&self, s: &Snapshot, cx: &mut Context<Self>) -> AnyElement {
        match self.page {
            Page::Summary => self.render_overview(s, cx).into_any_element(),
            Page::Containers => self.render_containers(s, cx).into_any_element(),
            Page::Logs => self.render_logs(s, cx).into_any_element(),
            Page::Security => self.render_security(s, cx).into_any_element(),
            Page::Email => self.render_email(s, cx).into_any_element(),
            Page::Domains => self.render_domains(s, cx).into_any_element(),
            Page::Tunnels => self.render_tunnels(s, cx).into_any_element(),
            Page::Workers => self.render_workers(s, cx).into_any_element(),
            Page::Storage => self.render_storage(s, cx).into_any_element(),
            Page::Activity => self.render_activity(s, cx).into_any_element(),
            Page::Tools => self.render_tools(s, cx).into_any_element(),
        }
    }

    /// `code`: the detail is an error message, set in monospace.
    fn render_issue(&self, i: usize, issue: &Issue, code: bool, cx: &mut Context<Self>) -> Div {
        let color: Hsla = match (issue.high, issue.bots) {
            (true, _) => theme::danger().into(),
            (_, true) => theme::text_subtle(),
            _ => theme::warn().into(),
        };
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .pl(crate::ui::sp(8.))
            .pr(crate::ui::sp(8.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .bg(theme::fill_raised())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded_full()
                    .bg(color.opacity(0.15))
                    .child(div().size(px(8.)).rounded_full().bg(color)),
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
                            .ty(Type::Body)
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(issue.title.clone()),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .truncate()
                            .when(code, |d| d.font_family(theme::FONT_MONO).ty(Type::Caption))
                            .child(issue.detail.clone()),
                    ),
            )
            .child(self.ask_button(
                format!("cf-issue-ask-{i}"),
                t!("cloudflare-view-investigate"),
                issue.subject.clone(),
                cx,
            ))
            .when_some(subject_path(&issue.subject), |d, path| {
                d.child(self.open_button(format!("cf-issue-open-{i}"), path, &issue.title, cx))
            })
    }

    fn render_mcp(&self, cx: &mut Context<Self>) -> Div {
        let connected = self.mcp == Mcp::Connected;
        let name = agent_name(self.agent);
        let body = if connected {
            t!("cloudflare-view-mcp-connected-body", name = name)
        } else {
            t!("cloudflare-view-mcp-body", name = name)
        };
        card(match self.agent {
            AgentKind::WorkersAi => t!("cloudflare-view-mcp-title"),
            a => t!("cloudflare-view-mcp-title-for", agent = agent_long_name(a)),
        })
        .child(
            div()
                .ty(Type::Caption)
                .line_height(px(18.))
                .text_color(theme::text_muted())
                .child(body),
        )
        .child(div().flex().items_center().gap(crate::ui::sp(8.)).map(|d| {
            if connected {
                return d
                    .child(icon("checkmark-circle02", 14.).text_color(good()))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_muted())
                            .child(t!("cloudflare-view-mcp-connected", name = name)),
                    );
            }
            let how = if self.agent == AgentKind::Claude {
                t!("cloudflare-view-mcp-how-claude")
            } else {
                t!("cloudflare-view-mcp-how-terminal")
            };
            let (label, hint): (SharedString, SharedString) = match &self.mcp {
                Mcp::Missing => (t!("cloudflare-view-mcp-connect", name = name), how),
                Mcp::NeedsAuth => (
                    t!("cloudflare-view-mcp-sign-in"),
                    t!(
                        "cloudflare-view-mcp-needs-approval",
                        name = name,
                        how = how.as_ref()
                    ),
                ),
                Mcp::Failing(why) => (
                    t!("cloudflare-view-mcp-sign-in-again"),
                    t!("cloudflare-view-mcp-failing", name = name, why = why),
                ),
                Mcp::NoCli => (
                    t!("cloudflare-view-mcp-connect", name = name),
                    t!("cloudflare-view-mcp-no-cli", name = name),
                ),
                _ => (
                    t!("cloudflare-view-mcp-sign-in"),
                    t!("cloudflare-view-mcp-checking", name = name),
                ),
            };
            let installed = self.mcp != Mcp::NoCli;
            let (agent, state) = (self.agent, self.mcp.clone());
            d.child(
                outline(ui::button(
                    "cf-mcp-connect",
                    label,
                    ButtonKind::Primary,
                    installed,
                ))
                .when(installed, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        this.watch_mcp();
                        cx.emit(CloudflareEvent::ConnectMcp(agent, state.clone()))
                    }))
                }),
            )
            .child(
                div()
                    .min_w_0()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(hint),
            )
        }))
    }

    fn render_share(&self, cx: &mut Context<Self>) -> Div {
        let field = |label: SharedString, input: Entity<TextInput>, w: Option<f32>| {
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(4.))
                .when(w.is_none(), |d| d.flex_1().min_w_0())
                .when_some(w, |d, w| d.w(px(w)))
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(ui::BUTTON_H))
                        .px(crate::ui::sp(8.))
                        .rounded(crate::ui::rad(ui::RADIUS))
                        .border_1()
                        .border_color(theme::border_strong())
                        .ty(Type::Body)
                        .child(input),
                )
        };
        card(t!("cloudflare-view-share-title"))
            .child(
                div()
                    .ty(Type::Caption)
                    .line_height(px(18.))
                    .text_color(theme::text_muted())
                    .child(t!("cloudflare-view-share-body")),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(crate::ui::sp(8.))
                    .child(field(
                        t!("cloudflare-view-share-port"),
                        self.port.clone(),
                        Some(72.),
                    ))
                    .child(field(
                        t!("cloudflare-view-share-who"),
                        self.emails.clone(),
                        None,
                    ))
                    .child(
                        outline(ui::button(
                            "cf-share",
                            t!("cloudflare-view-share"),
                            ButtonKind::Primary,
                            self.cloudflared,
                        ))
                        .when(self.cloudflared, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.share(cx)))
                        }),
                    ),
            )
            .when(!self.cloudflared, |d| {
                d.child(note(t!("cloudflare-view-share-no-cloudflared"), true))
            })
            .when_some(self.share_note.clone(), |d, (n, error)| {
                d.child(note(n, error))
            })
    }

    fn render_domains(&self, s: &Snapshot, cx: &mut Context<Self>) -> Div {
        let mut list = section(
            t!("cloudflare-view-page-domains"),
            Some(s.zones.len().to_string()),
            None,
        );
        if s.zones.is_empty() {
            list = list.child(quiet(t!("cloudflare-view-no-domains")));
        }
        for z in &s.zones {
            list = list.child(self.render_zone(s, z, cx));
            if self.traffic_open.contains(&z.id) {
                list = list.child(self.render_traffic(z, cx));
            }
        }
        list
    }

    fn render_zone(&self, s: &Snapshot, z: &Zone, cx: &mut Context<Self>) -> Div {
        let name = z.name.clone();
        let classes = z.classes();
        let served = z.served();
        let worst = z.server_statuses().first().copied();
        let workers: Vec<String> = s.workers_on(z).iter().map(|w| w.name.clone()).collect();
        let header = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.clone()),
            )
            .child(ui::tag(z.plan.clone(), theme::text_subtle()))
            // The zone's plan and status stay as Cloudflare names them.
            .when(z.status != "active", |d| {
                d.child(ui::tag(z.status.clone(), theme::warn()))
            })
            .when(z.settings.read, |d| {
                d.child(ui::tag(
                    t!("cloudflare-view-zone-ssl", mode = z.settings.ssl_label()),
                    if z.settings.weak_ssl() {
                        theme::warn().into()
                    } else {
                        theme::text_subtle()
                    },
                ))
            })
            .when(z.settings.dev_mode, |d| {
                d.child(ui::tag(t!("cloudflare-view-zone-dev-mode"), theme::warn()))
            })
            .children(
                z.certs
                    .iter()
                    .filter(|c| c.expires > 0)
                    .map(|c| c.days_left(crate::model::unix_now()))
                    .min()
                    .map(|days| {
                        ui::tag(
                            t!("cloudflare-view-zone-cert", days = days),
                            if days < 14 {
                                theme::danger().into()
                            } else if days < 30 {
                                theme::warn().into()
                            } else {
                                theme::text_subtle()
                            },
                        )
                    }),
            )
            .when(z.email_enabled == Some(true), |d| {
                d.child(ui::tag(
                    t!("cloudflare-view-zone-email", count = z.email_rules.len()),
                    theme::text_subtle(),
                ))
            })
            .when(z.live_server_errors() > 0, |d| {
                d.child(ui::tag(
                    format!("{} × 5xx", count(z.live_server_errors())),
                    theme::danger(),
                ))
            })
            .child(div().flex_1())
            .when(z.live_server_errors() > 0, |d| {
                d.child(self.ask_button(
                    format!("cf-zone-ask-{name}"),
                    t!("cloudflare-view-investigate-5xx"),
                    Subject::Zone(name.clone()),
                    cx,
                ))
            })
            .child({
                let id = z.id.clone();
                let open = self.traffic_open.contains(&z.id);
                ui::button_with(
                    SharedString::from(format!("cf-traffic-{name}")),
                    Some("chart-breakout-square"),
                    if open {
                        t!("cloudflare-view-hide-traffic")
                    } else {
                        t!("cloudflare-view-traffic")
                    },
                    ButtonKind::Outline,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_traffic(id.clone(), cx)))
            })
            .child({
                let security = format!("{name}/security/events");
                ui::button_with(
                    SharedString::from(format!("cf-sec-{name}")),
                    Some("shield-alert"),
                    t!("cloudflare-view-security-events"),
                    ButtonKind::Outline,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open(&security, cx)))
            })
            .child(self.open_button(format!("cf-zone-{name}"), name.clone(), &name, cx));
        let week = div()
            .flex()
            .items_end()
            .gap(crate::ui::sp(24.))
            .child(spark(&z.days))
            .child(stat(t!("cloudflare-view-requests-7d"), count(z.requests())))
            .child(stat(
                t!("cloudflare-view-visitors"),
                count(z.visitors_per_day()),
            ))
            .child(stat(
                t!("cloudflare-view-from-cache"),
                format!("{}%", z.cache_pct()),
            ))
            .child(stat(t!("cloudflare-view-threats"), count(z.threats())))
            .child(stat(t!("cloudflare-view-data"), bytes(z.bytes())));
        let day = (served > 0).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(12.))
                        .child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(t!("cloudflare-view-responses-24h", count = count(served))),
                        )
                        .child(div().flex_1())
                        .children((0..5).filter(|&i| classes[i] > 0).map(|i| {
                            div()
                                .flex()
                                .items_center()
                                .gap(crate::ui::sp(6.))
                                .ty(Type::Caption)
                                .child(div().size(px(6.)).rounded_full().bg(class_color(i)))
                                .child(
                                    div()
                                        .text_color(theme::text_muted())
                                        .child(format!("{}xx", i + 1)),
                                )
                                .child(
                                    div()
                                        .text_color(theme::text_subtle())
                                        .child(pct(classes[i], served)),
                                )
                        })),
                )
                .child(share_bar(&classes, served))
        });
        let failing = (!z.failing.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(4.))
                .pt(crate::ui::sp(2.))
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(t!("cloudflare-view-most-5xx")),
                )
                .children(z.failing.iter().map(|f| {
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .h(px(20.))
                        .child(ui::tag(f.status.to_string(), status_color(f.status)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(theme::FONT_MONO)
                                .ty(Type::Caption)
                                .text_color(theme::text_muted())
                                .truncate()
                                .child(format!("{}{}", f.host, f.path)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(format!("{}×", count(f.count))),
                        )
                }))
        });
        let network = self.render_zone_network(s, z, cx);
        let mut meta = Vec::new();
        if let Some((code, _)) = worst {
            meta.push(
                t!(
                    "cloudflare-view-zone-mostly",
                    code = code,
                    meaning = cloudflare::status_meaning(code).to_string()
                )
                .to_string(),
            );
        }
        if !workers.is_empty() {
            meta.push(t!("cloudflare-view-zone-workers", workers = workers.join(", ")).to_string());
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(12.))
            .p(crate::ui::sp(16.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .bg(theme::fill_raised())
            .child(header)
            .child(week)
            .children(day)
            .children(failing)
            .when(!meta.is_empty(), |d| d.child(meta_line(meta.join(" · "))))
            .child(network)
    }

    /// The zone's SSL settings, renewal and DNS records; the records that need a
    /// look always show, the rest behind a toggle.
    fn render_zone_network(&self, s: &Snapshot, z: &Zone, cx: &mut Context<Self>) -> Div {
        let st = &z.settings;
        let mut facts = Vec::new();
        if st.read {
            facts.push(
                if st.always_https {
                    t!("cloudflare-view-always-https-on")
                } else {
                    t!("cloudflare-view-always-https-off")
                }
                .to_string(),
            );
            if !st.min_tls.is_empty() {
                facts.push(t!("cloudflare-view-min-tls", version = &st.min_tls).to_string());
            }
        }
        if let Some(r) = s.registrations.iter().find(|r| r.name == z.name) {
            let date = cloudflare::date(r.expires);
            facts.push(
                if r.auto_renew {
                    t!("cloudflare-view-renews", date = &date)
                } else {
                    t!("cloudflare-view-expires-no-renew", date = &date)
                }
                .to_string(),
            );
        }
        let flagged = |r: &DnsRecord| record_note(s, r).is_some_and(|(_, bad)| bad);
        let open = self.dns_open.contains(&z.name);
        let shown: Vec<&DnsRecord> = z.dns.iter().filter(|r| open || flagged(r)).collect();
        let name = z.name.clone();
        let toggle = (!z.dns.is_empty()).then(|| {
            let label = if open {
                t!("cloudflare-view-hide-records")
            } else {
                t!("cloudflare-view-dns-records", count = z.dns.len())
            };
            ui::button_with(
                SharedString::from(format!("cf-dns-{name}")),
                Some(if open { "arrow-up01" } else { "arrow-down01" }),
                label,
                ButtonKind::Ghost,
                true,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.dns_open.remove(&name) {
                    this.dns_open.insert(name.clone());
                }
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(4.))
            .pt(crate::ui::sp(4.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(meta_line(if facts.is_empty() {
                                t!("cloudflare-view-settings-unavailable").to_string()
                            } else {
                                facts.join(" · ")
                            })),
                    )
                    .when(!z.dns.is_empty(), |d| {
                        d.child(self.ask_button(
                            format!("cf-dns-ask-{}", z.name),
                            t!("cloudflare-view-check-dns"),
                            Subject::Dns(z.name.clone()),
                            cx,
                        ))
                    })
                    .children(toggle),
            )
            .children(shown.into_iter().map(|r| dns_row(s, r)))
    }

    fn render_tunnels(&self, s: &Snapshot, cx: &mut Context<Self>) -> Div {
        let now = crate::model::unix_now();
        let latest = s.latest_cloudflared();
        let local = &s.cloudflared;
        let here = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(12.))
            .py(crate::ui::sp(8.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .bg(theme::fill_raised())
            .child(icon("computer", 14.).text_color(theme::text_subtle()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(2.))
                    .child(div().ty(Type::Body).child(if local.installed.is_empty() {
                        t!("cloudflare-view-cloudflared-missing")
                    } else {
                        t!(
                            "cloudflare-view-cloudflared-here",
                            version = &local.installed
                        )
                    }))
                    .child(meta_line(if latest.is_empty() {
                        t!("cloudflare-view-latest-unknown").to_string()
                    } else {
                        t!("cloudflare-view-latest", version = &latest).to_string()
                    })),
            )
            .map(|d| {
                if cloudflare::outdated(&local.installed, &latest) {
                    d.child(ui::tag(t!("cloudflare-view-outdated"), theme::warn()))
                        .child(self.ask_button(
                            "cf-cfd-update".into(),
                            t!("cloudflare-view-update"),
                            Subject::Cloudflared,
                            cx,
                        ))
                } else if local.installed.is_empty() {
                    d
                } else {
                    d.child(ui::tag(t!("cloudflare-view-up-to-date"), good()))
                }
            });
        if !s.tunnels_read {
            return div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(16.))
                .child(here)
                .child(quiet(t!("cloudflare-view-tunnels-denied")));
        }
        let (live, idle): (Vec<&Tunnel>, Vec<&Tunnel>) = s
            .tunnels
            .iter()
            .partition(|t| t.up() || !t.hostnames.is_empty());
        let open = ui::button_with(
            SharedString::from("cf-tunnels-open"),
            Some("link-square02"),
            t!("cloudflare-view-open-dashboard"),
            ButtonKind::Outline,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.open("tunnels", cx)));
        let mut list = section(
            t!("cloudflare-view-page-tunnels"),
            Some(
                t!(
                    "cloudflare-view-tunnels-count",
                    count = s.tunnels.len(),
                    up = s.tunnels.iter().filter(|t| t.up()).count()
                )
                .to_string(),
            ),
            Some(open.into_any_element()),
        );
        if live.is_empty() {
            list = list.child(quiet(t!("cloudflare-view-no-tunnels")));
        }
        for t in live {
            list = list.child(self.render_tunnel(t, &latest, now, cx));
        }
        let mut unused = section(
            t!("cloudflare-view-unused"),
            Some(idle.len().to_string()),
            None,
        );
        for t in &idle {
            let last = if t.inactive_at > 0 {
                t!(
                    "cloudflare-view-last-connected",
                    ago = cloudflare::ago(t.inactive_at, now)
                )
            } else {
                t!("cloudflare-view-never-connected")
            };
            unused = unused.child(line_item(
                "circle-dashed",
                t.name.clone(),
                t!("cloudflare-view-tunnel-unrouted", status = &t.status).to_string(),
                last.to_string(),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(24.))
            .child(here)
            .child(list)
            .when(!idle.is_empty(), |d| {
                d.child(unused.child(meta_line(t!("cloudflare-view-unused-note").to_string())))
            })
    }

    fn render_tunnel(&self, t: &Tunnel, latest: &str, now: u64, cx: &mut Context<Self>) -> Div {
        let color: Hsla = match t.status.as_str() {
            "healthy" => good(),
            "degraded" => theme::warn().into(),
            "down" => theme::danger().into(),
            _ => theme::text_subtle(),
        };
        let name = t.name.clone();
        let header = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .child(div().size(px(8.)).rounded_full().bg(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(name.clone()),
            )
            // The Tunnel's status stays as Cloudflare names it.
            .child(ui::tag(t.status.clone(), color))
            .child(ui::tag(
                if t.remote {
                    t!("cloudflare-view-tunnel-remote-config")
                } else {
                    t!("cloudflare-view-tunnel-local-config")
                },
                theme::text_subtle(),
            ))
            .child(self.ask_button(
                format!("cf-tun-ask-{name}"),
                t!("cloudflare-view-investigate"),
                Subject::Tunnel(name.clone()),
                cx,
            ))
            .child(self.open_button(format!("cf-tun-open-{name}"), "tunnels".into(), &name, cx));
        let hosts = if t.hostnames.is_empty() {
            t!("cloudflare-view-tunnel-no-record").to_string()
        } else {
            t.hostnames.join(", ")
        };
        row()
            .gap(crate::ui::sp(8.))
            .child(header)
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .ty(Type::Caption)
                    .text_color(theme::text_muted())
                    .truncate()
                    .child(hosts),
            )
            .when(t.connectors.is_empty(), |d| {
                d.child(meta_line(if t.inactive_at > 0 {
                    t!(
                        "cloudflare-view-tunnel-connector-left",
                        ago = cloudflare::ago(t.inactive_at, now)
                    )
                    .to_string()
                } else {
                    t!("cloudflare-view-tunnel-never-run").to_string()
                }))
            })
            .children(t.connectors.iter().map(|c| {
                let old = cloudflare::outdated(&c.version, latest);
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .h(px(20.))
                    .ty(Type::Caption)
                    .child(icon("computer", 12.).text_color(theme::text_subtle()))
                    .child(ui::tag(
                        c.version.clone(),
                        if old {
                            theme::warn().into()
                        } else {
                            theme::text_subtle()
                        },
                    ))
                    .when(old, |d| {
                        d.child(
                            div()
                                .text_color(theme::warn())
                                .child(t!("cloudflare-view-update-to", version = latest)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme::text_muted())
                            .child(format!(
                                "{} · {}",
                                crate::redact::value(&c.origin_ip),
                                c.colos.join(", ")
                            )),
                    )
                    .child(div().flex_none().text_color(theme::text_subtle()).child(t!(
                                "cloudflare-view-connector-up",
                                time = cloudflare::ago(c.opened, now)
                                    .trim_end_matches(" ago")
                                    .to_string()
                            )))
            }))
    }

    fn render_workers(&self, s: &Snapshot, cx: &mut Context<Self>) -> Div {
        let now = crate::model::unix_now();
        let requests: u64 = s.workers.iter().map(|w| w.requests).sum();
        let busy = s.workers.iter().filter(|w| w.requests > 0).count();
        let mut list = section(
            t!("cloudflare-view-workers"),
            Some(
                t!(
                    "cloudflare-view-workers-count",
                    count = s.workers.len(),
                    active = busy,
                    requests = count(requests)
                )
                .to_string(),
            ),
            None,
        );
        if s.workers.is_empty() {
            list = list.child(quiet(t!("cloudflare-view-no-workers")));
        }
        for w in &s.workers {
            list = list.child(self.render_worker(w, now, cx));
        }
        let mut pages = section(
            t!("cloudflare-view-pages"),
            Some(s.pages.len().to_string()),
            None,
        );
        if s.pages.is_empty() {
            pages = pages.child(quiet(t!("cloudflare-view-no-pages")));
        }
        for p in &s.pages {
            let name = p.name.clone();
            let color: Hsla = match p.status.as_str() {
                "success" => good(),
                "failure" => theme::danger().into(),
                "canceled" | "skipped" => theme::text_subtle(),
                _ => theme::accent(),
            };
            let mut meta = Vec::new();
            if p.deployed > 0 {
                meta.push(deployed(cloudflare::ago(p.deployed, now), &p.branch));
            }
            if !p.repo.is_empty() {
                meta.push(format!("{} {}", p.source, p.repo));
            }
            if !p.domains.is_empty() {
                meta.push(p.domains.join(", "));
            }
            pages = pages.child(
                row()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(name.clone()),
                            )
                            // The deploy's stage and status stay as Cloudflare names them.
                            .when(!p.status.is_empty(), |d| {
                                d.child(ui::tag(
                                    if p.stage.is_empty() {
                                        p.status.clone()
                                    } else {
                                        format!("{} · {}", p.stage, p.status)
                                    },
                                    color,
                                ))
                            })
                            .when(p.failed(), |d| {
                                d.child(self.ask_button(
                                    format!("cf-pages-ask-{name}"),
                                    t!("cloudflare-view-investigate"),
                                    Subject::Pages(name.clone()),
                                    cx,
                                ))
                            })
                            .child(self.open_button(
                                format!("cf-pages-open-{name}"),
                                format!("pages/view/{name}"),
                                &name,
                                cx,
                            )),
                    )
                    .child(meta_line(meta.join(" · "))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(24.))
            .child(list)
            .child(pages)
    }

    fn render_worker(&self, w: &Worker, now: u64, cx: &mut Context<Self>) -> Div {
        let name = w.name.clone();
        let mut meta = vec![if w.deployed > 0 {
            deployed(cloudflare::ago(w.deployed, now), &w.deployed_from)
        } else {
            t!("cloudflare-view-never-deployed").to_string()
        }];
        if !w.author.is_empty() {
            let who = crate::redact::value(w.author.split('@').next().unwrap_or(&w.author));
            meta.push(t!("cloudflare-view-worker-by", who = who).to_string());
        }
        if !w.domains.is_empty() {
            meta.push(w.domains.join(", "));
        }
        if !w.crons.is_empty() {
            meta.push(t!("cloudflare-view-worker-cron", crons = w.crons.join(", ")).to_string());
        }
        let sample = w.samples.first().map(|e| {
            let first = e
                .message
                .lines()
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            (
                first,
                format!("{} · {}", cloudflare::ago(e.when, now), e.trigger),
            )
        });
        let header = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ty(Type::Body)
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(name.clone()),
            )
            .when(w.errors > 0, |d| {
                let color: Hsla = if w.bot_noise() {
                    theme::warn().into()
                } else {
                    theme::danger().into()
                };
                d.child(ui::tag(
                    t!(
                        "cloudflare-view-worker-errors",
                        n = w.errors,
                        count = count(w.errors)
                    ),
                    color,
                ))
            })
            .when(w.bot_noise(), |d| {
                d.child(ui::tag(
                    t!("cloudflare-view-from-bots"),
                    theme::text_subtle(),
                ))
            })
            .when(w.requests == 0, |d| {
                d.child(ui::tag(t!("cloudflare-view-idle"), theme::text_subtle()))
            })
            .child(self.ask_button(
                format!("cf-inv-{name}"),
                if w.errors > 0 {
                    t!("cloudflare-view-investigate")
                } else {
                    t!("cloudflare-view-health-check")
                },
                Subject::Worker(name.clone()),
                cx,
            ))
            .children(self.homes.get(&name).cloned().map(|root| {
                let label = root.file_name().map_or_else(
                    || root.display().to_string(),
                    |n| n.to_string_lossy().to_string(),
                );
                ui::button_with(
                    SharedString::from(format!("cf-home-{name}")),
                    Some("folder01"),
                    label,
                    ButtonKind::Ghost,
                    true,
                )
                .tooltip(ui::tip_text(t!("cloudflare-view-worker-project")))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(CloudflareEvent::OpenProject(root.clone()))
                }))
            }))
            .child({
                let worker = name.clone();
                ui::button_with(
                    SharedString::from(format!("cf-tail-{name}")),
                    Some("activity01"),
                    t!("cloudflare-view-page-logs"),
                    ButtonKind::Outline,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = Page::Logs;
                    this.start_tail(worker.clone(), cx);
                }))
            })
            .child(self.open_button(
                format!("cf-open-{name}"),
                format!("workers/services/view/{name}/production"),
                &name,
                cx,
            ));
        let stats = (w.requests > 0).then(|| {
            div()
                .flex()
                .gap(crate::ui::sp(24.))
                .child(stat(t!("cloudflare-view-requests-24h"), count(w.requests)))
                .child(stat(
                    t!("cloudflare-view-error-rate"),
                    pct(w.errors, w.requests),
                ))
                .child(stat(
                    t!("cloudflare-view-cpu-median"),
                    cloudflare::ms(w.cpu_p50),
                ))
                .child(stat(
                    t!("cloudflare-view-cpu-p99"),
                    cloudflare::ms(w.cpu_p99),
                ))
                .when(w.subrequests > 0, |d| {
                    d.child(stat(
                        t!("cloudflare-view-subrequests"),
                        count(w.subrequests),
                    ))
                })
        });
        row()
            .gap(crate::ui::sp(8.))
            .child(header)
            .children(stats)
            .child(meta_line(meta.join(" · ")))
            .when(!w.bindings.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(crate::ui::sp(4.))
                        .children(w.bindings.iter().map(|b| chip(&b.kind, &b.target))),
                )
            })
            .when_some(sample, |d, (msg, when)| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(crate::ui::sp(2.))
                        .px(crate::ui::sp(8.))
                        .py(crate::ui::sp(6.))
                        .rounded(crate::ui::rad(4.))
                        .bg(theme::fill_hover())
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .ty(Type::Caption)
                                .text_color(theme::text_muted())
                                .truncate()
                                .child(msg),
                        )
                        .child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .truncate()
                                .child(when),
                        ),
                )
            })
    }

    fn render_storage(&self, s: &Snapshot, cx: &mut Context<Self>) -> Div {
        let now = crate::model::unix_now();
        let monthly = s.r2_monthly();
        let objects: u64 = s.buckets.iter().map(|b| b.objects).sum();
        let queries: u64 = s.databases.iter().map(|d| d.reads + d.writes).sum();
        let logged: u64 = s.gateways.iter().map(|g| g.logged).sum();
        let metrics = div()
            .flex()
            .gap(crate::ui::sp(8.))
            .child(metric(
                t!("cloudflare-view-r2-stored"),
                known(s.usage, bytes(s.r2_bytes())),
                None,
                if !s.usage {
                    t!("cloudflare-view-analytics-unavailable")
                } else if monthly >= 0.5 {
                    t!("cloudflare-view-r2-monthly", cost = format!("{monthly:.0}"))
                } else {
                    t!("cloudflare-view-r2-free")
                },
            ))
            .child(metric(
                t!("cloudflare-view-r2-objects"),
                known(s.usage, count(objects)),
                None,
                t!("cloudflare-view-in-buckets", count = s.buckets.len()),
            ))
            .child(metric(
                t!("cloudflare-view-d1-queries"),
                known(s.usage, count(queries)),
                None,
                t!("cloudflare-view-databases", count = s.databases.len()),
            ))
            .child(metric(
                t!("cloudflare-view-gateway-requests"),
                count(logged),
                None,
                t!(
                    "cloudflare-view-logged-by-gateways",
                    count = s.gateways.len()
                ),
            ));

        let largest = s.buckets.first().map_or(1, |b| b.size.max(1));
        let mut r2 = section(
            t!("cloudflare-view-r2-buckets"),
            Some(s.buckets.len().to_string()),
            None,
        );
        if s.buckets.is_empty() {
            r2 = r2.child(quiet(t!("cloudflare-view-no-r2")));
        }
        for b in &s.buckets {
            let path = format!("r2/default/buckets/{}", b.name);
            let users = s.bucket_users(&b.name);
            let mut meta = vec![
                t!(
                    "cloudflare-view-objects",
                    n = b.objects,
                    count = count(b.objects)
                )
                .to_string(),
            ];
            if b.reads + b.writes > 0 {
                meta.push(
                    t!(
                        "cloudflare-view-reads-writes",
                        reads = count(b.reads),
                        writes = count(b.writes)
                    )
                    .to_string(),
                );
            }
            meta.push(
                if users.is_empty() {
                    t!(
                        "cloudflare-view-created",
                        ago = cloudflare::ago(b.created, now)
                    )
                } else {
                    t!("cloudflare-view-used-by", names = users.join(", "))
                }
                .to_string(),
            );
            r2 = r2.child(
                row()
                    .id(SharedString::from(format!("cf-r2-{}", b.name)))
                    .cursor_pointer()
                    .hover(|st| st.bg(theme::fill_hover()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(&path, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(icon("archive02", 14.).text_color(theme::text_subtle()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(b.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .ty(Type::Label)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(bytes(b.size)),
                            ),
                    )
                    .child(meter(b.size as f32 / largest as f32, theme::accent()))
                    .child(meta_line(meta.join(" · "))),
            );
        }

        let mut d1 = section(
            t!("cloudflare-view-d1-databases"),
            Some(s.databases.len().to_string()),
            None,
        );
        if s.databases.is_empty() {
            d1 = d1.child(quiet(t!("cloudflare-view-no-d1")));
        }
        for db in &s.databases {
            let path = format!("workers/d1/databases/{}", db.id);
            d1 = d1.child(
                row()
                    .id(SharedString::from(format!("cf-d1-{}", db.id)))
                    .cursor_pointer()
                    .hover(|st| st.bg(theme::fill_hover()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open(&path, cx)))
                    .gap(crate::ui::sp(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(
                                icon("left-to-right-list-bullet", 14.)
                                    .text_color(theme::text_subtle()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(db.name.clone()),
                            )
                            .when(!db.used_by.is_empty(), |d| {
                                d.child(meta_line(
                                    t!("cloudflare-view-used-by", names = db.used_by.join(", "))
                                        .to_string(),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(crate::ui::sp(24.))
                            .pl(crate::ui::sp(24.))
                            .child(stat(t!("cloudflare-view-reads-7d"), count(db.reads)))
                            .child(stat(t!("cloudflare-view-writes-7d"), count(db.writes)))
                            .child(stat(t!("cloudflare-view-rows-read"), count(db.rows_read)))
                            .child(stat(
                                t!("cloudflare-view-rows-written"),
                                count(db.rows_written),
                            ))
                            .when(db.size > 0, |d| {
                                d.child(stat(t!("cloudflare-view-size"), bytes(db.size)))
                            })
                            .when(db.tables > 0, |d| {
                                d.child(stat(t!("cloudflare-view-tables"), count(db.tables)))
                            }),
                    ),
            );
        }

        let mut queues = section(
            t!("cloudflare-view-queues"),
            Some(s.queues.len().to_string()),
            None,
        );
        if s.queues.is_empty() {
            queues = queues.child(quiet(t!("cloudflare-view-no-queues")));
        }
        for q in &s.queues {
            let flow = format!(
                "{} → {}",
                list_or(&q.producers, t!("cloudflare-view-no-producer")),
                list_or(&q.consumers, t!("cloudflare-view-no-consumer"))
            );
            let when = if q.paused {
                t!("cloudflare-view-paused").to_string()
            } else {
                t!(
                    "cloudflare-view-created",
                    ago = cloudflare::ago(q.created, now)
                )
                .to_string()
            };
            queues = queues.child(
                line_item("inbox", q.name.clone(), flow, when)
                    .when(q.paused, |d| d.text_color(theme::warn())),
            );
        }

        let mut flows = section(
            t!("cloudflare-view-workflows"),
            Some(s.flows.len().to_string()),
            None,
        );
        if s.flows.is_empty() {
            flows = flows.child(quiet(t!("cloudflare-view-no-workflows")));
        }
        for f in &s.flows {
            let name = f.name.clone();
            flows = flows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .px(crate::ui::sp(12.))
                    .py(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(8.))
                    .bg(theme::fill_raised())
                    .child(icon("git-branch", 14.).text_color(theme::text_subtle()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(crate::ui::sp(2.))
                            .child(div().ty(Type::Body).truncate().child(name.clone()))
                            .child(meta_line(
                                if f.triggered > 0 {
                                    t!(
                                        "cloudflare-view-workflow-last-run",
                                        worker = &f.script,
                                        ago = cloudflare::ago(f.triggered, now)
                                    )
                                } else {
                                    t!("cloudflare-view-workflow-worker", worker = &f.script)
                                }
                                .to_string(),
                            )),
                    )
                    .when(f.running > 0, |d| {
                        d.child(ui::tag(
                            t!(
                                "cloudflare-view-runs-running",
                                n = f.running,
                                count = count(f.running)
                            ),
                            theme::accent(),
                        ))
                    })
                    .when(f.queued > 0, |d| {
                        d.child(ui::tag(
                            t!(
                                "cloudflare-view-runs-queued",
                                n = f.queued,
                                count = count(f.queued)
                            ),
                            theme::text_subtle(),
                        ))
                    })
                    .when(f.errored > 0, |d| {
                        d.child(ui::tag(
                            t!(
                                "cloudflare-view-runs-errored",
                                n = f.errored,
                                count = count(f.errored)
                            ),
                            theme::danger(),
                        ))
                    })
                    .when(f.complete > 0, |d| {
                        d.child(ui::tag(
                            t!(
                                "cloudflare-view-runs-complete",
                                n = f.complete,
                                count = count(f.complete)
                            ),
                            good(),
                        ))
                    })
                    .when(f.errored > 0, |d| {
                        d.child(self.ask_button(
                            format!("cf-flow-ask-{name}"),
                            t!("cloudflare-view-investigate"),
                            Subject::Workflow(name.clone()),
                            cx,
                        ))
                    })
                    .child(self.open_button(
                        format!("cf-flow-{name}"),
                        "workers/workflows".into(),
                        &name,
                        cx,
                    )),
            );
        }

        let mut ai = section(
            t!("cloudflare-view-ai-gateway"),
            Some(s.gateways.len().to_string()),
            None,
        );
        if s.gateways.is_empty() {
            ai = ai.child(quiet(t!("cloudflare-view-no-gateways")));
        }
        for g in &s.gateways {
            let id = g.id.clone();
            let failed = g.failures();
            let spent: f64 = g.recent.iter().map(|c| c.cost).sum();
            ai = ai.child(
                row()
                    .gap(crate::ui::sp(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(icon("ai-idea", 14.).text_color(theme::text_subtle()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(id.clone()),
                            )
                            .child(ui::tag(
                                t!("cloudflare-view-logged", count = count(g.logged)),
                                theme::text_subtle(),
                            ))
                            .when(failed > 0, |d| {
                                d.child(ui::tag(
                                    t!(
                                        "cloudflare-view-gateway-failed",
                                        failed = failed,
                                        total = g.recent.len()
                                    ),
                                    theme::danger(),
                                ))
                            })
                            .when(failed > 0, |d| {
                                d.child(self.ask_button(
                                    format!("cf-gw-ask-{id}"),
                                    t!("cloudflare-view-investigate"),
                                    Subject::Gateway(id.clone()),
                                    cx,
                                ))
                            })
                            .child(self.open_button(
                                format!("cf-gw-{id}"),
                                "ai/ai-gateway".into(),
                                &id,
                                cx,
                            )),
                    )
                    .when(g.recent.is_empty(), |d| {
                        d.child(meta_line(t!("cloudflare-view-no-requests").to_string()))
                    })
                    .when(!g.recent.is_empty(), |d| {
                        d.child(meta_line(
                            if spent > 0. {
                                t!(
                                    "cloudflare-view-last-requests-cost",
                                    count = g.recent.len(),
                                    cost = dollars(spent)
                                )
                            } else {
                                t!("cloudflare-view-last-requests", count = g.recent.len())
                            }
                            .to_string(),
                        ))
                    })
                    .children(g.recent.iter().take(6).map(|c| {
                        let tokens = if c.tokens_in + c.tokens_out > 0 {
                            t!(
                                "cloudflare-view-tokens",
                                input = count(c.tokens_in),
                                output = count(c.tokens_out)
                            )
                            .to_string()
                        } else {
                            String::new()
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .h(px(20.))
                            .ty(Type::Caption)
                            .child(ui::tag(
                                c.status.to_string(),
                                if c.ok { good() } else { theme::danger().into() },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme::text_muted())
                                    .child(if c.cached {
                                        t!(
                                            "cloudflare-view-gateway-call-cached",
                                            provider = &c.provider,
                                            model = &c.model
                                        )
                                        .to_string()
                                    } else {
                                        format!("{} · {}", c.provider, c.model)
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme::text_subtle())
                                    .child(tokens),
                            )
                            .when(c.cost > 0., |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_color(theme::text_subtle())
                                        .child(dollars(c.cost)),
                                )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(56.))
                                    .text_right()
                                    .text_color(theme::text_subtle())
                                    .child(cloudflare::ago(c.when, now)),
                            )
                    })),
            );
        }

        let mut kv = section(t!("cloudflare-view-kv"), Some(s.kv.len().to_string()), None);
        if s.kv.is_empty() {
            kv = kv.child(quiet(t!("cloudflare-view-no-kv")));
        }
        for n in &s.kv {
            let users: Vec<&str> = s
                .workers
                .iter()
                .filter(|w| {
                    w.bindings.iter().any(|b| {
                        b.kind == "KV" && (b.target == n.title || n.title.ends_with(&b.target))
                    })
                })
                .map(|w| w.name.as_str())
                .collect();
            kv = kv.child(line_item(
                "archive02",
                n.title.clone(),
                if users.is_empty() {
                    String::new()
                } else {
                    t!("cloudflare-view-bound-by", names = users.join(", ")).to_string()
                },
                String::new(),
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(24.))
            .child(metrics)
            .child(r2)
            .child(d1)
            .child(kv)
            .child(ai)
            .child(flows)
            .child(queues)
    }

    fn render_activity(&self, s: &Snapshot, cx: &mut Context<Self>) -> Div {
        let now = crate::model::unix_now();
        let mut alerts = section(
            t!("cloudflare-view-alerts"),
            Some(s.alerts.len().to_string()),
            None,
        );
        if s.alerts.is_empty() {
            alerts = alerts.child(quiet(t!("cloudflare-view-no-alerts")));
        }
        for a in &s.alerts {
            alerts = alerts.child(line_item(
                "alert-circle",
                a.name.clone(),
                a.detail.clone(),
                cloudflare::ago(a.sent, now),
            ));
        }
        let open = ui::button_with(
            SharedString::from("cf-audit-open"),
            Some("link-square02"),
            t!("cloudflare-view-open-dashboard"),
            ButtonKind::Outline,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.open("audit-log", cx)));
        let mut audit = section(
            t!("cloudflare-view-audit-log"),
            Some(s.audit.len().to_string()),
            Some(open.into_any_element()),
        );
        if s.audit.is_empty() {
            audit = audit.child(quiet(t!("cloudflare-view-no-audit")));
        }
        for e in &s.audit {
            let who = if e.resource.is_empty() {
                crate::redact::value(&e.actor)
            } else {
                format!("{} · {}", crate::redact::value(&e.actor), e.resource)
            };
            audit = audit.child(line_item(
                "clock01",
                e.action.clone(),
                who,
                cloudflare::ago(e.when, now),
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(24.))
            .child(alerts)
            .child(audit)
    }

    fn render_tools(&self, s: &Snapshot, cx: &mut Context<Self>) -> Div {
        let command = cloudflare::access_command(&s.profile);
        let grant = outline(ui::button(
            "cf-grant",
            t!("cloudflare-view-grant"),
            ButtonKind::Primary,
            true,
        ))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CloudflareEvent::Run(command.clone()))));
        let access = card(t!("cloudflare-view-access-title"))
            .child(
                div()
                    .ty(Type::Caption)
                    .line_height(px(18.))
                    .text_color(theme::text_muted())
                    .child(if s.profile.is_empty() {
                        t!("cloudflare-view-access-body-default")
                    } else {
                        t!(
                            "cloudflare-view-access-body",
                            profile = crate::redact::value(&s.profile)
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(grant)
                    .child(
                        div()
                            .min_w_0()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(t!("cloudflare-view-grant-hint")),
                    ),
            );
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(access)
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(8.))
                    // Workers AI has no MCP client; Arakun cannot connect Devin's
                    // or Grok Build's or Antigravity's yet.
                    .when(
                        !matches!(
                            self.agent,
                            AgentKind::WorkersAi
                                | AgentKind::Devin
                                | AgentKind::GrokBuild
                                | AgentKind::Antigravity
                        ),
                        |d| d.child(self.render_mcp(cx)),
                    )
                    .child(self.render_share(cx)),
            )
    }

    fn render_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let center = || {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(crate::ui::sp(8.))
                .pt(crate::ui::sp(60.))
                .ty(Type::Body)
                .text_color(theme::text_subtle())
        };
        match &self.snap.error {
            Some(LoadError::NoCli) => center()
                .child(t!("cloudflare-view-no-cli"))
                .child(quiet(t!("cloudflare-view-no-cli-body")))
                .child(
                    outline(ui::button(
                        "cf-install",
                        t!("cloudflare-view-install-cf"),
                        ButtonKind::Primary,
                        true,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.signing_in(cx);
                        cx.emit(CloudflareEvent::SignIn { install: true })
                    })),
                )
                .into_any_element(),
            Some(LoadError::SignedOut(why)) => center()
                .child(t!("cloudflare-view-signed-out"))
                .child(quiet(t!("cloudflare-view-cf-says", why = why)))
                .child(
                    outline(ui::button(
                        "cf-login",
                        t!("cloudflare-view-sign-in-cf"),
                        ButtonKind::Primary,
                        true,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.signing_in(cx);
                        cx.emit(CloudflareEvent::SignIn { install: false })
                    })),
                )
                .into_any_element(),
            Some(LoadError::Failed(e)) => center()
                .child(t!("cloudflare-view-failed"))
                .child(quiet(e.clone()))
                .child(
                    ui::button(
                        "cf-retry",
                        t!("cloudflare-view-try-again"),
                        ButtonKind::Outline,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
                .into_any_element(),
            None => center()
                .child(ui::loading(if self.waiting_for_sign_in() {
                    t!("cloudflare-view-waiting-sign-in")
                } else {
                    t!("cloudflare-view-loading")
                }))
                .into_any_element(),
        }
    }
}

/// Where in the dashboard an issue's subject lives.
/// Carries the analytics of `old` into a snapshot that has none yet, so numbers
/// don't drop to zero while the new ones load.
fn keep_analytics(snap: &mut cloudflare::Snapshot, old: &cloudflare::Snapshot) {
    if !snap.traffic && old.traffic {
        for z in &mut snap.zones {
            if let Some(o) = old.zones.iter().find(|o| o.id == z.id) {
                z.days = o.days.clone();
                z.statuses = o.statuses.clone();
                z.failing = o.failing.clone();
            }
        }
        snap.traffic = true;
    }
    if !snap.usage && old.usage {
        for w in &mut snap.workers {
            if let Some(o) = old.workers.iter().find(|o| o.name == w.name) {
                w.requests = o.requests;
                w.subrequests = o.subrequests;
                w.cpu_p50 = o.cpu_p50;
                w.cpu_p99 = o.cpu_p99;
                w.errors = o.errors;
                w.samples = o.samples.clone();
            }
        }
        for b in &mut snap.buckets {
            if let Some(o) = old.buckets.iter().find(|o| o.name == b.name) {
                b.size = o.size;
                b.objects = o.objects;
                b.reads = o.reads;
                b.writes = o.writes;
            }
        }
        if snap.databases.is_empty() {
            snap.databases = old.databases.clone();
        }
        snap.usage = true;
    }
}

/// What deserves a notification when it first shows: (key, title, body, critical).
/// Keys don't hold counts, so "36 errors" becoming "40" isn't new.
fn alerts(s: &Snapshot) -> Vec<(String, String, String, bool)> {
    let now = crate::model::unix_now();
    let mut out: Vec<(String, String, String, bool)> = s
        .issues()
        .into_iter()
        .filter(|i| !i.bots)
        .map(|i| {
            (
                format!("issue/{:?}/{}", i.subject, i.high),
                t!("cloudflare-view-alert-title", title = &i.title).to_string(),
                i.detail.clone(),
                i.high,
            )
        })
        .collect();
    for z in &s.zones {
        for c in z
            .certs
            .iter()
            .filter(|c| c.expires > 0 && c.days_left(now) < 14)
        {
            let host = c.hosts.first().cloned().unwrap_or_else(|| z.name.clone());
            out.push((
                format!("cert/{host}/{}", c.expires),
                t!(
                    "cloudflare-view-cert-expiring",
                    host = &host,
                    days = c.days_left(now).max(0)
                )
                .to_string(),
                t!("cloudflare-view-cert-expiring-body").to_string(),
                c.days_left(now) < 3,
            ));
        }
    }
    for i in s.insights.iter().filter(|i| i.rank() <= 1) {
        out.push((
            format!("insight/{}/{}", i.class, i.subject),
            t!("cloudflare-view-insight-title", title = i.title()).to_string(),
            t!(
                "cloudflare-view-insight-body",
                subject = &i.subject,
                severity = &i.severity
            )
            .to_string(),
            true,
        ));
    }
    out
}

fn subject_path(s: &Subject) -> Option<String> {
    Some(match s {
        Subject::Worker(name) => format!("workers/services/view/{name}/production"),
        Subject::Zone(name) => name.clone(),
        Subject::Gateway(_) => "ai/ai-gateway".into(),
        Subject::Workflow(_) => "workers/workflows".into(),
        Subject::Queue(_) => "workers/queues".into(),
        Subject::Tunnel(_) => "tunnels".into(),
        Subject::Dns(zone) => format!("{zone}/dns/records"),
        Subject::Ssl(zone) => format!("{zone}/ssl-tls"),
        Subject::Registration(_) => "registrar/domains".into(),
        Subject::Pages(name) => format!("pages/view/{name}"),
        Subject::Cloudflared => return None,
    })
}

/// Whether a load problem is Cloudflare's analytics rate limit, which resets by itself.
fn rate_limited(problem: &str) -> bool {
    problem.contains("rate limit")
}

/// Whether a load problem comes from a permission the sign-in lacks.
fn access_denied(problem: &str) -> bool {
    let p = problem.to_ascii_lowercase();
    // Words in Cloudflare's errors and in the model's English problems.
    [
        "authentication error", // l10n: Cloudflare's words.
        "unauthorized",
        "can't list",     // l10n: the model's words (src/cloudflare/).
        "not authorized", // l10n: Cloudflare's words.
        "insufficient",
        "permission",
    ]
    .iter()
    .any(|w| p.contains(w))
}

/// The agent's short name, for button labels.
fn agent_name(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::Claude => "Claude",
        AgentKind::Droid => "Droid",
        AgentKind::OpenCode => "OpenCode",
        AgentKind::Codex => "Codex",
        AgentKind::Devin => "Devin",
        AgentKind::GrokBuild => "Grok Build", // l10n: a product name
        AgentKind::Antigravity => "Antigravity",
        // l10n: a product name.
        AgentKind::WorkersAi => "Workers AI",
        AgentKind::Registry(_) | AgentKind::Unknown(_) => agent.label(),
    }
}

/// The agent's full product name, for sentences.
fn agent_long_name(agent: AgentKind) -> &'static str {
    match agent {
        // l10n: a product name.
        AgentKind::Claude => "Claude Code",
        a => agent_name(a),
    }
}

/// Whether English writes "a" or "an" before the agent's name: the
/// `article` of `cloudflare-view-ask-tip`.
fn agent_article(agent: AgentKind) -> &'static str {
    match agent {
        AgentKind::OpenCode | AgentKind::Antigravity => "an",
        _ => "a",
    }
}

/// What a DNS record routes to, when that's worth a note; `true` when it's a problem.
fn record_note(s: &Snapshot, r: &DnsRecord) -> Option<(String, bool)> {
    if let Some(id) = r.tunnel() {
        return Some(match s.tunnels.iter().find(|t| t.id == id) {
            Some(t) => (
                t!(
                    "cloudflare-view-record-tunnel",
                    name = &t.name,
                    status = &t.status
                )
                .to_string(),
                !t.up(),
            ),
            None if s.tunnels_read => (
                t!("cloudflare-view-record-deleted-tunnel").to_string(),
                true,
            ),
            None => (
                t!("cloudflare-view-record-tunnel-unknown").to_string(),
                false,
            ),
        });
    }
    r.exposes_origin().then(|| {
        (
            t!("cloudflare-view-record-origin-visible").to_string(),
            false,
        )
    })
}

fn dns_row(s: &Snapshot, r: &DnsRecord) -> Div {
    let note = record_note(s, r);
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .h(px(22.))
        .ty(Type::Caption)
        .child(
            div()
                .flex_none()
                .w(px(44.))
                .child(ui::tag(r.kind.clone(), theme::text_subtle())),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(260.))
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_color(theme::content())
                .child(r.name.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_color(theme::text_subtle())
                .child(format!("→ {}", crate::redact::text(&r.content))),
        )
        .when(r.proxied, |d| {
            d.child(ui::tag(
                t!("cloudflare-view-record-proxied"),
                theme::accent(),
            ))
        })
        .when_some(note, |d, (text, bad)| {
            d.child(ui::tag(
                text,
                if bad {
                    theme::danger().into()
                } else {
                    theme::text_subtle()
                },
            ))
        })
}

fn good() -> Hsla {
    theme::success().into()
}

/// 1xx..5xx by index 0..4.
fn class_color(i: usize) -> Hsla {
    match i {
        1 => good(),
        2 => theme::accent(),
        3 => theme::warn().into(),
        4 => theme::danger().into(),
        _ => theme::text_faint(),
    }
}

fn status_color(code: u16) -> Hsla {
    class_color(usize::from(code / 100).saturating_sub(1))
}

/// 6 of 2000 → "0.3%", with "<0.1%" for shares too small to round.
fn pct(part: u64, whole: u64) -> String {
    if whole == 0 || part == 0 {
        return "0%".into();
    }
    let p = part as f64 * 100. / whole as f64;
    if p < 0.1 {
        "<0.1%".into()
    } else if p < 10. {
        format!("{}%", format!("{p:.1}").trim_end_matches(".0"))
    } else {
        format!("{p:.0}%")
    }
}

/// The value, or a dash when the analytics it comes from couldn't be read.
fn known(ok: bool, value: String) -> String {
    if ok { value } else { "—".into() }
}

/// "deployed 3 h ago", and the branch or source it came from.
fn deployed(ago: String, from: &str) -> String {
    if from.is_empty() {
        t!("cloudflare-view-deployed", ago = ago).to_string()
    } else {
        t!("cloudflare-view-deployed-from", ago = ago, from = from).to_string()
    }
}

fn dollars(v: f64) -> String {
    if v < 0.01 {
        "<$0.01".into()
    } else {
        format!("${v:.2}")
    }
}

fn list_or(v: &[String], none: SharedString) -> String {
    if v.is_empty() {
        none.to_string()
    } else {
        v.join(", ")
    }
}

fn outline(b: Stateful<Div>) -> Stateful<Div> {
    b.border_1().border_color(theme::border_strong())
}

fn card(title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(crate::ui::sp(12.))
        .p(crate::ui::sp(16.))
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .ty(Type::Body)
                .font_weight(FontWeight::MEDIUM)
                .child(title.into()),
        )
}

fn metric(
    label: impl Into<SharedString>,
    value: String,
    color: Option<Hsla>,
    sub: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(crate::ui::sp(4.))
        .p(crate::ui::sp(12.))
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .bg(theme::fill_raised())
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(label.into()),
        )
        .child(
            div()
                .ty(Type::Title)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color.unwrap_or_else(theme::content))
                .child(value),
        )
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .truncate()
                .child(sub.into()),
        )
}

fn section(
    title: impl Into<SharedString>,
    count: Option<String>,
    action: Option<AnyElement>,
) -> Div {
    div().flex().flex_col().gap(crate::ui::sp(8.)).child(
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(ui::BUTTON_H))
            .ty(Type::Label)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_subtle())
            .child(div().flex_none().child(title.into()))
            .children(count.map(|c| div().text_color(theme::text_faint()).truncate().child(c)))
            .child(div().flex_1())
            .children(action),
    )
}

fn row() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(12.))
        .py(crate::ui::sp(8.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .bg(theme::fill_raised())
}

fn line_item(icon_name: &str, title: String, sub: String, when: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(12.))
        .py(crate::ui::sp(8.))
        .rounded(crate::ui::rad(8.))
        .bg(theme::fill_raised())
        .child(icon(icon_name, 14.).text_color(theme::text_subtle()))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(crate::ui::sp(2.))
                .child(div().ty(Type::Body).truncate().child(title))
                .when(!sub.is_empty(), |d| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .truncate()
                            .child(sub),
                    )
                }),
        )
        .child(
            div()
                .flex_none()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(when),
        )
}

fn meta_line(text: String) -> Div {
    div()
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .truncate()
        .child(text)
}

/// A binding: its kind, then what it points at.
fn chip(kind: &str, target: &str) -> Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .max_w(px(320.))
        .gap(crate::ui::sp(4.))
        .h(px(20.))
        .px(crate::ui::sp(6.))
        .rounded(crate::ui::rad(ui::RADIUS_SM))
        .bg(theme::fill_hover())
        .ty(Type::Caption)
        .child(
            div()
                .flex_none()
                .text_color(theme::text_subtle())
                .font_weight(FontWeight::MEDIUM)
                .child(kind.to_string()),
        )
        .when(!target.eq_ignore_ascii_case(kind), |d| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme::text_muted())
                    .child(target.to_string()),
            )
        })
}

fn quiet(text: impl Into<SharedString>) -> Div {
    div()
        .px(crate::ui::sp(2.))
        .py(crate::ui::sp(4.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(text.into())
}

fn note(text: impl Into<SharedString>, error: bool) -> Div {
    div()
        .ty(Type::Caption)
        .text_color(if error {
            theme::danger().into()
        } else {
            theme::text_subtle()
        })
        .child(text.into())
}

fn stat(label: impl Into<SharedString>, value: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(2.))
        .child(
            div()
                .ty(Type::Body)
                .font_weight(FontWeight::MEDIUM)
                .child(value),
        )
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(label.into()),
        )
}

/// Requests per day as bars.
fn spark(days: &[Day]) -> Div {
    let max = days.iter().map(|d| d.requests).max().unwrap_or(0).max(1) as f32;
    div()
        .flex()
        .flex_none()
        .items_end()
        .gap(crate::ui::sp(2.))
        .h(px(30.))
        .w(px(76.))
        .children(days.iter().map(|d| {
            div()
                .w(px(7.))
                .h(px(2. + 28. * d.requests as f32 / max))
                .rounded(crate::ui::rad(4.))
                .bg(theme::mix(0.3))
        }))
}

/// A thin bar filled to `fraction`.
fn meter(fraction: f32, color: Hsla) -> Div {
    div()
        .h(px(4.))
        .w_full()
        .rounded(crate::ui::rad(4.))
        .bg(theme::fill_hover())
        .child(
            div()
                .h_full()
                .min_w(px(2.))
                .rounded(crate::ui::rad(4.))
                .w(relative(fraction.clamp(0., 1.)))
                .bg(color),
        )
}

/// The day's responses split by status class.
fn share_bar(classes: &[u64; 5], total: u64) -> Div {
    div()
        .flex()
        .gap(crate::ui::sp(2.))
        .h(px(6.))
        .w_full()
        .children((0..5).filter(|&i| classes[i] > 0).map(|i| {
            div()
                .h_full()
                .min_w(px(3.))
                .rounded(crate::ui::rad(4.))
                .w(relative(classes[i] as f32 / total as f32))
                .bg(class_color(i))
        }))
}

impl Render for CloudflareView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The width this view got last frame decides the layout of this one.
        let (cell, id) = (self.width.clone(), cx.entity_id());
        let measure = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, _: &mut Window, cx: &mut App| {
                let now = bounds.size.width.as_f32();
                if (now - cell.get()).abs() > 0.5 {
                    cell.set(now);
                    // A notify while the window paints marks no new frame, so
                    // send it once this one is drawn.
                    cx.defer(move |cx| cx.notify(id));
                }
            },
        )
        .absolute()
        .size_full();
        let now = crate::model::unix_now();
        let header = self.render_header(now, cx);
        let problems = self
            .snap
            .data
            .as_ref()
            .map(|s| s.problems.clone())
            .unwrap_or_default();
        // Parts the sign-in has no permission for go in one line with the fix.
        let (denied, failed): (Vec<String>, Vec<String>) =
            problems.into_iter().partition(|p| access_denied(p));
        // The analytics rate limit passes by itself: a quiet line, and a reload is on its way.
        let (waiting, failed): (Vec<String>, Vec<String>) =
            failed.into_iter().partition(|p| rate_limited(p));
        let waiting = (!waiting.is_empty()).then(|| {
            let parts: Vec<&str> = waiting
                .iter()
                .map(|p| p.split(':').next().unwrap_or_default())
                .collect();
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(icon("clock01", 12.).text_color(theme::text_subtle()))
                .child(t!("cloudflare-view-rate-limited", parts = parts.join(", ")))
        });
        let access = (!denied.is_empty()).then(|| {
            let parts: Vec<&str> = denied
                .iter()
                .map(|p| p.split(':').next().unwrap_or_default())
                .collect();
            let command = cloudflare::access_command(
                self.snap.data.as_ref().map_or("", |s| s.profile.as_str()),
            );
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(12.))
                .py(crate::ui::sp(8.))
                .rounded(crate::ui::rad(ui::RADIUS_LG))
                .bg(Hsla::from(theme::warn()).opacity(0.1))
                .child(icon("square-lock02", 14.).text_color(theme::warn()))
                .child(div().flex_1().min_w_0().ty(Type::Label).child(t!(
                    "cloudflare-view-access-denied",
                    parts = parts.join(", ")
                )))
                .child(
                    outline(ui::button(
                        "cf-grant-top",
                        t!("cloudflare-view-grant"),
                        ButtonKind::Outline,
                        true,
                    ))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(CloudflareEvent::Run(command.clone()))
                    })),
                )
        });
        let lay = self.layout();
        let content = match self.snap.data.clone() {
            Some(s) => div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("cloudflare-body")
                        .track_scroll(&self.scroll)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(crate::ui::sp(16.))
                                .w_full()
                                .max_w(px(PAGE_MAX))
                                .mx_auto()
                                .px(crate::ui::sp(page_pad(lay.narrow)))
                                .py(crate::ui::sp(24.))
                                .children(access)
                                .children(waiting)
                                .children(failed.into_iter().map(|p| {
                                    note(t!("cloudflare-view-load-failed", problem = p), true)
                                }))
                                .child(self.render_body(&s, cx)),
                        ),
                )
                .into_any_element(),
            None => div()
                .id("cloudflare-body")
                .flex_1()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .max_w(px(980.))
                        .mx_auto()
                        .p(crate::ui::sp(ui::PAGE_PAD))
                        .child(self.render_state(cx)),
                )
                .into_any_element(),
        };
        div()
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::background())
            .font_sans()
            .text_color(theme::content())
            .child(header)
            .child(content)
            .child(measure)
    }
}

#[cfg(test)]
mod tests {
    use super::alerts;
    use crate::cloudflare::{Cert, Snapshot, Worker, Zone};

    #[test]
    fn alert_keys_ignore_counts() {
        let now = crate::model::unix_now();
        let z = Zone {
            name: "a.dev".into(),
            certs: vec![Cert {
                hosts: vec!["a.dev".into()],
                expires: now + 5 * 86_400,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut s = Snapshot {
            workers: vec![Worker {
                name: "blog".into(),
                errors: 36,
                ..Default::default()
            }],
            zones: vec![z],
            ..Default::default()
        };
        let before: Vec<String> = alerts(&s).into_iter().map(|a| a.0).collect();
        s.workers[0].errors = 40;
        let after: Vec<String> = alerts(&s).into_iter().map(|a| a.0).collect();
        assert_eq!(before, after);
        assert!(before.iter().any(|k| k.starts_with("cert/a.dev")));
    }

    use super::*;

    #[test]
    fn the_layout_follows_the_width() {
        // A small window: less room at the sides, the page keeps its width.
        let l = layout(530.);
        assert!(l.narrow);
        assert_eq!(l.content, 530. - 2. * l.pad);
        // A wide one: the page capped.
        let l = layout(2400.);
        assert!(!l.narrow);
        assert_eq!(l.content, PAGE_MAX - 2. * l.pad);
        assert_eq!(layout(0.).content, 0.);
    }

    #[test]
    fn shares() {
        assert_eq!(
            (
                pct(0, 10),
                pct(6, 2000),
                pct(1, 3),
                pct(1446, 4034),
                pct(1, 2000)
            ),
            (
                "0%".into(),
                "0.3%".into(),
                "33%".into(),
                "36%".into(),
                "<0.1%".into()
            )
        );
        assert_eq!(pct(2, 100), "2%");
        assert_eq!(
            (dollars(0.004), dollars(1.5)),
            ("<$0.01".into(), "$1.50".into())
        );
    }
}
