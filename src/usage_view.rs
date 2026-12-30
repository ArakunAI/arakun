//! The Usage tab: what agents used, from their own logs
//! (`usage_history`), so sessions run outside arakun count too. Amounts are
//! what the tokens would cost at API prices: the plans don't charge them, but
//! it is the one measure both agents share. Next to it, the plans' limits
//! (OpenCode's too, for its Go plan).

use crate::ui::Type;
use crate::ui::Typography as _;
use std::collections::HashMap;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, px, relative,
};

use crate::account::{self, Account, AccountEvent, KeySource, UsageMode};
use crate::agent::claude_auth;
use crate::agent::cliproxy;
use crate::agent::context_fix::{self, FixRecord, Reach, SkillScope};
use crate::agent::plan::{self, PlanUsage, Seats};
use crate::agent::seats;
use crate::agent::{AgentKind, fmt_cost};
use crate::agent::{devin_plan, opencode_plan};
use crate::input::{InputEvent, TextInput};
use crate::loadable::Loadable;
use crate::t;
use crate::theme::{self, FontSans as _};
use crate::ui::{self, ButtonKind};
use crate::usage_card;
use crate::usage_history::{self, Record};
use crate::usage_where::{self, Fix};

/// The logs are stat-ed this often while the tab is on screen; only changed
/// files are read again.
const POLL: Duration = Duration::from_secs(30);
/// The plan panel re-reads its cache this often; `plan::refresh` limits the
/// actual network fetches on its own.
const PLAN_POLL: Duration = Duration::from_secs(30);
const DAY: u64 = 24 * 60 * 60;
/// Rows the breakdown shows before "Show all".
const ROWS: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Range {
    Week,
    Month,
    Quarter,
}

impl Range {
    fn days(self) -> u64 {
        match self {
            Range::Week => 7,
            Range::Month => 30,
            Range::Quarter => 90,
        }
    }

    fn label(self) -> SharedString {
        t!("usage-range-days", count = self.days())
    }
}

/// What the chart plots.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Measure {
    Cost,
    Tokens,
}

/// How the breakdown table groups.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Model,
    Day,
    Project,
    Session,
}

/// What a group of records used.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    /// At API prices, for the records whose model has a price.
    pub cost: f64,
    pub tokens: u64,
    /// Tokens of models without a known price (Kimi, GPT through Droid).
    pub unpriced: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub credits: u64,
    pub savings: f64,
}

impl Tally {
    /// What one record used, at its model's `price`.
    fn of(r: &Record, price: Option<usage_history::Price>) -> Self {
        let mut t = Tally {
            tokens: r.tokens(),
            input: r.input,
            output: r.output,
            cache_read: r.cache_read,
            cache_write: r.cache_write(),
            credits: r.credits,
            savings: r.cache_savings_at(price),
            ..Default::default()
        };
        match r.cost_at(price) {
            Some(c) => t.cost = c,
            None => t.unpriced = t.tokens,
        }
        t
    }

    fn value(&self, m: Measure) -> f64 {
        match m {
            Measure::Cost => self.cost,
            Measure::Tokens => self.tokens as f64,
        }
    }
}

/// ((agent, session id), (cwd, title), what it used).
pub type SessionTally = ((AgentKind, String), (PathBuf, String), Tally);

/// The records of a range, added up the ways the tab shows them.
#[derive(Debug, Default)]
pub struct Summary {
    pub total: Tally,
    /// The cost of the same number of days just before the range.
    pub prev_cost: f64,
    /// Largest first.
    pub agents: Vec<(AgentKind, Tally)>,
    /// One per day of the range, oldest first, split by agent.
    pub days: Vec<(u64, HashMap<AgentKind, Tally>)>,
    /// (agent, model), largest first.
    pub models: Vec<((AgentKind, String), Tally)>,
    pub projects: Vec<(String, Tally)>,
    /// Largest first.
    pub sessions_top: Vec<SessionTally>,
    pub sessions: usize,
    pub active_days: usize,
}

/// Midnight (local time) of the day `at` falls in, as unix seconds.
fn day_start(at: u64) -> u64 {
    let Some(t) = crate::platform::local_time(at) else {
        return at - at % DAY;
    };
    at.saturating_sub((t.hour as u64) * 3600 + (t.minute as u64) * 60 + at % 60)
}

/// Clocks change only on a quarter hour, and every zone's offset is a whole
/// number of quarter hours, so a local midnight never falls inside one.
const QUARTER: u64 = 15 * 60;

/// `day_start` for many records: `local_time` asks libc about the zone,
/// which adds up over hundreds of thousands of records. It is asked once per
/// quarter hour instead, and the seconds since midnight within the quarter
/// are counted from its start.
#[derive(Default)]
struct Midnights(HashMap<u64, Option<u64>>);

impl Midnights {
    fn day_start(&mut self, at: u64) -> u64 {
        let quarter = at - at % QUARTER;
        let into = *self.0.entry(quarter).or_insert_with(|| {
            crate::platform::local_time(quarter)
                .map(|t| (t.hour as u64) * 3600 + (t.minute as u64) * 60)
        });
        match into {
            Some(secs) => at.saturating_sub(secs + (at - quarter)),
            None => at - at % DAY,
        }
    }
}

fn sorted<K>(tallies: impl IntoIterator<Item = (K, Tally)>) -> Vec<(K, Tally)> {
    let mut v: Vec<(K, Tally)> = tallies.into_iter().collect();
    v.sort_by(|a, b| {
        b.1.cost
            .total_cmp(&a.1.cost)
            .then(b.1.tokens.cmp(&a.1.tokens))
    });
    v
}

impl Summary {
    /// Adds up `agent`'s records (every agent's when `None`). `project_of`
    /// names the project a working directory belongs to; it is asked once
    /// per directory.
    pub fn of(
        records: &[Record],
        range: Range,
        now: u64,
        agent: Option<AgentKind>,
        project_of: impl Fn(&Path) -> String,
    ) -> Self {
        let mut midnights = Midnights::default();
        let today = midnights.day_start(now);
        let since = today.saturating_sub((range.days() - 1) * DAY);
        let prev_since = since.saturating_sub(range.days() * DAY);
        let mut s = Summary::default();
        // Keyed by borrowed strings: a history repeats the same few models,
        // directories and sessions, and cloning them per record added up.
        let mut prices: HashMap<&str, Option<usage_history::Price>> = HashMap::new();
        let mut days: HashMap<u64, HashMap<AgentKind, Tally>> = HashMap::new();
        let mut agents: HashMap<AgentKind, Tally> = HashMap::new();
        let mut models: HashMap<(AgentKind, &str), Tally> = HashMap::new();
        // A directory's project, as an index into `projects`.
        let mut project_at: HashMap<&Path, usize> = HashMap::new();
        let mut project_index: HashMap<String, usize> = HashMap::new();
        let mut projects: Vec<(String, Tally)> = Vec::new();
        let mut sessions: HashMap<(AgentKind, &str), (&Record, Tally)> = HashMap::new();
        for r in records {
            let kind = r.agent();
            if agent.is_some_and(|a| a != kind) {
                continue;
            }
            let price = *prices
                .entry(r.model.as_str())
                .or_insert_with(|| usage_history::price(&r.model));
            if r.at < since {
                if r.at >= prev_since {
                    s.prev_cost += r.cost_at(price).unwrap_or(0.);
                }
                continue;
            }
            let t = Tally::of(r, price);
            merge(&mut s.total, &t);
            merge(
                days.entry(midnights.day_start(r.at))
                    .or_default()
                    .entry(kind)
                    .or_default(),
                &t,
            );
            merge(agents.entry(kind).or_default(), &t);
            merge(models.entry((kind, r.model.as_str())).or_default(), &t);
            if !r.cwd.as_os_str().is_empty() {
                let i = *project_at.entry(r.cwd.as_path()).or_insert_with(|| {
                    let name = project_of(&r.cwd);
                    *project_index.entry(name).or_insert_with_key(|name| {
                        projects.push((name.clone(), Tally::default()));
                        projects.len() - 1
                    })
                });
                merge(&mut projects[i].1, &t);
            }
            merge(
                &mut sessions
                    .entry((kind, r.session.as_str()))
                    .or_insert_with(|| (r, Tally::default()))
                    .1,
                &t,
            );
        }
        s.sessions = sessions.len();
        s.active_days = days.len();
        // Every day of the range, so quiet days show as gaps. Days are
        // stepped by their midnights, which DST can move by an hour.
        let mut d = since;
        while d <= today {
            let start = midnights.day_start(d + 2 * 3600);
            s.days
                .push((start, days.remove(&start).unwrap_or_default()));
            d = start + DAY;
        }
        s.agents = sorted(agents);
        s.models = sorted(
            models
                .into_iter()
                .map(|((a, m), t)| ((a, m.to_string()), t)),
        );
        s.projects = sorted(projects);
        let mut top: Vec<SessionTally> = sessions
            .into_iter()
            .map(|((a, id), (first, t))| {
                (
                    (a, id.to_string()),
                    (first.cwd.clone(), first.title.clone()),
                    t,
                )
            })
            .collect();
        top.sort_by(|a, b| {
            b.2.cost
                .total_cmp(&a.2.cost)
                .then(b.2.tokens.cmp(&a.2.tokens))
        });
        s.sessions_top = top;
        s
    }
}

/// What a `Summary` was added up from: when none of it changed, the page
/// shows the one it has. Rendering happens on every hover and every frame
/// of the refresh spinner; adding up a long history each time froze the tab.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SummaryKey {
    /// Counts the record lists the scans handed over.
    records: u64,
    /// Counts the changes to the shell's project list.
    projects: u64,
    range: Range,
    agent: Option<AgentKind>,
    /// Today's local midnight: the range moves on at midnight.
    today: u64,
}

/// The last `Summary` and what it was added up from. A new one is added up
/// off the main thread; the page shows the last one meanwhile.
#[derive(Default)]
struct SummaryCache {
    shown: Option<(SummaryKey, Rc<Summary>)>,
    /// What is being added up now. Kept after a panic, so the same inputs
    /// are not tried again on every render.
    pending: Option<SummaryKey>,
}

impl SummaryCache {
    /// Whether `key` needs adding up: it is not the one shown, nor the one
    /// being added up. A `true` marks it as being added up.
    fn wants(&mut self, key: SummaryKey) -> bool {
        let stale = self.shown.as_ref().is_none_or(|(k, _)| *k != key);
        let wants = stale && self.pending != Some(key);
        if wants {
            self.pending = Some(key);
        }
        wants
    }

    /// Keeps the summary added up for `key`, unless other inputs were asked
    /// for meanwhile.
    fn put(&mut self, key: SummaryKey, summary: Summary) {
        if self.pending == Some(key) {
            self.pending = None;
            self.shown = Some((key, Rc::new(summary)));
        }
    }

    /// The last summary, if it can stand in for `key`'s: for the same range
    /// and agent filter, so the page never labels one range's numbers as
    /// another's. New records, projects or a new day leave the old one up.
    fn shown(&self, key: SummaryKey) -> Option<Rc<Summary>> {
        self.shown
            .as_ref()
            .filter(|(k, _)| k.range == key.range && k.agent == key.agent)
            .map(|(_, s)| s.clone())
    }
}

/// What the tab asks the shell to do (its buttons reach the dialogs and
/// terminals only the shell can open).
#[derive(Clone)]
pub enum UsageEvent {
    /// Open a page, such as Factory's API keys.
    OpenUrl(String),
    /// Run `claude /login` in a terminal.
    ClaudeSignIn,
    /// The plan windows changed; the rail card shows them too.
    PlanUpdated,
    /// Open where a "Where tokens go" finding is fixed.
    Open(usage_where::Place),
}

pub struct UsageView {
    /// The claude.ai plan's windows, when Claude Code is signed in.
    plan: Option<PlanUsage>,
    /// The API key or endpoint Claude Code runs on instead of a plan, if any.
    access: Option<claude_auth::Access>,
    /// Another seat's windows (a borrowed `claude setup-token`), when this
    /// machine has one; shown beside the sign-in's.
    #[cfg(feature = "coderlabs")]
    borrowed: Option<PlanUsage>,
    /// Every Claude seat sessions can run on; shown once a named seat is saved.
    seats: SeatsInfo,
    /// The OpenCode Go plan's windows, when a Go key is connected.
    go: Option<PlanUsage>,
    /// The Devin plan's quota windows, on a plan that has a quota.
    devin: Option<PlanUsage>,
    /// The accounts behind CLIProxyAPI, when Claude Code runs on another endpoint.
    proxy: Option<cliproxy::Proxy>,
    /// CLIProxyAPI's management key, typed in once.
    proxy_key: Entity<TextInput>,
    /// The proxy's address, typed when Claude Code does not run on it.
    proxy_address: Entity<TextInput>,
    /// What the proxy's controls are doing ("Checking…"), while they work.
    proxy_busy: Option<&'static str>,
    /// Why the last save, refresh or forget failed.
    proxy_note: Option<String>,
    /// Counts when the proxy's controls' jobs start and end, so a background
    /// read that overlapped one (say, Forget key) does not put back what it
    /// changed.
    proxy_jobs: u64,
    /// The key field shows although a key is saved (Change key).
    proxy_key_open: bool,
    /// The address field shows (Add CLIProxyAPI, Change address).
    proxy_address_open: bool,
    _proxy_subs: [Subscription; 2],
    /// The Factory account, shared by the shell once it exists.
    account: Option<Entity<Account>>,
    _account_subs: Vec<Subscription>,
    /// The Factory API key, typed in once.
    factory_key: Entity<TextInput>,
    _factory_key_sub: Subscription,
    /// The agents' logs. No data until the first scan is done.
    records: Loadable<Arc<Vec<Record>>, Infallible>,
    /// Counts the record lists `records` was given, for `summary`.
    records_rev: u64,
    /// What the page shows, added up again only when its inputs change.
    summary: SummaryCache,
    /// Adds up the summary `summary` waits for.
    summary_task: Option<Task<()>>,
    /// Where Claude Code's tokens went, and the range it was read for.
    where_report: Loadable<(Range, usage_where::Report), Infallible>,
    /// Every finding shows, not only the first few.
    where_all: bool,
    /// The fixes "Where tokens go" applied and not undone, newest first.
    fixes: Vec<FixRecord>,
    /// Counts the changes to `fixes`, so a read that overlapped a fix or an
    /// undo does not put back the list from before it.
    fixes_rev: u64,
    /// The fix that asks to be confirmed, and where it would apply.
    fix_ask: Option<FixAsk>,
    /// The fix or undo running off the main thread.
    fix_job: Option<FixJob>,
    /// Why the last fix or undo failed, shown next to its row.
    fix_error: Option<(FixJob, String)>,
    /// The scan generation `records` came from (see `usage_history`).
    generation: Option<u64>,
    /// When the last scan started.
    scanned: Option<Instant>,
    /// The refresh control spins: the user asked for the scan that runs.
    scanning: bool,
    range: Range,
    measure: Measure,
    group: Group,
    show_all: bool,
    /// Only this agent's records, picked from the chart's legend.
    agent_filter: Option<AgentKind>,
    /// The daily chart; it keeps its own hover.
    chart: Entity<ui::AreaChart>,
    /// Agent session id → title, from the shell's session list.
    titles: HashMap<String, String>,
    /// Environment paths and the name of their project, longest path first.
    projects: Vec<(PathBuf, String)>,
    /// Counts the changes to `projects`, for `summary`.
    projects_rev: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Whether the tab is on screen in a window in front, as the shell says.
    /// The logs are read and named seats probed only then; the plan poll
    /// reads it off the UI thread.
    shown: std::sync::Arc<AtomicBool>,
    _poll: [Task<()>; 3],
}

impl EventEmitter<UsageEvent> for UsageView {}

/// What the seats block shows (see `agent::seats`).
#[derive(Clone, Default, PartialEq)]
struct SeatsInfo {
    seats: Seats,
    /// Claude Code has a claude.ai sign-in: the "own" seat.
    own: bool,
    /// A borrowed token is set.
    borrowed: bool,
    /// Live sessions on each seat.
    live: HashMap<String, usize>,
    /// Why sessions can't get a seat each, if they can't.
    blocked: Option<seats::Blocked>,
}

impl SeatsInfo {
    /// Reads files and maybe the network; keep it off the UI thread.
    fn read(all: Seats) -> Self {
        SeatsInfo {
            seats: all,
            own: plan::own_sign_in(),
            borrowed: plan::borrowed_seat_token().is_some(),
            live: seats::live(),
            blocked: seats::blocked(),
        }
    }
}

impl UsageView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let shown = std::sync::Arc::new(AtomicBool::new(false));
        let probe_ok = shown.clone();
        // Walking `~/.claude/projects` stats thousands of files: only while
        // someone looks. `set_shown` reads them when the tab comes back.
        let poll = crate::poll::poll_every(cx, POLL, POLL, |this, cx| {
            if this.is_shown() {
                this.rescan(false, cx);
                // The shell caches this view, so nothing else draws it again:
                // this keeps the "ago" times, plan times and the day current.
                cx.notify();
            }
        });
        let plan_poll = cx.spawn(async move |this, cx| {
            loop {
                // Reading a named seat sends it a message, which can start its
                // 5-hour window: only while someone looks at them.
                let probe_ok = probe_ok.clone();
                let (info, go, devin, access) = cx
                    .background_spawn(crate::guard::task_or_default(async move {
                        // Asked once the refresh has its turn: the tab may
                        // have closed while another refresh ran.
                        let all = plan::seats_probing_if(&seats::Store::open().names(), || {
                            probe_ok.load(Ordering::Relaxed)
                        });
                        (
                            SeatsInfo::read(all),
                            opencode_plan::refresh(),
                            devin_plan::refresh(),
                            claude_auth::access(),
                        )
                    }))
                    .await;
                let seats = &info.seats;
                let plan = seats.active().cloned();
                #[cfg(feature = "coderlabs")]
                let borrowed = seats.borrowed.clone();
                if this
                    .update(cx, |v, cx| {
                        #[cfg(feature = "coderlabs")]
                        let changed = v.borrowed != borrowed;
                        #[cfg(not(feature = "coderlabs"))]
                        let changed = false;
                        // The phone's Claude card names the key or endpoint too.
                        let changed = changed || v.access != access;
                        if v.seats != info {
                            v.seats = info;
                            cx.notify();
                        }
                        if changed || v.plan != plan || v.go != go || v.devin != devin {
                            v.access = access;
                            v.plan = plan;
                            #[cfg(feature = "coderlabs")]
                            {
                                v.borrowed = borrowed;
                            }
                            v.go = go;
                            v.devin = devin;
                            cx.emit(UsageEvent::PlanUpdated);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(PLAN_POLL).await;
            }
        });
        // Its own task: one read per account can take a while, and the
        // other plans should not wait for it.
        let proxy_poll = cx.spawn(async move |this, cx| {
            loop {
                let Ok(jobs) = this.update(cx, |v, _| v.proxy_jobs) else {
                    break;
                };
                let proxy = cx
                    .background_spawn(crate::guard::task(async move { cliproxy::refresh(false) }))
                    .await;
                if this
                    .update(cx, |v, cx| {
                        // A control ran meanwhile: its own read is newer.
                        if v.proxy_busy.is_some() || v.proxy_jobs != jobs {
                            return;
                        }
                        if v.proxy != proxy {
                            // A key typed for the old proxy must not be saved for the new one.
                            if proxy_switched(v.proxy.as_ref(), proxy.as_ref()) {
                                v.proxy_key.update(cx, |i, cx| i.set_text("", cx));
                                v.proxy_key_open = false;
                            }
                            v.proxy = proxy;
                            cx.emit(UsageEvent::PlanUpdated);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(PLAN_POLL).await;
            }
        });
        let proxy_key = cx.new(|cx| {
            TextInput::new(t!("usage-proxy-key-placeholder"), cx)
                .mono()
                .secret()
        });
        let proxy_key_sub = cx.subscribe(&proxy_key, |this: &mut Self, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit) {
                if this.proxy_address_open {
                    this.save_proxy_address(cx);
                } else {
                    this.save_proxy_key(cx);
                }
            }
        });
        let proxy_address =
            cx.new(|cx| TextInput::new(t!("usage-proxy-address-placeholder"), cx).mono());
        let proxy_address_sub =
            cx.subscribe(&proxy_address, |this: &mut Self, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Submit) {
                    this.save_proxy_address(cx);
                }
            });
        let factory_key = cx.new(|cx| TextInput::new("fk-…", cx).mono().secret());
        let factory_key_sub =
            cx.subscribe(&factory_key, |this: &mut Self, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Submit) {
                    this.connect_factory(cx);
                }
            });
        Self {
            plan: None,
            access: None,
            #[cfg(feature = "coderlabs")]
            borrowed: None,
            seats: SeatsInfo::default(),
            go: None,
            devin: None,
            proxy: None,
            proxy_key,
            proxy_address,
            proxy_busy: None,
            proxy_note: None,
            proxy_jobs: 0,
            proxy_key_open: false,
            proxy_address_open: false,
            _proxy_subs: [proxy_key_sub, proxy_address_sub],
            account: None,
            _account_subs: Vec::new(),
            factory_key,
            _factory_key_sub: factory_key_sub,
            records: Loadable::default(),
            records_rev: 0,
            summary: SummaryCache::default(),
            summary_task: None,
            where_report: Loadable::default(),
            where_all: false,
            fixes: Vec::new(),
            fixes_rev: 0,
            fix_ask: None,
            fix_job: None,
            fix_error: None,
            generation: None,
            scanned: None,
            scanning: false,
            range: Range::Month,
            measure: Measure::Cost,
            group: Group::Model,
            show_all: false,
            agent_filter: None,
            chart: cx.new(|_| ui::AreaChart::new(230.)),
            titles: HashMap::new(),
            projects: Vec::new(),
            projects_rev: 0,
            focus: cx.focus_handle(),
            shown,
            scroll: ScrollHandle::new(),
            _poll: [poll, plan_poll, proxy_poll],
        }
    }

    /// Reads the agents' logs again off the main thread; unchanged files come
    /// from the cache. The refresh control spins only when the user `asked`,
    /// and a scan that found nothing new keeps the records and the token
    /// breakdown as they are.
    fn rescan(&mut self, asked: bool, cx: &mut Context<Self>) {
        if asked && !self.scanning {
            self.scanning = true;
            cx.notify();
        }
        if self.records.loading() {
            return;
        }
        self.scanned = Some(Instant::now());
        let seen = self.generation;
        self.records.start(
            cx,
            |v| &mut v.records,
            async move { Some(usage_history::scan_changed(seen)) },
            |v, found, cx| {
                let mut changed = std::mem::take(&mut v.scanning);
                match found {
                    Some((generation, Some(records))) => {
                        v.generation = Some(generation);
                        v.records.settle(Ok(Arc::new(records)));
                        v.records_rev += 1;
                        changed = true;
                    }
                    Some((_, None)) => {}
                    // The scan panicked: show what there is rather than wait.
                    None => {
                        if v.records.data.is_none() {
                            v.records.settle(Ok(Arc::default()));
                            v.records_rev += 1;
                            changed = true;
                        }
                    }
                }
                if changed {
                    v.rescan_where(cx);
                }
            },
        );
    }

    /// Reads where the range's Claude Code tokens went, off the main thread.
    /// Unchanged transcripts come from `usage_where`'s cache.
    fn rescan_where(&mut self, cx: &mut Context<Self>) {
        if self.where_report.loading() {
            return;
        }
        self.load_fixes(cx);
        let range = self.range;
        let since = now().saturating_sub(range.days() * 24 * 3600);
        self.where_report.start(
            cx,
            |v| &mut v.where_report,
            async move { Some(usage_where::scan(since)) },
            move |v, report, cx| {
                // None: the scan panicked; keep what shows.
                if let Some(report) = report {
                    v.where_report.settle(Ok((range, report)));
                }
                // The range changed while it read: read it again for the new one.
                if v.range != range {
                    v.rescan_where(cx);
                }
            },
        );
    }

    /// Reads the fixes applied and not undone, off the main thread: they
    /// survive restarts, so Undo does too.
    fn load_fixes(&mut self, cx: &mut Context<Self>) {
        if self.fix_job.is_some() {
            return;
        }
        let rev = self.fixes_rev;
        cx.spawn(async move |this, cx| {
            let fixes = cx
                .background_spawn(crate::guard::task_or_default(async {
                    Some(context_fix::applied())
                }))
                .await;
            // None: the read panicked; keep what shows.
            let Some(fixes) = fixes else { return };
            let _ = this.update(cx, |v, cx| {
                if v.fixes_rev == rev && v.fixes != fixes {
                    v.fixes = fixes;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Applies a fix or undoes one off the main thread (both change files,
    /// and a plugin runs `claude plugin`), then reads the fixes again.
    fn run_fix(
        &mut self,
        job: FixJob,
        run: impl FnOnce() -> anyhow::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.fix_job.is_some() {
            return;
        }
        self.fix_job = Some(job.clone());
        self.fix_ask = None;
        self.fix_error = None;
        self.fixes_rev += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    let got = run();
                    Some((got, context_fix::applied()))
                }))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.fix_job = None;
                v.fixes_rev += 1;
                match got {
                    Some((got, fixes)) => {
                        v.fixes = fixes;
                        if let Err(e) = got {
                            v.fix_error = Some((job, format!("{e:#}")));
                        }
                    }
                    None => {
                        v.fix_error = Some((job, t!("usage-fix-stopped").to_string()));
                        v.load_fixes(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Applies the fix that asks to be confirmed. A server off "In this
    /// project" also covers the folders the project's sessions ran in.
    fn apply_fix(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.fix_ask.clone() else {
            return;
        };
        let also = self.folders_of(&ask.project);
        let job = FixJob::Apply(ask.fix.clone());
        self.run_fix(
            job,
            move || context_fix::apply_with(&ask.fix, &ask.project, ask.reach, &also).map(drop),
            cx,
        );
    }

    /// The folders the sessions of `project` ran in, from the report.
    fn folders_of(&self, project: &Path) -> Vec<PathBuf> {
        self.where_report
            .data
            .as_ref()
            .map(|(_, r)| r.folders_of(project).to_vec())
            .unwrap_or_default()
    }

    /// Opens the confirm for `fix` in `project`. For skills it looks up,
    /// off the main thread (it reads folders), where each one lives: that
    /// says which turn off in every project.
    fn ask_fix(&mut self, fix: Fix, reach: Reach, project: PathBuf, cx: &mut Context<Self>) {
        let ask = FixAsk {
            fix,
            reach,
            project,
            scopes: None,
        };
        if let Fix::SkillsOff { names } = &ask.fix {
            let (names, cwd) = (names.clone(), ask.project.clone());
            let (fix, project) = (ask.fix.clone(), ask.project.clone());
            cx.spawn(async move |this, cx| {
                let scopes = cx
                    .background_spawn(crate::guard::task_or_default(async move {
                        Some(context_fix::skill_scopes(&names, &cwd))
                    }))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    if let Some(ask) = &mut v.fix_ask
                        && ask.fix == fix
                        && ask.project == project
                    {
                        // A failed lookup still lets the fix go ahead,
                        // without the scope summary.
                        ask.scopes = Some(scopes.unwrap_or_default());
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.fix_error = None;
        self.fix_ask = Some(ask);
        cx.notify();
    }

    /// Undoes the applied fix `id`.
    fn undo_fix(&mut self, id: String, cx: &mut Context<Self>) {
        let job = FixJob::Undo(id.clone());
        self.run_fix(job, move || context_fix::undo(&id), cx);
    }

    /// What the shell knows: session titles and where its projects live.
    pub fn set_context(
        &mut self,
        titles: HashMap<String, String>,
        mut projects: Vec<(PathBuf, String)>,
        cx: &mut Context<Self>,
    ) {
        projects.sort_by_key(|p| std::cmp::Reverse(p.0.as_os_str().len()));
        if titles != self.titles || projects != self.projects {
            if projects != self.projects {
                self.projects_rev += 1;
            }
            self.titles = titles;
            self.projects = projects;
            cx.notify();
        }
    }

    pub fn is_shown(&self) -> bool {
        self.shown.load(Ordering::Relaxed)
    }

    /// The shell says whether this tab is on screen in a window in front.
    /// Named seats are read only while it is: a read sends the seat a
    /// message. Coming back, the logs are read again unless the last read is
    /// more recent than a poll.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        let back = shown && !self.is_shown();
        self.shown.store(shown, Ordering::Relaxed);
        if back && self.scanned.is_none_or(|at| at.elapsed() >= POLL) {
            self.rescan(false, cx);
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    /// The Factory account, once the shell shares it: Droid's plan usage joins
    /// the tab next to Claude's.
    pub fn set_account(&mut self, account: Entity<Account>, cx: &mut Context<Self>) {
        if self.account.is_some() {
            return;
        }
        account.update(cx, |a, cx| a.refresh_if_stale(Duration::from_secs(60), cx));
        self._account_subs = vec![
            cx.observe(&account, |_, _, cx| cx.notify()),
            cx.subscribe(&account, |this: &mut Self, _, ev, cx| {
                if let AccountEvent::Connected = ev {
                    this.factory_key.update(cx, |i, cx| i.set_text("", cx));
                }
            }),
        ];
        self.account = Some(account);
    }

    /// Checks the typed Factory API key and keeps it in the keyring.
    fn connect_factory(&mut self, cx: &mut Context<Self>) {
        let Some(account) = self.account.clone() else {
            return;
        };
        let key = self.factory_key.read(cx).text().to_string();
        if key.trim().is_empty() || account.read(cx).busy() {
            return;
        }
        account.update(cx, |a, cx| a.connect(key, cx));
    }

    fn project_of(&self, cwd: &Path) -> String {
        project_name(&self.projects, cwd)
    }

    /// The summary the page shows. When the records, the range, the agent
    /// filter, the projects or the day changed, a new one is added up off
    /// the main thread. Until it is done the page shows the last one if it
    /// was for the same range and agent filter; `None` (the loading notice)
    /// otherwise.
    fn summary(&mut self, cx: &mut Context<Self>) -> Option<Rc<Summary>> {
        let records = self.records.data.clone()?;
        let now = now();
        let key = SummaryKey {
            records: self.records_rev,
            projects: self.projects_rev,
            range: self.range,
            agent: self.agent_filter,
            today: day_start(now),
        };
        if self.summary.wants(key) {
            let projects = self.projects.clone();
            // Replacing the task drops the one for inputs that are gone.
            self.summary_task = Some(cx.spawn(async move |this, cx| {
                let summary = cx
                    .background_spawn(crate::guard::task(async move {
                        Some(Summary::of(&records, key.range, now, key.agent, |p| {
                            project_name(&projects, p)
                        }))
                    }))
                    .await;
                if let Some(summary) = summary {
                    this.update(cx, |v, cx| {
                        v.summary.put(key, summary);
                        cx.notify();
                    })
                    .ok();
                }
            }));
        }
        self.summary.shown(key)
    }

    // ---- plan limits -----------------------------------------------------------

    /// Claude's limits: one line per active window, the idle ones folded into
    /// a single line, or the sign-in prompt.
    fn claude_limits(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = match (&self.plan, &self.access) {
            (Some(p), Some(a)) if !p.plan_label().is_empty() => t!(
                "usage-claude-plan-runs-on",
                plan = p.plan_label(),
                access = a.label()
            )
            .to_string(),
            (Some(p), None) => p.plan_label(),
            (_, Some(a)) => a.label(),
            (None, None) => String::new(),
        };
        let at = now();
        let body = match &self.plan {
            Some(plan) => {
                let mut rows = div().flex().flex_col().gap(crate::ui::sp(8.));
                let mut idle = Vec::new();
                for w in &plan.windows {
                    if w.active || w.percent > 0 {
                        rows = rows.child(ui::limit_line(
                            &window_label(&w.label),
                            w.percent as f32,
                            w.reset_text(at),
                        ));
                    } else {
                        idle.push(window_label(&w.label).to_string());
                    }
                }
                if let Some(spend) = &plan.spend
                    && (spend.used > 0. || spend.limit.is_some())
                {
                    let detail = match spend.limit {
                        Some(limit) => t!(
                            "usage-extra-of",
                            limit = fmt_cost(limit, &spend.currency, false)
                        )
                        .to_string(),
                        None => t!(
                            "usage-extra-this-month",
                            spent = fmt_cost(spend.used, &spend.currency, false)
                        )
                        .to_string(),
                    };
                    rows = rows.child(ui::limit_line(
                        &t!("usage-extra-usage"),
                        spend.percent as f32,
                        Some(detail),
                    ));
                }
                rows.children(idle_line(&idle))
            }
            None if self.access.is_some() => connect_hint(
                "usage-claude-sign-in",
                &t!("usage-claude-no-plan"),
                &t!("usage-sign-in"),
                UsageEvent::ClaudeSignIn,
                cx,
            ),
            None => connect_hint(
                "usage-claude-sign-in",
                &t!("usage-claude-sign-in-hint"),
                &t!("usage-sign-in"),
                UsageEvent::ClaudeSignIn,
                cx,
            ),
        };
        limits_block(
            AgentKind::Claude,
            // l10n: a product name.
            "Claude Code",
            (!label.is_empty()).then(|| label.into_any_element()),
            body,
        )
    }

    /// Runs one of the proxy's controls off the UI thread: `busy` labels it
    /// meanwhile, and what `job` reads is what the tab shows after.
    fn proxy_job(
        &mut self,
        busy: &'static str,
        job: impl FnOnce() -> anyhow::Result<Option<cliproxy::Proxy>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.proxy_busy.is_some() {
            return;
        }
        self.proxy_busy = Some(busy);
        self.proxy_jobs += 1;
        self.proxy_note = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn(crate::guard::task(async move { job() }))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.proxy_busy = None;
                // A poll that began while this ran may have read before it
                // wrote: count the end too, so that poll's result is dropped.
                v.proxy_jobs += 1;
                match got {
                    Ok(proxy) => {
                        v.proxy = proxy;
                        v.proxy_key_open = false;
                        v.proxy_address_open = false;
                        v.proxy_key.update(cx, |i, cx| i.set_text("", cx));
                        v.proxy_address.update(cx, |i, cx| i.set_text("", cx));
                        // The phone's Usage screen shows the proxy's accounts too.
                        cx.emit(UsageEvent::PlanUpdated);
                    }
                    Err(e) => v.proxy_note = Some(format!("{e:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the address form or the key field. The key field is shared, and
    /// a key typed for one proxy must not be saved for another, so it starts
    /// empty whenever the form changes.
    fn open_proxy_form(&mut self, address: bool, cx: &mut Context<Self>) {
        if self.proxy_address_open != address {
            self.proxy_key.update(cx, |i, cx| i.set_text("", cx));
        }
        self.proxy_address_open = address;
        self.proxy_key_open = !address;
        cx.notify();
    }

    /// Saves the typed management key and reads the proxy's accounts with it.
    fn save_proxy_key(&mut self, cx: &mut Context<Self>) {
        let key = self.proxy_key.read(cx).text().trim().to_string();
        // The proxy on screen when the key was typed is the one it is for.
        let Some(base) = self.proxy.as_ref().map(|p| p.base.clone()) else {
            return;
        };
        if key.is_empty() {
            return;
        }
        self.proxy_job(
            "Checking…",
            move || {
                cliproxy::save_key(&key, &base)?;
                Ok(cliproxy::refresh(true))
            },
            cx,
        );
    }

    /// Saves the typed address, and the key typed with it, then reads.
    fn save_proxy_address(&mut self, cx: &mut Context<Self>) {
        let address = self.proxy_address.read(cx).text().trim().to_string();
        let key = self.proxy_key.read(cx).text().trim().to_string();
        self.proxy_job(
            "Checking…",
            move || {
                let base = cliproxy::save_address(&address)?;
                if !key.is_empty() {
                    cliproxy::save_key(&key, &base)?;
                }
                Ok(cliproxy::refresh(true))
            },
            cx,
        );
    }

    /// The claude.ai and ChatGPT accounts behind CLIProxyAPI, with how the
    /// pool is doing, each account's health and windows, and the controls for
    /// the key and address. Without a proxy, a quiet way to add one.
    fn proxy_limits(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(proxy) = self.proxy.as_ref() else {
            if !self.proxy_address_open {
                return Some(
                    div()
                        .flex()
                        .child(
                            ui::button(
                                "usage-cliproxy-add",
                                t!("usage-proxy-add"),
                                ButtonKind::Ghost,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_proxy_form(true, cx);
                            })),
                        )
                        .into_any_element(),
                );
            }
            let rows = div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(10.))
                .child(proxy_note(
                    t!("usage-proxy-add-hint").to_string(),
                    theme::text_subtle(),
                ))
                .when_some(self.proxy_note.as_ref(), |d, note| {
                    d.child(proxy_note(
                        crate::redact::text(note).into_owned(),
                        theme::error().into(),
                    ))
                })
                .child(self.proxy_address_form(cx));
            return Some(limits_block(AgentKind::Claude, "CLIProxyAPI", None, rows));
        };
        let at = now();
        let mut rows = div().flex().flex_col().gap(crate::ui::sp(14.));
        let mut providers: Vec<cliproxy::Provider> =
            proxy.accounts.iter().map(|a| a.provider).collect();
        providers.dedup();
        let several = providers.len() > 1;
        for provider in providers {
            let mut group = div().flex().flex_col().gap(crate::ui::sp(12.));
            if several {
                let kind = match provider {
                    cliproxy::Provider::Claude => AgentKind::Claude,
                    cliproxy::Provider::Codex => AgentKind::Codex,
                };
                group = group.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .child(kind.icon(12.))
                        .child(
                            div()
                                .ty(Type::Label)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::content())
                                .child(provider.name()),
                        ),
                );
            }
            if let Some(summary) = cliproxy::summary(&proxy.accounts, provider, at) {
                group = group.child(proxy_note(summary, theme::text_subtle()));
            }
            for a in proxy.accounts.iter().filter(|a| a.provider == provider) {
                group = group.child(proxy_account(a, at));
            }
            rows = rows.child(group);
        }
        let host = crate::redact::value(proxy.host()).to_string();
        if let Some(e) = &proxy.error {
            rows = rows.child(proxy_note(
                crate::redact::text(e).into_owned(),
                theme::error().into(),
            ));
        } else if proxy.has_key && proxy.accounts.is_empty() && proxy.at > 0 {
            rows = rows.child(proxy_note(
                t!("usage-proxy-no-accounts").to_string(),
                theme::text_subtle(),
            ));
        }
        if let Some(note) = &self.proxy_note {
            rows = rows.child(proxy_note(
                crate::redact::text(note).into_owned(),
                theme::error().into(),
            ));
        }
        let busy = self.proxy_busy;
        if self.proxy_address_open {
            rows = rows.child(self.proxy_address_form(cx));
        } else if !proxy.has_key
            || proxy.key_refused()
            || self.proxy_key_open
            || (proxy.accounts.is_empty() && proxy.error.is_some())
        {
            if !proxy.has_key {
                let text = if proxy.typed {
                    t!("usage-proxy-typed-needs-key", host = host.as_str())
                } else {
                    t!("usage-proxy-found-needs-key", host = host.as_str())
                };
                rows = rows.child(proxy_note(text.to_string(), theme::text_subtle()));
            }
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(ui::field().flex_1().min_w_0().child(self.proxy_key.clone()))
                    .child(
                        ui::button(
                            "usage-cliproxy-key",
                            busy.unwrap_or("Save"),
                            ButtonKind::Outline,
                            busy.is_none(),
                        )
                        .when(busy.is_none(), |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.save_proxy_key(cx)))
                        }),
                    ),
            );
        }
        rows = rows.child(self.proxy_controls(proxy, at, cx));
        Some(limits_block(
            AgentKind::Claude,
            "CLIProxyAPI",
            Some(host.into_any_element()),
            rows,
        ))
    }

    /// The address and key fields, with Save and Cancel.
    fn proxy_address_form(&self, cx: &mut Context<Self>) -> gpui::Div {
        let busy = self.proxy_busy;
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(ui::field().child(self.proxy_address.clone()))
            .child(ui::field().child(self.proxy_key.clone()))
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(8.))
                    .child(
                        ui::button(
                            "usage-cliproxy-address-save",
                            busy.unwrap_or("Save"),
                            ButtonKind::Outline,
                            busy.is_none(),
                        )
                        .when(busy.is_none(), |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.save_proxy_address(cx)))
                        }),
                    )
                    .child(
                        ui::button(
                            "usage-cliproxy-address-cancel",
                            "Cancel",
                            ButtonKind::Ghost,
                            busy.is_none(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.proxy_address_open = false;
                            this.proxy_note = None;
                            this.proxy_key.update(cx, |i, cx| i.set_text("", cx));
                            cx.notify();
                        })),
                    ),
            )
    }

    /// When the accounts were read, and Refresh, Change key, Forget key and
    /// the address controls.
    fn proxy_controls(
        &self,
        proxy: &cliproxy::Proxy,
        at: u64,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let idle = self.proxy_busy.is_none();
        let ghost =
            |id: &'static str, label: SharedString| ui::button(id, label, ButtonKind::Ghost, idle);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(4.))
            .when(proxy.has_key && proxy.at > 0, |d| {
                d.child(
                    div()
                        .mr(crate::ui::sp(4.))
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(match self.proxy_busy {
                            Some("Reading…") => "Reading…".to_string(),
                            _ => format!("Read {}", crate::account::ago(proxy.at, at)),
                        }),
                )
            })
            .when(proxy.has_key && !proxy.key_refused(), |d| {
                d.child(
                    ghost("usage-cliproxy-refresh", t!("usage-proxy-refresh")).when(idle, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.proxy_job("Reading…", || Ok(cliproxy::refresh(true)), cx);
                        }))
                    }),
                )
            })
            .when(
                proxy.has_key && !proxy.key_refused() && !self.proxy_key_open,
                |d| {
                    d.child(
                        ghost("usage-cliproxy-change-key", t!("usage-proxy-change-key")).on_click(
                            cx.listener(|this, _, _, cx| this.open_proxy_form(false, cx)),
                        ),
                    )
                },
            )
            .when(self.proxy_key_open, |d| {
                d.child(
                    ghost("usage-cliproxy-cancel-key", t!("usage-proxy-cancel")).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.proxy_key_open = false;
                            this.proxy_key.update(cx, |i, cx| i.set_text("", cx));
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(proxy.has_key, |d| {
                d.child(
                    ghost("usage-cliproxy-forget-key", t!("usage-proxy-forget-key")).when(
                        idle,
                        |b| {
                            b.on_click(cx.listener(|this, _, _, cx| {
                                this.proxy_job(
                                    "Forgetting…",
                                    || {
                                        cliproxy::forget_key()?;
                                        Ok(cliproxy::refresh(false))
                                    },
                                    cx,
                                );
                            }))
                        },
                    ),
                )
            })
            .when(!self.proxy_address_open, |d| {
                d.child(
                    ghost(
                        "usage-cliproxy-change-address",
                        t!("usage-proxy-change-address"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.open_proxy_form(true, cx))),
                )
            })
            .when(proxy.typed, |d| {
                d.child(
                    ghost(
                        "usage-cliproxy-forget-address",
                        t!("usage-proxy-forget-address"),
                    )
                    .when(idle, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.proxy_job(
                                "Forgetting…",
                                || {
                                    cliproxy::forget_address()?;
                                    Ok(cliproxy::refresh(false))
                                },
                                cx,
                            );
                        }))
                    }),
                )
            })
    }

    /// A second seat's windows: only some builds read one.
    #[cfg(not(feature = "coderlabs"))]
    fn borrowed_limits(&self) -> Option<AnyElement> {
        None
    }

    /// The borrowed seat's windows: another account's long-lived token (the
    /// lab's, a teammate's), which only answers with rate-limit headers.
    #[cfg(feature = "coderlabs")]
    fn borrowed_limits(&self) -> Option<AnyElement> {
        let b = self.borrowed.as_ref()?;
        let at = now();
        let mut rows = div().flex().flex_col().gap(crate::ui::sp(8.));
        for w in &b.windows {
            rows = rows.child(ui::limit_line(&w.label, w.percent as f32, w.reset_text(at)));
        }
        let name = if plan::active_is_borrowed() {
            "Borrowed seat · in use"
        } else {
            "Borrowed seat"
        };
        Some(limits_block(AgentKind::Claude, name, None, rows))
    }

    /// Every Claude seat with its 5-hour and weekly windows and the live
    /// sessions on it, once a named seat is saved (`arakun seat add`). Says so
    /// when sessions can't get a seat each.
    fn seat_limits(&self) -> Option<AnyElement> {
        let info = &self.seats;
        if info.seats.named.is_empty() {
            return None;
        }
        let at = now();
        let mut rows = div().flex().flex_col().gap(crate::ui::sp(14.));
        if let Some(blocked) = &info.blocked {
            rows = rows.child(
                div()
                    .ty(Type::Label)
                    .line_height(px(17.))
                    .text_color(theme::warn())
                    .child(blocked.notice()),
            );
        }
        let mut list: Vec<(&str, Option<&PlanUsage>, Option<&str>)> = Vec::new();
        if info.own {
            list.push((seats::OWN, info.seats.own.as_ref(), None));
        }
        if info.borrowed {
            list.push((seats::BORROWED, info.seats.borrowed.as_ref(), None));
        }
        for s in &info.seats.named {
            list.push((&s.name, s.usage.as_ref(), s.error.as_deref()));
        }
        for (id, usage, error) in list {
            let live = info.live.get(id).copied().unwrap_or(0);
            let name = match id {
                seats::OWN | seats::BORROWED => seats::label(id),
                name => crate::redact::value(name),
            };
            let mut seat = div()
                .id(gpui::SharedString::from(format!("usage-seat-{id}")))
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .ty(Type::Label)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .ty(Type::Caption)
                                .text_color(if live > 0 {
                                    theme::text_muted()
                                } else {
                                    theme::text_faint()
                                })
                                .child(t!("usage-seat-live-sessions", count = live)),
                        ),
                );
            let windows: Vec<_> = usage
                .map(|u| {
                    [u.five_hour_window(), u.weekly()]
                        .into_iter()
                        .flatten()
                        .collect()
                })
                .unwrap_or_default();
            for w in &windows {
                seat = seat.child(ui::limit_line(
                    &window_label(&w.label),
                    w.percent as f32,
                    w.reset_text(at),
                ));
            }
            let quiet = match (windows.is_empty(), error) {
                (true, Some(e)) => Some((
                    t!("usage-seat-read-failed", error = crate::redact::text(e)).to_string(),
                    theme::error(),
                )),
                (true, None) => Some((
                    t!("usage-seat-not-read").to_string(),
                    theme::text_subtle().into(),
                )),
                // The windows above are the last good read; say why this one
                // failed, or a refused seat would look like any other.
                (false, Some(e)) => Some((
                    t!("usage-seat-refresh-failed", error = crate::redact::text(e)).to_string(),
                    theme::error(),
                )),
                (false, None) => None,
            };
            if let Some((text, color)) = quiet {
                seat = seat.child(div().ty(Type::Label).text_color(color).child(text));
            }
            rows = rows.child(seat);
        }
        let total: usize = info.live.values().sum();
        Some(limits_block(
            AgentKind::Claude,
            &t!("usage-seats-title"),
            (total > 0).then(|| t!("usage-seats-live", count = total).into_any_element()),
            rows,
        ))
    }

    /// OpenCode Go's limits: its three windows, each with the endpoint's
    /// status when it isn't "ok". Nothing without a Go key.
    fn opencode_limits(&self) -> Option<AnyElement> {
        let go = self.go.as_ref()?;
        let at = now();
        let mut rows = div().flex().flex_col().gap(crate::ui::sp(8.));
        for w in &go.windows {
            let detail = [
                opencode_plan::status(w).map(str::to_string),
                w.reset_text(at),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
            rows = rows.child(ui::limit_line(
                &window_label(&w.label),
                w.percent as f32,
                (!detail.is_empty()).then(|| detail.join(" · ")),
            ));
        }
        if go.windows.is_empty() {
            rows = rows.child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!("usage-go-no-windows")),
            );
        }
        // l10n: a product name.
        Some(limits_block(AgentKind::OpenCode, "OpenCode Go", None, rows))
    }

    /// Devin's quota windows, as `/usage` in the devin CLI shows them.
    /// Nothing when signed out or on a plan billed without a quota.
    fn devin_limits(&self) -> Option<AnyElement> {
        let devin = self.devin.as_ref()?;
        let at = now();
        let mut rows = div().flex().flex_col().gap(crate::ui::sp(8.));
        for w in &devin.windows {
            rows = rows.child(ui::limit_line(
                &window_label(&w.label),
                w.percent as f32,
                w.reset_text(at),
            ));
        }
        let name = match devin.subscription.as_str() {
            "" => "Devin".to_string(),
            plan => format!("Devin · {plan}"),
        };
        Some(limits_block(AgentKind::Devin, &name, None, rows))
    }

    /// Droid's limits: the pool in use in full, the other one in a line, or
    /// the form that connects a Factory API key.
    fn droid_limits(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(account) = self
            .account
            .as_ref()
            .map(|a| a.read(cx))
            .filter(|a| a.connected())
        else {
            return limits_block(AgentKind::Droid, "Droid", None, self.factory_form(cx));
        };
        let at = now();
        let body = match account.limits() {
            Some(limits) => {
                let mode = limits.mode(at);
                let core_first = mode == UsageMode::DroidCore && limits.core.is_some();
                let (main, other) = if core_first {
                    (
                        limits.core.as_ref().map(|p| ("Core", p)),
                        limits.standard.as_ref().map(|p| ("Standard", p)),
                    )
                } else {
                    (
                        limits.standard.as_ref().map(|p| ("Standard", p)),
                        limits.core.as_ref().map(|p| ("Core", p)),
                    )
                };
                let mut col = div().flex().flex_col().gap(crate::ui::sp(8.));
                let mut idle = Vec::new();
                if let Some((name, pool)) = main {
                    for (label, b) in pool.buckets() {
                        if b.active(at) {
                            col = col.child(ui::limit_line(
                                &format!("{name} · {label}"),
                                b.current(at),
                                Some(usage_card::reset_label(&b, at)),
                            ));
                        } else {
                            idle.push(format!("{name} · {label}"));
                        }
                    }
                }
                // The pool not in use: its fullest window, in one line.
                if let Some((name, pool)) = other {
                    let fullest = pool
                        .buckets()
                        .into_iter()
                        .filter(|(_, b)| b.active(at))
                        .max_by(|a, b| a.1.used_percent.total_cmp(&b.1.used_percent));
                    if let Some((label, b)) = fullest {
                        col = col.child(ui::limit_line(
                            &format!("{name} · {label}"),
                            b.current(at),
                            Some(usage_card::reset_label(&b, at)),
                        ));
                    }
                }
                if limits.extra_usage_cents > 0 {
                    col = col.child(
                        div()
                            .flex()
                            .ty(Type::Label)
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(theme::text_subtle())
                                    .child(t!("usage-droid-extra-balance")),
                            )
                            .child(format!("${:.2}", limits.extra_usage_cents as f64 / 100.)),
                    );
                }
                col.children(idle_line(&idle)).child(
                    div()
                        .ty(Type::Caption)
                        .line_height(px(16.))
                        .text_color(match mode {
                            UsageMode::Blocked => theme::danger().into(),
                            UsageMode::Standard => theme::text_subtle(),
                            _ => theme::warn().into(),
                        })
                        .child(limits.summary(at)),
                )
            }
            None => div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(match account.error() {
                    Some(e) => e.to_string(),
                    None => t!("usage-reading").to_string(),
                }),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(10.))
            .child(body)
            .child(self.factory_controls(account, at, cx));
        limits_block(AgentKind::Droid, "Droid", None, body)
    }

    /// Without a key: where to get one, and the field to paste it in.
    fn factory_form(&self, cx: &Context<Self>) -> gpui::Div {
        let account = self.account.as_ref().map(|a| a.read(cx));
        let busy = account.is_some_and(Account::busy);
        let error = account.and_then(|a| a.error().cloned());
        let hint = |text: SharedString| {
            div()
                .ty(Type::Caption)
                .line_height(px(17.))
                .text_color(theme::text_subtle())
                .child(text)
        };
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(10.))
            .child(hint(t!("usage-droid-connect-hint")))
            .child(hint(t!("usage-droid-key-hint")))
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(8.))
                    .child(ui::field().flex_1().child(self.factory_key.clone()))
                    .child(
                        ui::button(
                            "usage-droid-connect",
                            if busy { "Checking…" } else { "Connect" },
                            ButtonKind::Outline,
                            !busy,
                        )
                        .when(!busy, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.connect_factory(cx)))
                        }),
                    ),
            )
            .children(error.map(|e| proxy_note(e.to_string(), theme::danger().into())))
            .child(
                div().flex().child(
                    ui::button_with(
                        "usage-droid-keys",
                        Some("link-square02"),
                        t!("usage-droid-open-keys"),
                        ButtonKind::Ghost,
                        true,
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(UsageEvent::OpenUrl(account::API_KEYS_URL.into()))
                    })),
                ),
            )
    }

    /// Where the key comes from and when usage was read, with Refresh,
    /// Disconnect and Factory's own usage page.
    fn factory_controls(&self, account: &Account, at: u64, cx: &Context<Self>) -> gpui::Div {
        let busy = account.busy();
        let source = account.key_source();
        let read = match (source, account.fetched_at()) {
            (_, None) => None,
            (Some(KeySource::Env), Some(t)) => {
                Some(t!("usage-droid-read-env", ago = account::ago(t, at)).to_string())
            }
            (Some(KeySource::Droid), Some(t)) => {
                Some(t!("usage-droid-read-login", ago = account::ago(t, at)).to_string())
            }
            (_, Some(t)) => Some(t!("usage-droid-read", ago = account::ago(t, at)).to_string()),
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(4.))
            .children(read.map(|r| {
                div()
                    .mr(crate::ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(r)
            }))
            .child(
                ui::button("usage-droid-refresh", "Refresh", ButtonKind::Ghost, !busy)
                    .when(busy, |d| d.child(ui::spinner(11., theme::mix(0.6))))
                    .when(!busy, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            if let Some(a) = &this.account {
                                a.update(cx, |a, cx| a.refresh(cx));
                            }
                        }))
                    }),
            )
            .when(source == Some(KeySource::Keyring), |d| {
                d.child(
                    ui::button(
                        "usage-droid-disconnect",
                        "Disconnect",
                        ButtonKind::Ghost,
                        !busy,
                    )
                    .when(!busy, |b| {
                        b.on_click(cx.listener(|this, _, window, cx| {
                            if let Some(a) = &this.account {
                                a.update(cx, |a, cx| a.disconnect(cx));
                            }
                            window.focus(&this.factory_key.focus_handle(cx), cx);
                        }))
                    }),
                )
            })
            .child(
                ui::button_with(
                    "usage-droid-page",
                    Some("link-square02"),
                    t!("usage-droid-page"),
                    ButtonKind::Ghost,
                    true,
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(UsageEvent::OpenUrl(account::USAGE_URL.into()))
                })),
            )
    }

    // ---- breakdown ---------------------------------------------------------------

    /// Rows of the breakdown table: (icon, name, tally).
    fn breakdown_rows(&self, s: &Summary) -> Vec<(Option<AgentKind>, String, Tally)> {
        match self.group {
            Group::Model => s
                .models
                .iter()
                .map(|((agent, model), t)| (Some(*agent), model_name(model), t.clone()))
                .collect(),
            Group::Project => s
                .projects
                .iter()
                .map(|(p, t)| (None, p.clone(), t.clone()))
                .collect(),
            Group::Session => s
                .sessions_top
                .iter()
                .map(|((agent, id), (cwd, title), t)| {
                    let own = (!title.is_empty()).then(|| title.clone());
                    let name = self
                        .titles
                        .get(id)
                        .filter(|n| !n.is_empty())
                        .cloned()
                        .or(own)
                        .unwrap_or_else(|| {
                            let project = if cwd.as_os_str().is_empty() {
                                "session".to_string()
                            } else {
                                self.project_of(cwd)
                            };
                            format!("{project} · {}", id.get(..8).unwrap_or(id))
                        });
                    (Some(*agent), name, t.clone())
                })
                .collect(),
            Group::Day => s
                .days
                .iter()
                .rev()
                .filter(|(_, by)| !by.is_empty())
                .map(|(day, by)| {
                    let mut t = Tally::default();
                    for a in by.values() {
                        merge(&mut t, a);
                    }
                    (None, long_date(*day), t)
                })
                .collect(),
        }
    }

    // ---- chart -----------------------------------------------------------------------

    /// Hands the range's days to the chart: one series per agent, the day's
    /// name, and what the other measure says about it.
    fn feed_chart(&self, s: &Summary, cx: &mut Context<Self>) {
        let measure = self.measure;
        let series = s
            .agents
            .iter()
            .map(|(agent, _)| ui::Series {
                name: agent.label().into(),
                color: agent_color(*agent),
                values: s
                    .days
                    .iter()
                    .map(|(_, by)| by.get(agent).map_or(0., |t| t.value(measure)))
                    .collect(),
            })
            .collect();
        let labels = s.days.iter().map(|(d, _)| long_date(*d).into()).collect();
        let notes = s
            .days
            .iter()
            .map(|(_, by)| {
                let mut t = Tally::default();
                for a in by.values() {
                    merge(&mut t, a);
                }
                Some(match measure {
                    _ if t.tokens == 0 => t!("usage-chart-no-usage"),
                    Measure::Cost if t.credits > 0 => t!(
                        "usage-chart-tokens-credits",
                        tokens = count(t.tokens),
                        credits = count(t.credits)
                    ),
                    Measure::Cost => t!("usage-chart-tokens", tokens = count(t.tokens)),
                    Measure::Tokens => t!("usage-chart-api-prices", cost = usd(t.cost)),
                })
            })
            .collect();
        let n = s.days.len();
        let ticks = if n > 0 {
            vec![
                short_date(s.days[0].0).into(),
                short_date(s.days[n / 2].0).into(),
                short_date(s.days[n - 1].0).into(),
            ]
        } else {
            Vec::new()
        };
        let (format, axis): (ui::Format, ui::Format) = match measure {
            Measure::Cost => (Rc::new(usd), Rc::new(usd_short)),
            Measure::Tokens => (
                Rc::new(|v| format!("{} tok", count(v as u64))),
                Rc::new(|v| count(v as u64)),
            ),
        };
        self.chart.update(cx, |c, cx| {
            c.set(series, labels, ticks, notes, format, axis, cx)
        });
    }
}

fn merge(into: &mut Tally, t: &Tally) {
    into.cost += t.cost;
    into.tokens += t.tokens;
    into.unpriced += t.unpriced;
    into.input += t.input;
    into.output += t.output;
    into.cache_read += t.cache_read;
    into.cache_write += t.cache_write;
    into.credits += t.credits;
    into.savings += t.savings;
}

/// The project `cwd` belongs to: the first of `projects` (longest path
/// first) that holds it, or else its folder's name.
fn project_name(projects: &[(PathBuf, String)], cwd: &Path) -> String {
    projects
        .iter()
        .find(|(p, _)| cwd.starts_with(p))
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| {
            cwd.file_name().map_or_else(
                || cwd.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ---- formatting ------------------------------------------------------------------

/// "$7,576.97".
fn usd(x: f64) -> String {
    let cents = (x * 100.).round() as u64;
    format!("${}.{:02}", thousands(cents / 100), cents % 100)
}

/// "$800", for the axis.
fn usd_short(x: f64) -> String {
    if x >= 1000. {
        format!("${}k", trim(x / 1000.))
    } else if x >= 10. || x.fract() == 0. {
        format!("${}", thousands(x.round() as u64))
    } else {
        format!("${x:.2}")
    }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn trim(x: f64) -> String {
    let s = if x >= 100. {
        format!("{x:.0}")
    } else if x >= 10. {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    };
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// "4.11B", "181M", "450k".
fn count(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", trim(n as f64 / 1e3)),
        1_000_000..1_000_000_000 => format!("{}M", trim(n as f64 / 1e6)),
        _ => format!("{}B", trim(n as f64 / 1e9)),
    }
}

fn pct(part: f64, whole: f64) -> String {
    if whole <= 0. {
        return "—".into();
    }
    format!("{:.1}%", part * 100. / whole)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// "Oct 25".
pub(crate) fn short_date(t: u64) -> String {
    crate::platform::local_time(t)
        .map(|l| format!("{} {}", MONTHS[l.month.clamp(0, 11) as usize], l.day))
        .unwrap_or_default()
}

/// "Sat, Oct 25".
fn long_date(t: u64) -> String {
    crate::platform::local_time(t)
        .map(|l| {
            format!(
                "{}, {} {}",
                WEEKDAYS[l.wday.clamp(0, 6) as usize],
                MONTHS[l.month.clamp(0, 11) as usize],
                l.day
            )
        })
        .unwrap_or_default()
}

/// How a model reads in the table: `claude-haiku-4-5-20251001` → `Haiku 4.5`,
/// `kimi-k3` → `Kimi K3`; ids of other shapes stay as they are.
fn model_name(id: &str) -> String {
    let id = match id.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => id,
    };
    let cap = |w: &str| {
        let mut c = w.chars();
        c.next()
            .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
    };
    if let Some(rest) = id.strip_prefix("claude-") {
        let mut parts = rest.split('-');
        let family = parts.next().map(cap).unwrap_or_default();
        let version: Vec<&str> = parts.collect();
        if !version.is_empty()
            && version
                .iter()
                .all(|p| p.bytes().all(|b| b.is_ascii_digit()))
        {
            return format!("{family} {}", version.join("."));
        }
    }
    if let Some((name, rest)) = id.split_once('-')
        && !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphabetic())
        && !rest.contains('-')
        && name != "gpt"
    {
        return format!("{} {}", cap(name), rest.to_uppercase());
    }
    id.to_string()
}

/// Which hue each agent's series and share bar wear: Anthropic's clay for
/// Claude Code, a quiet light gray for Droid. Darker grays keep Grok Build,
/// Antigravity, Devin, OpenCode and Codex apart.
fn agent_color(agent: AgentKind) -> Hsla {
    match agent {
        AgentKind::Claude => gpui::rgb(0xd97757).into(),
        AgentKind::Droid => theme::mix(0.72),
        AgentKind::OpenCode => theme::mix(0.45),
        AgentKind::Codex => theme::mix(0.3),
        AgentKind::Devin => theme::mix(0.2),
        AgentKind::GrokBuild => theme::mix(0.58),
        AgentKind::Antigravity => theme::mix(0.38),
        AgentKind::WorkersAi => gpui::rgb(0xf38020).into(),
        AgentKind::Registry(_) | AgentKind::Unknown(_) => theme::mix(0.52),
    }
}

// ---- pieces ------------------------------------------------------------------------

/// One agent in the hero: name and amount, its share as a bar, and the detail.
fn agent_share(agent: AgentKind, t: &Tally, total: &Tally) -> AnyElement {
    let by_cost = total.cost > 0.;
    let share = if by_cost {
        t.cost / total.cost
    } else {
        t.tokens as f64 / total.tokens.max(1) as f64
    };
    let mut detail = vec![
        format!(
            "{} of {}",
            pct(share, 1.),
            if by_cost { "cost" } else { "tokens" }
        ),
        format!("{} tokens", count(t.tokens)),
    ];
    if t.credits > 0 {
        detail.push(format!("{} credits", count(t.credits)));
    }
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(7.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .ty(Type::Body)
                .child(agent.icon(15.))
                .child(
                    div()
                        .flex_1()
                        .text_color(theme::content())
                        .child(agent.label()),
                )
                .child(div().text_color(theme::content()).child(if by_cost {
                    usd(t.cost)
                } else {
                    count(t.tokens)
                })),
        )
        .child(
            div()
                .h(px(4.))
                .rounded_full()
                .bg(theme::fill_hover())
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(agent_color(agent))
                        .w(relative((share as f32).clamp(0., 1.)))
                        .when(share > 0., |d| d.min_w(px(4.))),
                ),
        )
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(detail.join(" · ")),
        )
        .into_any_element()
}

/// One cell of the stat strip.
/// One cell of the stat strip: the kit's stat and the range's trend beside it.
fn stat(label: &str, value: String, sub: String, trend: Vec<f64>, last: bool) -> AnyElement {
    let moving = trend.iter().filter(|v| **v > 0.).count() >= 2;
    div()
        .flex_1()
        .min_w(px(160.))
        .flex()
        .items_end()
        .justify_between()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(16.))
        .py(crate::ui::sp(14.))
        .when(!last, |d| {
            d.border_r_1().border_color(theme::border_subtle())
        })
        .child(ui::stat(label, value, sub))
        .when(moving, |d| {
            d.child(ui::sparkline(trend, theme::accent(), 56., 24.))
        })
        .into_any_element()
}

/// A plan's block in the limits column: brand, name, plan badge, its rows.
fn limits_block(
    agent: AgentKind,
    title: &str,
    right: Option<AnyElement>,
    body: gpui::Div,
) -> AnyElement {
    div()
        .id(gpui::SharedString::from(format!(
            "limits-{agent:?}-{title}"
        )))
        .flex()
        .flex_col()
        .gap(crate::ui::sp(14.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .child(agent.icon(14.))
                .child(
                    div()
                        .flex_1()
                        .ty(Type::Body)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::content())
                        .child(title.to_string()),
                )
                .children(right.map(|r| {
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(r)
                })),
        )
        .child(body)
        .into_any_element()
}

/// A provider that is not connected yet: what it would show, and the button.
fn connect_hint(
    id: &'static str,
    hint: &str,
    button: &str,
    event: UsageEvent,
    cx: &mut Context<UsageView>,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(crate::ui::sp(10.))
        .child(
            div()
                .ty(Type::Caption)
                .line_height(px(17.))
                .text_color(theme::text_subtle())
                .child(hint.to_string()),
        )
        .child(
            ui::button(id, button, ButtonKind::Outline, true)
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(event.clone()))),
        )
}

/// A plan window's name in the reader's language. Core keeps the English
/// names ("Weekly limit") because other code matches on them, so the known
/// ones are translated here, as they are drawn; any other name shows as given.
pub(crate) fn window_label(label: &str) -> SharedString {
    match label {
        "5-hour limit" => t!("usage-window-five-hour"), // l10n: core's name, matched
        "Weekly limit" => t!("usage-window-weekly"),    // l10n: core's name, matched
        "Daily limit" => t!("usage-window-daily"),      // l10n: core's name, matched
        "Monthly limit" => t!("usage-window-monthly"),  // l10n: core's name, matched
        _ => {
            // A model's own window: "Weekly · Opus", "5-hour · GPT-5.3-Codex-Spark".
            if let Some(model) = label.strip_prefix("Weekly · ") {
                t!("usage-window-weekly-model", model = model)
            } else if let Some(model) = label.strip_prefix("5-hour · ") {
                t!("usage-window-five-hour-model", model = model)
            } else {
                SharedString::from(label.to_string())
            }
        }
    }
}

/// The windows that are not running, folded into one quiet line.
fn idle_line(labels: &[String]) -> Option<AnyElement> {
    (!labels.is_empty()).then(|| {
        div()
            .ty(Type::Caption)
            .text_color(theme::text_faint())
            .child(t!("usage-not-active", windows = labels.join(", ")))
            .into_any_element()
    })
}

/// A line of small text in the proxy's block.
fn proxy_note(text: String, color: Hsla) -> gpui::Div {
    div()
        .ty(Type::Label)
        .line_height(px(17.))
        .text_color(color)
        .child(text)
}

/// One account behind CLIProxyAPI: its name and plan, whether the proxy
/// routes to it, and its windows.
fn proxy_account(a: &cliproxy::Account, at: u64) -> AnyElement {
    let mut account = div()
        .id(gpui::SharedString::from(format!("usage-proxy-{}", a.name)))
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Label)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child(crate::redact::value(&a.name).to_string()),
                )
                .when(!a.plan.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(cliproxy::plan_name(&a.plan)),
                    )
                }),
        );
    let state = match &a.state {
        cliproxy::State::Ready => None,
        cliproxy::State::Cooling { until, why } => {
            let mut text = match until.and_then(|t| plan::when_text(t, at)) {
                Some(when) => t!("usage-proxy-cooling-until", when = when).to_string(),
                None => t!("usage-proxy-cooling").to_string(),
            };
            if !why.is_empty() {
                text.push_str(&format!(" · {why}"));
            }
            Some((text, theme::warn().into()))
        }
        cliproxy::State::SignIn => Some((
            t!("usage-proxy-signed-out").to_string(),
            theme::error().into(),
        )),
        cliproxy::State::Failing { why } => Some((why.clone(), theme::warn().into())),
    };
    if let Some((text, color)) = state {
        account = account.child(proxy_note(crate::redact::text(&text).into_owned(), color));
    }
    match (&a.usage, &a.error) {
        (Some(u), _) => {
            let mut idle = Vec::new();
            for w in &u.windows {
                if w.active || w.percent > 0 {
                    account = account.child(ui::limit_line(
                        &window_label(&w.label),
                        w.percent as f32,
                        w.reset_text(at),
                    ));
                } else {
                    idle.push(window_label(&w.label).to_string());
                }
            }
            account = account.children(idle_line(&idle));
        }
        (None, Some(e)) => {
            account = account.child(proxy_note(
                crate::redact::text(e).into_owned(),
                theme::text_subtle(),
            ));
        }
        // Signed out: the state line says it all.
        (None, None) if a.state == cliproxy::State::SignIn => {}
        (None, None) => {
            account = account.child(proxy_note(
                t!("usage-proxy-no-windows").to_string(),
                theme::text_subtle(),
            ));
        }
    }
    account.into_any_element()
}

/// The breakdown table: name, cost, share of cost and tokens, in the quiet
/// column rhythm of a ledger.
fn breakdown_table(
    rows: &[(Option<AgentKind>, String, Tally)],
    total: &Tally,
    header: &str,
) -> AnyElement {
    let cell = |w: f32| div().w(px(w)).flex_none().flex().justify_end();
    let mut list = div().flex().flex_col().child(
        div()
            .flex()
            .items_center()
            .h(px(32.))
            .border_b_1()
            .border_color(theme::border())
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .child(div().flex_1().child(header.to_string()))
            .child(cell(96.).child("Cost"))
            .child(cell(72.).child("Share"))
            .child(cell(84.).child("Tokens")),
    );
    for (agent, name, t) in rows {
        let priced = t.cost > 0. || t.unpriced == 0;
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(40.))
                .px(crate::ui::sp(6.))
                .mx(px(-6.))
                .rounded(crate::ui::rad(ui::RADIUS_SM))
                .border_b_1()
                .border_color(theme::border_subtle())
                .hover(|d| d.bg(theme::fill_raised()))
                .ty(Type::Body)
                .children(agent.map(|a| a.icon(13.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::content())
                        .child(name.clone()),
                )
                .child(
                    cell(96.)
                        .text_color(if priced {
                            theme::content()
                        } else {
                            theme::text_faint()
                        })
                        .child(if priced {
                            usd(t.cost)
                        } else if t.credits > 0 {
                            format!("{} credits", count(t.credits))
                        } else {
                            "unpriced".into()
                        }),
                )
                .child(cell(72.).text_color(theme::text_subtle()).child(if priced {
                    pct(t.cost, total.cost)
                } else {
                    "—".into()
                }))
                .child(
                    cell(84.)
                        .text_color(theme::text_subtle())
                        .child(count(t.tokens)),
                ),
        );
    }
    list.into_any_element()
}

impl gpui::Focusable for UsageView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for UsageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = self.summary(cx);
        // The days `Summary::of` takes, so the header follows the range just
        // picked while its summary is still being added up.
        let today = day_start(now());
        let since = today.saturating_sub((self.range.days() - 1) * DAY);
        let dates = t!(
            "usage-date-range",
            from = short_date(since),
            to = short_date(today)
        );

        let mut ranges = ui::segmented();
        for r in [Range::Week, Range::Month, Range::Quarter] {
            ranges = ranges.child(
                ui::segment(
                    ("usage-range", r as usize),
                    None,
                    r.label(),
                    self.range == r,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.range = r;
                    this.rescan_where(cx);
                    cx.notify();
                })),
            );
        }
        let refresh = ui::refresh_control(
            "usage-refresh",
            self.scanning,
            None,
            cx.listener(|this, _, _, cx| this.rescan(true, cx)),
        );
        let header = div()
            .flex()
            .flex_none()
            .items_end()
            .justify_between()
            .gap(crate::ui::sp(16.))
            .px(crate::ui::sp(ui::PAGE_PAD))
            .pt(crate::ui::sp(ui::PAGE_PAD))
            .pb(crate::ui::sp(18.))
            .child(ui::page_title(
                t!("sidebar-view-usage"),
                Some(dates.into_any_element()),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(ranges)
                    .child(refresh),
            );

        let body: AnyElement = match &summary {
            None => ui::loading(t!("usage-loading-history")).into_any_element(),
            Some(s) => self.render_body(s, cx),
        };
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::background())
            .font_sans()
            .text_color(theme::content())
            .child(header)
            .child(
                div()
                    .id("usage-body")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(crate::ui::sp(ui::PAGE_PAD))
                    .pb(crate::ui::sp(32.))
                    .child(body),
            )
    }
}

impl UsageView {
    fn render_body(&self, s: &Summary, cx: &mut Context<Self>) -> AnyElement {
        self.feed_chart(s, cx);
        let total = &s.total;
        // The hero: the range's cost at API prices, how it moved against the
        // days before, and how it splits between the agents.
        let delta = (s.prev_cost > 0.01).then(|| (total.cost - s.prev_cost) / s.prev_cost);
        let per_day = total.cost / s.active_days.max(1) as f64;
        let mut trend = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .ty(Type::Label);
        if let Some(d) = delta {
            let up = d >= 0.;
            trend = trend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(3.))
                    .px(crate::ui::sp(6.))
                    .h(px(20.))
                    .rounded(crate::ui::rad(ui::RADIUS_SM))
                    .bg(theme::fill_hover())
                    .text_color(if up {
                        theme::text_muted()
                    } else {
                        theme::diff_add().into()
                    })
                    .child(format!(
                        "{} {:.0}%",
                        if up { "↑" } else { "↓" },
                        d.abs() * 100.
                    )),
            );
            trend = trend.child(
                div()
                    .text_color(theme::text_subtle())
                    .child(t!("usage-trend-vs-previous", count = self.range.days())),
            );
        }
        if total.cost > 0. {
            let sep = if delta.is_some() { "· " } else { "" };
            trend = trend.child(div().text_color(theme::text_subtle()).child(format!(
                "{sep}{}",
                t!("usage-per-active-day", value = usd(per_day))
            )));
        }
        let mut hero = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(18.))
            .w(px(300.))
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(6.))
                    .child(ui::overline(&t!("usage-raw-cost")))
                    .child(
                        div()
                            .ty(ui::Type::Display)
                            .text_color(theme::text())
                            .child(format!("{}*", usd(total.cost))),
                    )
                    .child(trend)
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(if self.access.is_some() {
                                // A key, a gateway or a cloud provider may bill these tokens.
                                t!("usage-raw-cost-note-billed")
                            } else {
                                t!("usage-raw-cost-note-plan")
                            }),
                    ),
            );
        for (agent, t) in &s.agents {
            hero = hero.child(agent_share(*agent, t, total));
        }
        if s.agents.is_empty() {
            hero = hero.child(
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .child(t!("usage-empty-range")),
            );
        }

        // The legend doubles as a filter for the whole page.
        let mut legend = div().flex().items_center().gap(crate::ui::sp(2.));
        let shown: Vec<AgentKind> = match self.agent_filter {
            Some(a) => vec![a],
            None => s.agents.iter().map(|(a, _)| *a).collect(),
        };
        let mut known: Vec<AgentKind> = vec![AgentKind::Droid, AgentKind::Claude, AgentKind::Devin];
        known.retain(|a| shown.contains(a) || self.agent_filter.is_some());
        for agent in known {
            let on = self.agent_filter.is_none_or(|f| f == agent);
            legend = legend.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "usage-legend-{}",
                        agent.id()
                    )))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .px(crate::ui::sp(6.))
                    .h(px(22.))
                    .rounded(crate::ui::rad(ui::RADIUS_SM))
                    .cursor_pointer()
                    .hover(|d| d.bg(theme::fill_hover()))
                    .when(self.agent_filter == Some(agent), |d| {
                        d.bg(theme::fill_hover())
                    })
                    .ty(Type::Label)
                    .text_color(if on {
                        theme::text_muted()
                    } else {
                        theme::text_faint()
                    })
                    .child(div().size(px(8.)).rounded_full().bg(if on {
                        agent_color(agent)
                    } else {
                        theme::mix(0.2)
                    }))
                    .child(agent.label())
                    .tooltip(ui::tip_text(t!("usage-legend-filter")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.agent_filter = if this.agent_filter == Some(agent) {
                            None
                        } else {
                            Some(agent)
                        };
                        this.show_all = false;
                        cx.notify();
                    })),
            );
        }
        let chart = div()
            .flex_1()
            .min_w(px(360.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(10.))
                    .child(
                        ui::heading(if self.measure == Measure::Cost {
                            t!("usage-daily-cost")
                        } else {
                            t!("usage-daily-tokens")
                        })
                        .flex_1(),
                    )
                    .child(legend)
                    .child(
                        ui::segmented().children(
                            [(Measure::Cost, "Cost"), (Measure::Tokens, "Tokens")]
                                .into_iter()
                                .enumerate()
                                .map(|(i, (m, label))| {
                                    ui::segment(
                                        ("usage-measure", i),
                                        None,
                                        label,
                                        m == self.measure,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.measure = m;
                                            cx.notify();
                                        },
                                    ))
                                }),
                        ),
                    ),
            )
            .child(self.chart.clone());

        // The stat strip, each with its trend over the range.
        // The last two weeks: over a whole month the line is mostly spikes.
        let trend = |f: fn(&Tally) -> f64| -> Vec<f64> {
            s.days
                .iter()
                .skip(s.days.len().saturating_sub(14))
                .map(|(_, by)| by.values().map(f).sum())
                .collect()
        };
        let observed = total.input + total.cache_read + total.cache_write;
        let tokens_per_day = total.tokens / s.active_days.max(1) as u64;
        let strip = div()
            .flex()
            .flex_wrap()
            .border_t_1()
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(stat(
                &t!("usage-stat-processed"),
                count(total.tokens),
                t!("usage-per-active-day", value = count(tokens_per_day)).to_string(),
                trend(|t| t.tokens as f64),
                false,
            ))
            .child(stat(
                &t!("usage-stat-cached"),
                count(total.cache_read),
                t!(
                    "usage-stat-cached-share",
                    share = pct(total.cache_read as f64, observed as f64)
                )
                .to_string(),
                trend(|t| t.cache_read as f64),
                false,
            ))
            .child(stat(
                &t!("usage-stat-uncached"),
                count(total.input + total.cache_write),
                t!("usage-stat-cache-writes", writes = count(total.cache_write)).to_string(),
                trend(|t| (t.input + t.cache_write) as f64),
                false,
            ))
            .child(stat(
                "Output",
                count(total.output),
                t!(
                    "usage-stat-sessions-days",
                    sessions = s.sessions,
                    days = s.active_days
                )
                .to_string(),
                trend(|t| t.output as f64),
                false,
            ))
            .child(stat(
                &t!("usage-stat-savings"),
                usd(total.savings),
                if total.cost > 0. {
                    t!(
                        "usage-stat-savings-times",
                        times = format!("{:.1}", total.savings / total.cost)
                    )
                    .to_string()
                } else {
                    "—".into()
                },
                trend(|t| t.savings),
                true,
            ));

        // The breakdown and the side column.
        let rows = self.breakdown_rows(s);
        let hidden = rows.len().saturating_sub(ROWS);
        let shown_rows: Vec<_> = if self.show_all {
            rows
        } else {
            rows.into_iter().take(ROWS).collect()
        };
        let header = match self.group {
            Group::Model => "Model",
            Group::Day => "Day",
            Group::Project => "Project",
            Group::Session => "Session",
        };
        let breakdown = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(ui::heading("Breakdown").flex_1())
                    .child(
                        ui::segmented().children(
                            [
                                (Group::Model, "Model"),
                                (Group::Project, "Project"),
                                (Group::Session, "Session"),
                                (Group::Day, "Day"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (g, label))| {
                                ui::segment(("usage-group", i), None, label, g == self.group)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.group = g;
                                        this.show_all = false;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    ),
            )
            .child(breakdown_table(&shown_rows, total, header))
            .when(hidden > 0, |d| {
                let label = if self.show_all {
                    t!("usage-show-less")
                } else {
                    t!("usage-show-more", count = hidden)
                };
                d.child(
                    div()
                        .id("usage-show-all")
                        .ty(Type::Label)
                        .text_color(theme::text_subtle())
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme::content()))
                        .child(label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_all = !this.show_all;
                            cx.notify();
                        })),
                )
            });

        let priced = total.tokens.saturating_sub(total.unpriced);
        // With a proxy key and no sign-in, the proxy's accounts are Claude's
        // limits; without a key, Claude's block still offers the sign-in.
        let claude_shown = self.plan.is_some() || self.proxy.as_ref().is_none_or(|p| !p.has_key);
        let side = div()
            .w(px(320.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(28.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(16.))
                    .child(ui::heading(t!("usage-plan-limits")))
                    .when(claude_shown, |d| d.child(self.claude_limits(cx)))
                    .when_some(self.proxy_limits(cx), |d, p| {
                        d.when(claude_shown, |d| {
                            d.child(div().h(px(1.)).bg(theme::fill_hover()))
                        })
                        .child(p)
                    })
                    .when_some(self.borrowed_limits(), |d, b| {
                        d.child(div().h(px(1.)).bg(theme::fill_hover())).child(b)
                    })
                    .when_some(self.seat_limits(), |d, s| {
                        d.child(div().h(px(1.)).bg(theme::fill_hover())).child(s)
                    })
                    .child(div().h(px(1.)).bg(theme::fill_hover()))
                    .child(self.droid_limits(cx))
                    .when_some(self.opencode_limits(), |d, go| {
                        d.child(div().h(px(1.)).bg(theme::fill_hover())).child(go)
                    })
                    .when_some(self.devin_limits(), |d, devin| {
                        d.child(div().h(px(1.)).bg(theme::fill_hover()))
                            .child(devin)
                    })
                    // Limits that show up without a sign-in prompt look
                    // alarming; say where they come from.
                    .child(
                        div()
                            .ty(Type::Caption)
                            .line_height(px(15.))
                            .text_color(theme::text_subtle())
                            .child(crate::agent::cli_login::usage_note()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(4.))
                    .child(ui::heading(t!("usage-cost-quality")))
                    .child(ui::kv(
                        &t!("usage-model-priced"),
                        pct(priced as f64, total.tokens as f64),
                    ))
                    .child(ui::kv(
                        "Unpriced",
                        pct(total.unpriced as f64, total.tokens as f64),
                    ))
                    .when(total.credits > 0, |d| {
                        d.child(ui::kv(&t!("usage-droid-credits"), count(total.credits)))
                    })
                    .child(ui::kv(&t!("usage-stat-savings"), usd(total.savings))),
            );

        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(28.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(crate::ui::sp(40.))
                    .child(hero)
                    .child(chart),
            )
            .child(strip)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(crate::ui::sp(40.))
                    // "Where tokens go" fills the space under the breakdown,
                    // beside the taller side column.
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(380.))
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(40.))
                            .child(breakdown)
                            .when_some(self.where_section(cx), |d, w| d.child(w)),
                    )
                    .child(side),
            )
            .into_any_element()
    }

    /// "Where tokens go": what Claude Code loads with every message that no
    /// session used, and the rest of `usage_where`'s findings, largest first.
    /// A finding Arakun can fix has a button that does it, after one confirm;
    /// the others open where to change it. The fixes applied follow, each
    /// with Undo.
    fn where_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.agent_filter.is_some_and(|a| a != AgentKind::Claude) {
            return None;
        }
        let head = div()
            .flex()
            .items_baseline()
            .gap(crate::ui::sp(10.))
            .child(ui::heading(t!("usage-where-title")))
            .child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(t!("usage-where-subtitle")),
            );
        let out = div().flex().flex_col().gap(crate::ui::sp(12.)).child(head);
        Some(
            self.where_findings(out, cx)
                .when_some(self.applied_fixes(cx), |d, a| d.child(a))
                .into_any_element(),
        )
    }

    /// The facts and findings of "Where tokens go", added to `out`.
    fn where_findings(&self, mut out: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        let note = |text: String| {
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(text)
        };
        let Some((_, r)) = &self.where_report.data else {
            return out.child(note(t!("usage-where-reading").to_string()));
        };
        if r.sessions == 0 {
            return out.child(note(t!("usage-where-no-sessions").to_string()));
        }

        // What the findings rest on, in one line.
        let busiest = r.projects.iter().max_by_key(|p| p.sessions);
        let mut facts = Vec::new();
        if let Some(p) = busiest {
            facts.push(
                t!(
                    "usage-where-first-message",
                    tokens = usage_where::count(p.first),
                    project = self.project_of(&p.cwd)
                )
                .to_string(),
            );
        }
        facts.push(
            t!(
                "usage-where-past-half",
                past = r.past_half,
                count = r.sessions
            )
            .to_string(),
        );
        if let Some(t) = r.tools.first() {
            facts.push(
                t!(
                    "usage-where-noisiest",
                    tool = t.tool.as_str(),
                    tokens = usage_where::count(t.tokens)
                )
                .to_string(),
            );
        }
        if r.subagents.count > 0 {
            facts.push(
                crate::t!(
                    "usage-where-subagents-fact",
                    count = r.subagents.count,
                    tokens = usage_where::count(r.subagents.context)
                )
                .to_string(),
            );
        }
        out = out.child(note(facts.join(" · ")));

        if r.findings.is_empty() {
            return out.child(note(t!("usage-where-nothing").to_string()));
        }
        // A finding about sessions rather than setup names no project: its
        // fix (none today) would apply in the busiest one.
        let busiest = busiest.map_or_else(crate::platform::home, |p| p.cwd.clone());
        let hidden = r.findings.len().saturating_sub(WHERE_ROWS);
        let shown = if self.where_all {
            r.findings.len()
        } else {
            WHERE_ROWS
        };
        let mut list = div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme::border_subtle());
        for (i, f) in r.findings.iter().take(shown).enumerate() {
            list = list.child(self.finding_row(i, f, r, &busiest, cx));
        }
        out.child(list).when(hidden > 0, |d| {
            let label = if self.where_all {
                t!("usage-show-less")
            } else {
                t!("usage-show-more", count = hidden)
            };
            d.child(
                div()
                    .id("usage-where-all")
                    .ty(Type::Label)
                    .text_color(theme::text_subtle())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::content()))
                    .child(label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.where_all = !this.where_all;
                        cx.notify();
                    })),
            )
        })
    }

    /// One finding: what it costs, and its fix (or where to change it), with
    /// the confirm, the progress, the result or the error under it.
    fn finding_row(
        &self,
        i: usize,
        f: &usage_where::Finding,
        r: &usage_where::Report,
        busiest: &Path,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = fix_label(&f.fix);
        // The finding's projects, the one with the most sessions first: a fix
        // applies there unless the person picks another.
        let mut projects: Vec<PathBuf> = f.projects.clone();
        projects.sort_by_key(|p| {
            std::cmp::Reverse(
                r.projects
                    .iter()
                    .find(|x| x.cwd == *p)
                    .map_or(0, |x| x.sessions),
            )
        });
        if projects.is_empty() {
            projects.push(busiest.to_path_buf());
        }
        let applied = self.fixes.iter().find(|r| r.fix == f.fix);
        let job = FixJob::Apply(f.fix.clone());
        let undo_job = applied.map(|r| FixJob::Undo(r.id.clone()));
        let busy = self
            .fix_job
            .as_ref()
            .is_some_and(|j| *j == job || Some(j) == undo_job.as_ref());
        let error = self
            .fix_error
            .as_ref()
            .filter(|(j, _)| *j == job || Some(j) == undo_job.as_ref())
            .map(|(_, e)| e.clone());
        let asking = self
            .fix_ask
            .as_ref()
            .filter(|a| applied.is_none() && a.fix == f.fix);
        let idle = self.fix_job.is_none();

        let subtitle = if applied.is_some() {
            t!("usage-fix-after").to_string()
        } else {
            f.suggestion.clone()
        };
        let action: AnyElement = if busy {
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(ui::spinner(12., theme::text_subtle()))
                .child(if applied.is_some() {
                    t!("usage-fix-turning-on")
                } else {
                    t!("usage-fix-turning-off")
                })
                .into_any_element()
        } else if let Some(r) = applied {
            let id = r.id.clone();
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .child(
                    div()
                        .ty(Type::Label)
                        .text_color(theme::success())
                        .child(t!("usage-fix-turned-off")),
                )
                .child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child("·"),
                )
                .child(
                    ui::button(
                        ("usage-fix-undo", i),
                        t!("usage-fix-undo"),
                        ButtonKind::Ghost,
                        idle,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.undo_fix(id.clone(), cx))),
                )
                .into_any_element()
        } else if let Some(label) = label {
            let fix = f.fix.clone();
            let project = projects[0].clone();
            ui::button(
                ("usage-fix", i),
                label,
                if asking.is_some() {
                    ButtonKind::Outline
                } else {
                    ButtonKind::Primary
                },
                idle,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.fix_ask.as_ref().is_some_and(|a| a.fix == fix) {
                    this.fix_ask = None;
                    cx.notify();
                } else {
                    this.ask_fix(fix.clone(), Reach::Folder, project.clone(), cx);
                }
            }))
            .into_any_element()
        } else {
            let open = match &f.place {
                usage_where::Place::File(_) => Some(t!("usage-where-open-file")),
                usage_where::Place::Plugins => Some(t!("usage-where-open-plugins")),
                usage_where::Place::Servers => Some(t!("usage-where-open-servers")),
                usage_where::Place::Skills => Some(t!("usage-where-open-skills")),
                usage_where::Place::Nothing => None,
            };
            let place = f.place.clone();
            div()
                .when_some(open, |d, label| {
                    d.child(
                        ui::button(("usage-where-open", i), label, ButtonKind::Outline, true)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(UsageEvent::Open(place.clone()));
                            })),
                    )
                })
                .into_any_element()
        };

        let row = div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(2.))
                    .child(
                        div()
                            .ty(Type::Label)
                            .text_color(theme::text())
                            .child(f.title.clone()),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .ty(Type::Caption)
                    .text_color(theme::text_muted())
                    .child(format!("~{} tokens", usage_where::count(f.tokens))),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(150.))
                    .flex()
                    .justify_end()
                    .child(action),
            );

        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .py(crate::ui::sp(10.))
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(row)
            .when_some(asking, |d, ask| {
                d.child(self.fix_confirm(i, ask, &projects, cx))
            })
            .when_some(error, |d, e| {
                d.child(div().ty(Type::Caption).text_color(theme::error()).child(e))
            })
            .into_any_element()
    }

    /// The one confirm before a fix: what happens, exactly, and that Undo
    /// brings it back. A server's also picks where it goes off and, when
    /// sessions of several projects loaded it, in which project.
    fn fix_confirm(
        &self,
        i: usize,
        ask: &FixAsk,
        projects: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let server = matches!(ask.fix, Fix::ServerOff { .. });
        let reaches = server.then(|| {
            let mut seg = ui::segmented();
            for (n, (r, label)) in [
                (Reach::Folder, t!("usage-fix-reach-project")),
                (Reach::Everywhere, t!("usage-fix-reach-everywhere")),
            ]
            .into_iter()
            .enumerate()
            {
                seg = seg.child(
                    ui::segment(("usage-fix-reach", n), None, label, ask.reach == r).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(a) = &mut this.fix_ask {
                                a.reach = r;
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            seg
        });
        let picker = (server && ask.reach == Reach::Folder && projects.len() > 1).then(|| {
            let mut seg = ui::segmented();
            for (n, p) in projects.iter().enumerate() {
                let (fix, project) = (ask.fix.clone(), p.clone());
                seg = seg.child(
                    ui::segment(
                        ("usage-fix-project", n),
                        None,
                        self.project_of(p),
                        ask.project == *p,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ask_fix(fix.clone(), Reach::Folder, project.clone(), cx);
                    })),
                );
            }
            seg
        });
        let place = self.project_of(&ask.project);
        // A skills fix says which skills reach every project; it waits for
        // that before it can be applied.
        let ready = !matches!(ask.fix, Fix::SkillsOff { .. }) || ask.scopes.is_some();
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(10.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(ui::RADIUS))
            .bg(theme::fill_raised())
            .border_1()
            .border_color(theme::border_subtle())
            .when(reaches.is_some() || picker.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(crate::ui::sp(8.))
                        .when_some(reaches, |d, seg| d.child(seg))
                        .when_some(picker, |d, seg| d.child(seg)),
                )
            })
            .child(
                div()
                    .ty(Type::Label)
                    .text_color(theme::text())
                    .child(confirm_text(
                        &ask.fix,
                        ask.reach,
                        &place,
                        ask.scopes.as_deref(),
                    )),
            )
            .when(!ready, |d| {
                d.child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(t!("usage-fix-checking-skills")),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(8.))
                    .child(
                        ui::button(
                            ("usage-fix-confirm", i),
                            fix_label(&ask.fix).unwrap_or_default(),
                            ButtonKind::Primary,
                            ready && self.fix_job.is_none(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.apply_fix(cx))),
                    )
                    .child(
                        ui::button(
                            ("usage-fix-cancel", i),
                            t!("usage-fix-cancel"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.fix_ask = None;
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element()
    }

    /// "Applied fixes": what "Where tokens go" turned off, newest first,
    /// each with Undo. Kept across restarts.
    fn applied_fixes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.fixes.is_empty() {
            return None;
        }
        let mut list = div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme::border_subtle());
        for (i, r) in self.fixes.iter().enumerate() {
            let job = FixJob::Undo(r.id.clone());
            let busy = self.fix_job.as_ref() == Some(&job);
            let error = self
                .fix_error
                .as_ref()
                .filter(|(j, _)| *j == job)
                .map(|(_, e)| e.clone());
            let mut detail = t!("usage-fix-turned-off-on", date = short_date(r.at)).to_string();
            for (name, why) in &r.skipped {
                detail.push_str(" · ");
                detail.push_str(&t!(
                    "usage-fix-left-on",
                    name = name.as_str(),
                    why = why.as_str()
                ));
            }
            let id = r.id.clone();
            let action: AnyElement = if busy {
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(ui::spinner(12., theme::text_subtle()))
                    .child(t!("usage-fix-turning-on"))
                    .into_any_element()
            } else {
                ui::button(
                    ("usage-fix-applied-undo", i),
                    "Undo",
                    ButtonKind::Outline,
                    self.fix_job.is_none(),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.undo_fix(id.clone(), cx)))
                .into_any_element()
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(6.))
                    .py(crate::ui::sp(10.))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(16.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(crate::ui::sp(2.))
                                    .child(
                                        div()
                                            .ty(Type::Label)
                                            .text_color(theme::text())
                                            .child(self.record_text(r)),
                                    )
                                    .child(
                                        div()
                                            .ty(Type::Caption)
                                            .text_color(theme::text_subtle())
                                            .child(detail),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .min_w(px(150.))
                                    .flex()
                                    .justify_end()
                                    .child(action),
                            ),
                    )
                    .when_some(error, |d, e| {
                        d.child(div().ty(Type::Caption).text_color(theme::error()).child(e))
                    }),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .pt(crate::ui::sp(8.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(crate::ui::sp(10.))
                        .child(
                            div()
                                .ty(Type::Label)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .child(t!("usage-fixes-applied")),
                        )
                        .child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(t!("usage-fix-after")),
                        ),
                )
                .child(list)
                .into_any_element(),
        )
    }

    /// What an applied fix turned off, and where.
    fn record_text(&self, r: &FixRecord) -> String {
        match &r.fix {
            Fix::PluginOff { id } => {
                t!("usage-fix-record-plugin", plugin = plugin_name(id)).to_string()
            }
            Fix::ServerOff { name, plugin } => match (r.reach, plugin) {
                (Reach::Folder, _) => t!(
                    "usage-fix-record-server-in",
                    name = name.as_str(),
                    place = in_project(&self.project_of(&r.cwd))
                )
                .to_string(),
                (Reach::Everywhere, Some(p)) => t!(
                    "usage-fix-record-plugin-server",
                    plugin = plugin_name(p),
                    name = name.as_str()
                )
                .to_string(),
                (Reach::Everywhere, None) => {
                    t!("usage-fix-record-server", name = name.as_str()).to_string()
                }
            },
            Fix::SkillsOff { names } => {
                let moved: Vec<&str> = names
                    .iter()
                    .filter(|n| !r.skipped.iter().any(|(s, _)| s == *n))
                    .map(String::as_str)
                    .collect();
                t!(
                    "usage-fix-record-skills",
                    count = moved.len(),
                    names = moved.join(", ")
                )
                .to_string()
            }
            Fix::SubagentModel { model } => {
                t!("usage-fix-subagent-model-record", model = model.as_str()).to_string()
            }
            Fix::None => t!("usage-fix-record-nothing").to_string(),
        }
    }
}

/// A fix of "Where tokens go" that asks to be confirmed.
#[derive(Clone, Debug, PartialEq)]
struct FixAsk {
    fix: Fix,
    reach: Reach,
    /// The project ([`usage_where::Project::cwd`]) it applies in.
    project: PathBuf,
    /// Where each skill of a skills fix lives, once read.
    scopes: Option<Vec<(String, SkillScope)>>,
}

/// Where a server fix "In this project" goes: Claude Code keeps it under
/// the main checkout, which every environment of the project shares.
fn in_project(project: &str) -> String {
    t!("usage-fix-in-project", project = project).to_string()
}

/// What turning off skills reaches, by where they live: "53 are yours and
/// turn off in every project; 3 are only in arakunai".
fn scopes_text(scopes: &[(String, SkillScope)], project: &str) -> String {
    let n = |scope: SkillScope| scopes.iter().filter(|(_, s)| *s == scope).count();
    let mut parts = Vec::new();
    match n(SkillScope::User) {
        0 => {}
        k => parts.push(t!("usage-fix-scope-user", count = k).to_string()),
    }
    match n(SkillScope::Project) {
        0 => {}
        k => parts.push(t!("usage-fix-scope-project", count = k, project = project).to_string()),
    }
    match n(SkillScope::Plugin) {
        0 => {}
        k => parts.push(t!("usage-fix-scope-plugin", count = k).to_string()),
    }
    match n(SkillScope::Unknown) {
        0 => {}
        k => parts.push(t!("usage-fix-scope-unknown", count = k).to_string()),
    }
    parts.join("; ")
}

/// A fix or undo of "Where tokens go", running or failed.
#[derive(Clone, Debug, PartialEq)]
enum FixJob {
    Apply(Fix),
    /// The id of the applied fix.
    Undo(String),
}

/// The button that applies `fix`, or `None` when Arakun can't change it.
fn fix_label(fix: &Fix) -> Option<String> {
    match fix {
        Fix::PluginOff { .. } => Some(t!("usage-fix-plugin-off").to_string()),
        Fix::ServerOff { .. } => Some(t!("usage-fix-server-off").to_string()),
        Fix::SkillsOff { names } => {
            Some(t!("usage-fix-skills-off", count = names.len()).to_string())
        }
        Fix::SubagentModel { model } => {
            Some(t!("usage-fix-subagent-model-button", model = model.as_str()).to_string())
        }
        Fix::None => None,
    }
}

/// A plugin's short name: `posthog` for `posthog@claude-plugins-official`.
fn plugin_name(id: &str) -> &str {
    id.split('@').next().unwrap_or(id)
}

/// What applying `fix` for `reach` in `project` does, said before it
/// happens. `scopes`: where each skill of a skills fix lives, once read.
fn confirm_text(
    fix: &Fix,
    reach: Reach,
    project: &str,
    scopes: Option<&[(String, SkillScope)]>,
) -> String {
    let back = t!("usage-fix-back");
    match fix {
        Fix::PluginOff { id } => format!(
            "{} {back}",
            t!("usage-fix-confirm-plugin", plugin = plugin_name(id))
        ),
        Fix::ServerOff { name, plugin } => match (reach, plugin) {
            (Reach::Folder, _) => format!(
                "{} {back}",
                t!(
                    "usage-fix-confirm-server-in",
                    name = name.as_str(),
                    place = in_project(project)
                )
            ),
            (Reach::Everywhere, Some(p)) => format!(
                "{} {back}",
                t!(
                    "usage-fix-confirm-plugin-server",
                    name = name.as_str(),
                    plugin = plugin_name(p)
                )
            ),
            (Reach::Everywhere, None) => format!(
                "{} {back}",
                t!("usage-fix-confirm-server", name = name.as_str())
            ),
        },
        Fix::SkillsOff { names } => {
            let shown: Vec<&str> = names.iter().take(5).map(String::as_str).collect();
            let list = match names.len().saturating_sub(shown.len()) {
                0 => shown.join(", "),
                k => t!("usage-fix-and-more", names = shown.join(", "), count = k).to_string(),
            };
            let mut text = t!("usage-fix-confirm-skills", names = list).to_string();
            if let Some(t) = scopes
                .map(|s| scopes_text(s, project))
                .filter(|t| !t.is_empty())
            {
                text.push(' ');
                text.push_str(&t!("usage-fix-of-these", scopes = t));
            }
            text.push(' ');
            text.push_str(&t!("usage-fix-skills-move", count = names.len()));
            text
        }
        Fix::SubagentModel { model } => {
            crate::t!("usage-fix-subagent-model-confirm", model = model.as_str()).to_string()
        }
        Fix::None => String::new(),
    }
}

/// Findings "Where tokens go" shows before "Show more".
const WHERE_ROWS: usize = 5;

/// Whether the proxy on screen is now another one (or gone): a key typed in
/// the field belonged to the old one.
fn proxy_switched(old: Option<&cliproxy::Proxy>, new: Option<&cliproxy::Proxy>) -> bool {
    old.is_some_and(|o| new.is_none_or(|n| n.base != o.base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_fix_has_its_button_and_says_what_it_does() {
        let server = Fix::ServerOff {
            name: "runpod".into(),
            plugin: None,
        };
        assert_eq!(fix_label(&server).as_deref(), Some("Turn off server"));
        // "In this project" covers every environment: Claude Code keeps it
        // under the main checkout.
        assert_eq!(
            confirm_text(&server, Reach::Folder, "arakunai", None),
            "Claude Code stops loading the runpod server in arakunai (and all its \
             environments). New sessions start without it; Undo brings it back."
        );
        assert!(
            confirm_text(&server, Reach::Everywhere, "arakunai", None).contains("every project")
        );
        // A plugin's server everywhere turns its plugin off: the confirm says so.
        let of_plugin = Fix::ServerOff {
            name: "plugin:linear:linear".into(),
            plugin: Some("linear@claude-plugins-official".into()),
        };
        let text = confirm_text(&of_plugin, Reach::Everywhere, "arakunai", None);
        assert!(text.contains("the linear plugin"), "{text}");
        assert!(text.contains("whole plugin"), "{text}");

        let plugin = Fix::PluginOff {
            id: "posthog@claude-plugins-official".into(),
        };
        assert_eq!(fix_label(&plugin).as_deref(), Some("Turn off plugin"));
        assert!(confirm_text(&plugin, Reach::Folder, "x", None).contains("the posthog plugin"));

        let skills = |names: &[&str]| Fix::SkillsOff {
            names: names.iter().map(|n| n.to_string()).collect(),
        };
        assert_eq!(
            fix_label(&skills(&["loop"])).as_deref(),
            Some("Turn off 1 skill")
        );
        assert_eq!(
            fix_label(&skills(&["loop", "triage-ci"])).as_deref(),
            Some("Turn off 2 skills")
        );
        assert!(
            confirm_text(&skills(&["loop", "triage-ci"]), Reach::Folder, "x", None)
                .contains("loop, triage-ci")
        );
        // Skills say where each turns off; never "in this project" for all.
        let scopes = [
            ("loop".to_string(), SkillScope::User),
            ("triage-ci".to_string(), SkillScope::User),
            ("ship-pr".to_string(), SkillScope::Project),
            ("superpowers:tdd".to_string(), SkillScope::Plugin),
        ];
        let text = confirm_text(
            &skills(&["loop", "triage-ci", "ship-pr", "superpowers:tdd"]),
            Reach::Folder,
            "arakunai",
            Some(&scopes),
        );
        assert!(
            text.contains(
                "Of these, 2 are yours and turn off in every project; 1 is only in arakunai; \
                 1 comes from a plugin (turn the plugin off instead)."
            ),
            "{text}"
        );
        // Nothing Arakun can change keeps the button that opens where to look.
        assert_eq!(fix_label(&Fix::None), None);
    }

    #[test]
    fn a_typed_key_is_dropped_when_the_proxy_changes() {
        let at = |base: &str| {
            let mut p = cliproxy::Proxy::default();
            p.base = base.into();
            p
        };
        let a = at("http://127.0.0.1:8317/v0/management");
        let b = at("https://gw.example.com/v0/management");
        assert!(proxy_switched(Some(&a), Some(&b)));
        assert!(proxy_switched(Some(&a), None));
        // A first read, or a new read of the same proxy, keeps what was typed.
        assert!(!proxy_switched(None, Some(&a)));
        let mut a2 = a.clone();
        a2.at = 99;
        assert!(!proxy_switched(Some(&a), Some(&a2)));
    }

    fn record(at: u64, agent: AgentKind, cwd: &str, model: &str, input: u64) -> Record {
        Record {
            at,
            agent: Some(agent),
            session: cwd.into(),
            cwd: cwd.into(),
            model: model.into(),
            input,
            cache_read: 1000,
            ..Default::default()
        }
    }

    #[test]
    fn summary_adds_up_the_range_by_day_model_and_project() {
        let now = 1_800_000_000;
        let records = vec![
            record(
                now - 40 * DAY,
                AgentKind::Claude,
                "/old",
                "claude-opus-5-5",
                900,
            ),
            record(
                now - DAY,
                AgentKind::Claude,
                "/a",
                "claude-opus-5-5",
                1_000_000,
            ),
            record(now, AgentKind::Droid, "/a", "kimi-k3", 50),
            record(now, AgentKind::Claude, "/b", "claude-sonnet-5-5", 10),
        ];
        let name = |p: &Path| p.display().to_string();
        let s = Summary::of(&records, Range::Week, now, None, name);
        assert_eq!(s.days.len(), 7);
        assert_eq!(s.active_days, 2);
        assert_eq!(s.sessions, 3);
        assert_eq!(
            s.models[0].0,
            (AgentKind::Claude, "claude-opus-5-5".to_string())
        );
        assert_eq!(s.projects[0].0, "/a");
        assert_eq!(s.total.unpriced, 1050);
        assert!(s.total.cost > 4.);
    }

    /// A made-up history of `n` records over 120 days: three Claude records
    /// for each Droid one, six models, 60 directories in 40 projects, and up
    /// to 50k sessions.
    fn history(n: u64, now: u64) -> (Vec<Record>, Vec<(PathBuf, String)>) {
        let models = [
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-4-5",
            "kimi-k3",
            "gpt-6.1-sol",
            "glm-5",
        ];
        let mut projects: Vec<(PathBuf, String)> = (0..40)
            .map(|i| (PathBuf::from(format!("/home/u/src/p{i}")), format!("p{i}")))
            .collect();
        projects.sort_by_key(|p| std::cmp::Reverse(p.0.as_os_str().len()));
        let records = (0..n)
            .map(|i| {
                let agent = if i % 3 == 0 {
                    AgentKind::Droid
                } else {
                    AgentKind::Claude
                };
                let cwd = if i % 17 == 0 {
                    String::new()
                } else {
                    format!("/home/u/src/p{}/sub{}", i % 60, i % 13)
                };
                let mut r = record(
                    now - (i * 7919) % (120 * DAY),
                    agent,
                    &cwd,
                    models[(i % 6) as usize],
                    1000 + i % 500,
                );
                r.session = format!("session-{}", i % 50_000);
                r.title = format!("title {}", i % 50_000);
                r.fast = i % 11 == 0;
                r.cache_write_5m = i % 7;
                r.cache_write_1h = i % 5;
                r.output = i % 300;
                r.credits = if agent == AgentKind::Droid { i % 9 } else { 0 };
                r
            })
            .collect();
        (records, projects)
    }

    /// How `Summary::of` added up before it was made fast: one `local_time`
    /// and one price lookup per record per table, and a project name per
    /// record.
    fn summary_reference(
        records: &[Record],
        range: Range,
        now: u64,
        agent: Option<AgentKind>,
        project_of: impl Fn(&Path) -> String,
    ) -> Summary {
        fn add(t: &mut Tally, r: &Record) {
            match r.cost() {
                Some(c) => t.cost += c,
                None => t.unpriced += r.tokens(),
            }
            t.tokens += r.tokens();
            t.input += r.input;
            t.output += r.output;
            t.cache_read += r.cache_read;
            t.cache_write += r.cache_write();
            t.credits += r.credits;
            t.savings += r.cache_savings();
        }
        let today = day_start(now);
        let since = today.saturating_sub((range.days() - 1) * DAY);
        let prev_since = since.saturating_sub(range.days() * DAY);
        let mut s = Summary::default();
        let mut days: HashMap<u64, HashMap<AgentKind, Tally>> = HashMap::new();
        let mut agents: HashMap<AgentKind, Tally> = HashMap::new();
        let mut models: HashMap<(AgentKind, String), Tally> = HashMap::new();
        let mut projects: HashMap<String, Tally> = HashMap::new();
        let mut sessions: HashMap<(AgentKind, String), ((PathBuf, String), Tally)> = HashMap::new();
        for r in records
            .iter()
            .filter(|r| agent.is_none_or(|a| r.agent() == a))
        {
            if r.at < since {
                if r.at >= prev_since {
                    s.prev_cost += r.cost().unwrap_or(0.);
                }
                continue;
            }
            add(&mut s.total, r);
            add(
                days.entry(day_start(r.at))
                    .or_default()
                    .entry(r.agent())
                    .or_default(),
                r,
            );
            add(agents.entry(r.agent()).or_default(), r);
            add(models.entry((r.agent(), r.model.clone())).or_default(), r);
            if !r.cwd.as_os_str().is_empty() {
                add(projects.entry(project_of(&r.cwd)).or_default(), r);
            }
            add(
                &mut sessions
                    .entry((r.agent(), r.session.clone()))
                    .or_insert_with(|| ((r.cwd.clone(), r.title.clone()), Tally::default()))
                    .1,
                r,
            );
        }
        s.sessions = sessions.len();
        s.active_days = days.len();
        let mut d = since;
        while d <= today {
            let start = day_start(d + 2 * 3600);
            s.days
                .push((start, days.remove(&start).unwrap_or_default()));
            d = start + DAY;
        }
        s.agents = sorted(agents);
        s.models = sorted(models);
        s.projects = sorted(projects);
        s.sessions_top = sessions
            .into_iter()
            .map(|(k, (cwd, t))| (k, cwd, t))
            .collect();
        s
    }

    /// Two summaries hold the same numbers. Tables are compared as maps:
    /// rows that tie come out in any order.
    fn assert_same(a: &Summary, b: &Summary) {
        fn map<K: Clone + Eq + std::hash::Hash>(v: &[(K, Tally)]) -> HashMap<K, Tally> {
            v.iter().cloned().collect()
        }
        assert_eq!(a.total, b.total);
        assert_eq!(a.prev_cost, b.prev_cost);
        assert_eq!(a.days, b.days);
        assert_eq!(map(&a.agents), map(&b.agents));
        assert_eq!(map(&a.models), map(&b.models));
        assert_eq!(map(&a.projects), map(&b.projects));
        let sessions = |s: &Summary| -> HashMap<_, _> {
            s.sessions_top
                .iter()
                .map(|(k, first, t)| (k.clone(), (first.clone(), t.clone())))
                .collect()
        };
        assert_eq!(sessions(a), sessions(b));
        assert_eq!(a.sessions, b.sessions);
        assert_eq!(a.active_days, b.active_days);
        let costs = |v: Vec<f64>| v.windows(2).all(|w| w[0] >= w[1]);
        assert!(costs(a.agents.iter().map(|t| t.1.cost).collect()));
        assert!(costs(a.models.iter().map(|t| t.1.cost).collect()));
        assert!(costs(a.projects.iter().map(|t| t.1.cost).collect()));
        assert!(
            a.sessions_top
                .windows(2)
                .all(|w| w[0].2.cost >= w[1].2.cost)
        );
    }

    #[test]
    fn summary_matches_the_record_by_record_sum() {
        let now = 1_800_000_000;
        let (records, projects) = history(20_000, now);
        let name = |p: &Path| project_name(&projects, p);
        for range in [Range::Week, Range::Month, Range::Quarter] {
            for agent in [None, Some(AgentKind::Claude), Some(AgentKind::Droid)] {
                let fast = Summary::of(&records, range, now, agent, name);
                let slow = summary_reference(&records, range, now, agent, name);
                assert_same(&fast, &slow);
            }
        }
    }

    #[test]
    fn midnights_agree_with_day_start() {
        let mut m = Midnights::default();
        let start = 1_790_000_000;
        // Every 7 minutes and 13 seconds for 400 days: across both DST
        // changes wherever the tests run.
        for at in (start..start + 400 * DAY).step_by(433) {
            assert_eq!(m.day_start(at), day_start(at), "at {at}");
        }
    }

    #[test]
    fn summary_is_added_up_again_only_when_its_inputs_change() {
        let now = 1_800_000_000;
        let key = SummaryKey {
            records: 1,
            projects: 1,
            range: Range::Month,
            agent: None,
            today: day_start(now),
        };
        let mut cache = SummaryCache::default();
        assert!(cache.shown(key).is_none());
        assert!(cache.wants(key));
        // Renders while it is added up don't start another one.
        assert!(!cache.wants(key));
        cache.put(key, Summary::default());
        let first = cache.shown(key).unwrap();
        // Renders with nothing changed (hover, the spinner, a plan poll).
        for _ in 0..3 {
            assert!(!cache.wants(key));
            assert!(Rc::ptr_eq(&first, &cache.shown(key).unwrap()));
        }
        // An hour later the same day: still the same.
        let later = SummaryKey {
            today: day_start(now + 3600),
            ..key
        };
        if later.today == key.today {
            assert!(!cache.wants(later));
        }
        let changes = [
            SummaryKey { records: 2, ..key },
            SummaryKey { projects: 2, ..key },
            SummaryKey {
                range: Range::Week,
                ..key
            },
            SummaryKey {
                agent: Some(AgentKind::Droid),
                ..key
            },
            SummaryKey {
                today: day_start(now + DAY),
                ..key
            },
        ];
        for changed in changes {
            let last = cache.shown(key).unwrap();
            assert!(cache.wants(changed), "{changed:?}");
            // Until the new one is done, the last one stands in only for the
            // same range and filter: never one range's numbers under another's.
            let same_view = changed.range == key.range && changed.agent == key.agent;
            match cache.shown(changed) {
                Some(s) => assert!(same_view && Rc::ptr_eq(&last, &s), "{changed:?}"),
                None => assert!(!same_view, "{changed:?}"),
            }
            cache.put(changed, Summary::default());
            assert!(!Rc::ptr_eq(&last, &cache.shown(changed).unwrap()));
            assert!(!cache.wants(changed));
            // Back to the first inputs: added up again.
            assert!(cache.wants(key));
            cache.put(key, Summary::default());
            assert!(!cache.wants(key));
        }
    }

    #[test]
    fn a_summary_for_inputs_that_changed_meanwhile_is_dropped() {
        let key = SummaryKey {
            records: 1,
            projects: 1,
            range: Range::Month,
            agent: None,
            today: 0,
        };
        let week = SummaryKey {
            range: Range::Week,
            ..key
        };
        let mut cache = SummaryCache::default();
        assert!(cache.wants(key));
        // The range changed before the month was added up.
        assert!(cache.wants(week));
        cache.put(key, Summary::default());
        assert!(cache.shown(week).is_none());
        cache.put(week, Summary::default());
        assert!(cache.shown(week).is_some());
        assert!(!cache.wants(week));
    }

    /// Times `Summary::of` over a history about the size of a heavy user's
    /// (4.5 GB of Claude transcripts, 51k Droid sessions):
    /// `cargo test --no-default-features summary_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn summary_bench() {
        let now = 1_800_000_000;
        let (records, projects) = history(500_000, now);
        let name = |p: &Path| project_name(&projects, p);
        let time = |label: &str, f: &dyn Fn() -> Summary| {
            let start = Instant::now();
            let s = f();
            eprintln!(
                "{label:>8}: {:>7.1} ms ({} sessions)",
                start.elapsed().as_secs_f64() * 1000.,
                s.sessions
            );
        };
        for range in [Range::Week, Range::Month, Range::Quarter] {
            time(&range.label(), &|| {
                Summary::of(&records, range, now, None, name)
            });
        }
        time("filter", &|| {
            Summary::of(&records, Range::Month, now, Some(AgentKind::Droid), name)
        });
        time("old 30d", &|| {
            summary_reference(&records, Range::Month, now, None, name)
        });
    }

    #[test]
    fn numbers_read_like_the_reference() {
        assert_eq!(usd(7576.966), "$7,576.97");
        assert_eq!(usd(0.), "$0.00");
        assert_eq!(count(4_110_000_000), "4.11B");
        assert_eq!(count(181_000_000), "181M");
        assert_eq!(count(450_000), "450k");
        assert_eq!(usd_short(800.), "$800");
        assert_eq!(usd_short(5.), "$5");
        assert_eq!(usd_short(0.5), "$0.50");
        assert_eq!(usd_short(2500.), "$2.5k");
        assert_eq!(model_name("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(model_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_name("claude-sonnet-4"), "Sonnet 4");
        assert_eq!(model_name("kimi-k3"), "Kimi K3");
        assert_eq!(model_name("gpt-6.1-sol"), "gpt-6.1-sol");
        assert_eq!(model_name("gpt-5.4-mini"), "gpt-5.4-mini");
    }
}
