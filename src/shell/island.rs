//! The shell's side of the Dynamic Island (`crate::island_host`): the link to
//! it, what it shows of every project's sessions, its alerts, and "View".

// The island runs on Linux (Wayland) and macOS: elsewhere this builds but does nothing.
#![cfg_attr(
    not(any(target_os = "linux", target_os = "macos")),
    allow(unused_variables, unused_imports, dead_code, clippy::needless_return)
)]

use super::*;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::agent::{Entry, Setting, Thread, ThreadStatus};
use crate::island::{self as isl, AlertKind, one_line};
use crate::island_host::brief;
use crate::island_host::proto::{FromIsland, ToIsland};
use crate::phone::notify::Kind;
use crate::t;

/// How often the island hears from active sessions: elapsed times tick in seconds.
const FEED_EVERY: Duration = Duration::from_secs(1);
/// Fallback poll when no sessions are active or recent; state changes still push at once.
const FEED_IDLE: Duration = Duration::from_secs(30);
/// Finished and failed sessions stay in the list this long.
const RECENT_SECS: u64 = 10 * 60;

pub(super) struct IslandLink {
    /// To the link's thread; dropped, it hangs up.
    tx: crate::island_host::link::Sender,
    /// The island is connected: what is sent now reaches it.
    up: Arc<AtomicBool>,
    /// The feed the island has, so an unchanged one isn't sent again.
    sent: Option<isl::Feed>,
    _events: Task<()>,
    _feed: Task<()>,
    /// Wakes the feed loop early when sessions become active.
    wake_feed: futures::channel::mpsc::UnboundedSender<()>,
    /// What each session showed while it was live, for after it is retired.
    seen: HashMap<SharedString, Seen>,
}

#[derive(Clone)]
struct Seen {
    model: SharedString,
    doing: SharedString,
    elapsed: SharedString,
    cost: SharedString,
    usd: f64,
}

/// What "View" opens for a notice that isn't a session's turn. On the island it
/// is the alert's key: a session's id as it is, anything else `open:…`, so it
/// never passes for a session.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Open {
    Session(SharedString),
    /// The Runs tab of the project at `root`, at a run's page when set.
    Runs {
        root: PathBuf,
        run: Option<u64>,
    },
    Branches {
        root: PathBuf,
    },
    /// A dock terminal, by its number in the environment at `env`.
    Terminal {
        env: PathBuf,
        number: usize,
    },
    /// A GitHub notification, by thread id; the inbox when a notice was about several.
    GitHub(Option<String>),
    /// A card of the user's PR agent in the GitHub tab, by item id.
    Pilot(String),
    /// A CoderSpace task, by id.
    #[cfg(feature = "coderlabs")]
    Task(String),
    #[cfg(feature = "cloudflare")]
    Cloudflare,
    Usage,
    /// An automation, where its runs are.
    Automation(u64),
    /// The page that says how to install an agent's CLI, in the system browser.
    Install(crate::agent::AgentKind),
    /// Settings, at Branches.
    BranchSettings,
    /// The error feedback form, linked to the error report that was sent (if
    /// any), with the agent and the fixed category of its error.
    Feedback {
        error_event: Option<String>,
        agent: Option<String>,
        category: Option<String>,
    },
    /// A link a teammate's find points at, in the system browser.
    #[cfg(feature = "team")]
    Url(String),
    /// The Team tab: where a request from an admin waits for an answer.
    #[cfg(feature = "team")]
    Team,
    /// A message from the Arakun service's operator to the account, by its
    /// id, with the link it came with: opening or putting it away reads it.
    Notice {
        id: String,
        url: Option<String>,
    },
    /// A bot's page, by the bot's id.
    #[cfg(feature = "bots")]
    Bot(String),
}

impl Open {
    pub(super) fn key(&self) -> SharedString {
        match self {
            Open::Session(id) => id.clone(),
            Open::Runs { root, run: None } => format!("open:runs:{}", root.display()).into(),
            Open::Runs {
                root,
                run: Some(run),
            } => format!("open:run:{run}:{}", root.display()).into(),
            Open::Branches { root } => format!("open:branches:{}", root.display()).into(),
            Open::Terminal { env, number } => {
                format!("open:terminal:{number}:{}", env.display()).into()
            }
            Open::GitHub(None) => "open:github".into(),
            Open::GitHub(Some(thread)) => format!("open:github:{thread}").into(),
            Open::Pilot(id) => format!("open:pilot:{id}").into(),
            #[cfg(feature = "coderlabs")]
            Open::Task(id) => format!("open:task:{id}").into(),
            #[cfg(feature = "cloudflare")]
            Open::Cloudflare => "open:cloudflare".into(),
            Open::Usage => "open:usage".into(),
            Open::Automation(id) => format!("open:automation:{id}").into(),
            Open::Install(kind) => format!("open:install:{}", kind.id()).into(),
            Open::BranchSettings => "open:settings:branches".into(),
            Open::Feedback {
                error_event: None,
                agent: None,
                category: None,
            } => "open:feedback".into(),
            // None is an empty part: ids and categories hold no ":".
            Open::Feedback {
                error_event,
                agent,
                category,
            } => format!(
                "open:feedback:{}:{}:{}",
                error_event.as_deref().unwrap_or(""),
                agent.as_deref().unwrap_or(""),
                category.as_deref().unwrap_or("")
            )
            .into(),
            #[cfg(feature = "team")]
            Open::Url(url) => format!("open:url:{url}").into(),
            #[cfg(feature = "team")]
            Open::Team => "open:team".into(),
            #[cfg(feature = "bots")]
            Open::Bot(id) => format!("open:bot:{id}").into(),
            // The id holds no ":"; the link goes last, whatever it holds.
            Open::Notice { id, url } => {
                format!("open:notice:{id}:{}", url.as_deref().unwrap_or("")).into()
            }
        }
    }

    /// `None`: an `open:…` this build doesn't know.
    fn parse(key: &str) -> Option<Open> {
        let Some(what) = key.strip_prefix("open:") else {
            return Some(Open::Session(key.to_string().into()));
        };
        let (kind, rest) = what.split_once(':').unwrap_or((what, ""));
        match (kind, rest) {
            ("runs", root) if !root.is_empty() => Some(Open::Runs {
                root: root.into(),
                run: None,
            }),
            ("run", rest) => {
                let (run, root) = rest.split_once(':')?;
                Some(Open::Runs {
                    root: root.into(),
                    run: Some(run.parse().ok()?),
                })
            }
            ("branches", root) if !root.is_empty() => Some(Open::Branches { root: root.into() }),
            ("terminal", rest) => {
                let (number, env) = rest.split_once(':')?;
                Some(Open::Terminal {
                    env: env.into(),
                    number: number.parse().ok()?,
                })
            }
            ("github", "") => Some(Open::GitHub(None)),
            ("github", thread) => Some(Open::GitHub(Some(thread.to_string()))),
            ("pilot", id) if !id.is_empty() => Some(Open::Pilot(id.to_string())),
            #[cfg(feature = "coderlabs")]
            ("task", id) if !id.is_empty() => Some(Open::Task(id.to_string())),
            #[cfg(feature = "cloudflare")]
            ("cloudflare", "") => Some(Open::Cloudflare),
            ("usage", "") => Some(Open::Usage),
            ("automation", id) => Some(Open::Automation(id.parse().ok()?)),
            ("install", id) => crate::agent::AgentKind::parse(id).map(Open::Install),
            ("settings", "branches") => Some(Open::BranchSettings),
            ("feedback", "") => Some(Open::Feedback {
                error_event: None,
                agent: None,
                category: None,
            }),
            ("feedback", rest) => {
                let mut part = rest.splitn(3, ':');
                let mut next = || part.next().filter(|p| !p.is_empty()).map(str::to_string);
                Some(Open::Feedback {
                    error_event: next(),
                    agent: next(),
                    category: next(),
                })
            }
            #[cfg(feature = "team")]
            ("team", "") => Some(Open::Team),
            #[cfg(feature = "bots")]
            ("bot", id) if !id.is_empty() => Some(Open::Bot(id.to_string())),
            ("notice", rest) => {
                let (id, url) = rest.split_once(':')?;
                notice_id_ok(id).then(|| Open::Notice {
                    id: id.to_string(),
                    url: (!url.is_empty()).then(|| url.to_string()),
                })
            }
            #[cfg(feature = "team")]
            ("url", url) if url.starts_with("https://") || url.starts_with("http://") => {
                Some(Open::Url(url.to_string()))
            }
            _ => None,
        }
    }
}

/// What an operator's notice id may hold: letters, digits, `-` and `_`. Its
/// key splits at the first `:` after it, so one with any other character
/// could name another notice; such a notice is not shown.
fn notice_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The operator's notices that may show, each with what its "View" opens
/// and its text. One whose id fails `notice_id_ok` is left out.
fn notice_opens(notices: &[crate::cloud::Notice]) -> Vec<(Open, String)> {
    notices
        .iter()
        .filter(|n| notice_id_ok(&n.id))
        .map(|n| {
            let open = Open::Notice {
                id: n.id.clone(),
                url: n.url.clone(),
            };
            (open, n.text.clone())
        })
        .collect()
}

/// Sends `alert` when the island is connected; while it isn't, the link
/// would drop it, so it isn't sent and the caller tells it some other way.
/// The Inbox keeps the alert as it was; only what goes on screen is masked.
fn send_alert(
    tx: &crate::island_host::link::Sender,
    up: &AtomicBool,
    mut alert: isl::Alert,
) -> bool {
    alert.title = crate::redact::text(&alert.title).into_owned().into();
    alert.subtitle = crate::redact::text(&alert.subtitle).into_owned().into();
    up.load(Ordering::Relaxed) && tx.send(ToIsland::Alert { alert })
}

/// What the island is told when this app lets go of it: to quit, when the
/// setting was turned off while the app was linked to it. The host is a
/// process of its own with no window to close and no Dock icon, so otherwise
/// it would stay on screen. Not when the app never linked to it (a start with
/// the setting already off): that island was started by someone else.
fn farewell(linked: bool, enabled: bool) -> Option<ToIsland> {
    (linked && !enabled).then_some(ToIsland::Quit)
}

/// One request to the island, off this thread: it waits for the answer.
fn tell_once(msg: ToIsland) {
    #[cfg(any(unix, windows))]
    std::thread::spawn(move || {
        if let Err(e) = crate::island_host::proto::request(&msg) {
            eprintln!("arakun: island: {e}");
        }
    });
    #[cfg(not(any(unix, windows)))]
    let _ = msg;
}

/// `feed`, unless the island already shows it.
fn changed(sent: &mut Option<isl::Feed>, feed: isl::Feed) -> Option<isl::Feed> {
    if sent.as_ref() == Some(&feed) {
        return None;
    }
    *sent = Some(feed.clone());
    Some(feed)
}

impl Shell {
    /// As the app quits to start again: the island outlives the app and would
    /// go on with the old build (on Linux a deleted binary), so it quits and
    /// the next app starts the installed one. An island this app never linked
    /// to is left alone. The link goes first, or its thread would start an
    /// island of its own. Windows does not start the app again.
    pub(super) fn restart_island(&mut self) {
        #[cfg(unix)]
        if self.island.take().is_some() {
            crate::island_host::link::quit();
        }
    }

    /// Connects to the island to match Settings, starting it when none runs.
    pub(crate) fn sync_island(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The island is a window of its own, above all others: the test arakun
        // of `arakun dev` would put one on the person's screen.
        let dev = (cfg!(windows) && crate::dev::size().is_some()) || crate::dev::hidden();
        let want = crate::island::enabled() && crate::island::supported(cx) && !dev;
        if !want {
            if crate::island::enabled() && !dev {
                log_once(
                    // l10n: a log line
                    "arakun: no Dynamic Island: it needs macOS, or Linux on Wayland with layer-shell",
                );
            }
            if let Some(msg) = farewell(self.island.is_some(), crate::island::enabled()) {
                tell_once(msg);
            }
            self.island = None;
            return;
        }
        if self.island.is_some() {
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            use futures::StreamExt as _;
            let (tx, mut presses, up) = crate::island_host::link::connect(true);
            let events = cx.spawn_in(window, async move |this, cx| {
                while let Some(ev) = presses.next().await {
                    let handled = this.update_in(cx, |this, window, cx| match ev {
                        FromIsland::View { key } | FromIsland::Row { key } => {
                            this.open_from_island(key, window, cx)
                        }
                        FromIsland::Front => crate::background::show(window),
                        FromIsland::Stop { key } => this.stop_from_island(&key, window, cx),
                        FromIsland::Inbox => {
                            crate::background::show(window);
                            let corner = gpui::point(px(0.), px(0.));
                            this.open_view(crate::sidebar::View::Inbox, corner, window, cx);
                        }
                        FromIsland::Settings => {
                            crate::background::show(window);
                            this.open_settings(window, cx);
                        }
                        FromIsland::Show { show } => {
                            isl::set_show(show);
                            this.after_setting(crate::settings_registry::Id::Island, window, cx);
                        }
                        FromIsland::Answer { key, req, answer } => {
                            this.answer_from_island(&key, &req, answer, cx)
                        }
                        // "Later" puts a message of the operator away for good.
                        FromIsland::Later { key } => {
                            if let Some(Open::Notice { id, .. }) = Open::parse(&key) {
                                this.teams.update(cx, |t, cx| t.read_notice(&id, cx));
                            }
                        }
                    });
                    if handled.is_err() {
                        break;
                    }
                }
            });
            let (wake_feed, mut feed_rx) = futures::channel::mpsc::unbounded();
            let feed = cx.spawn_in(window, async move |this, cx| {
                loop {
                    let has_rows = this
                        .update_in(cx, |this, _, _| {
                            this.island
                                .as_ref()
                                .and_then(|l| l.sent.as_ref())
                                .is_some_and(|f| !f.rows.is_empty())
                        })
                        .unwrap_or(false);
                    let wait = if has_rows { FEED_EVERY } else { FEED_IDLE };
                    let timer = std::pin::pin!(cx.background_executor().timer(wait));
                    futures::future::select(timer, feed_rx.next()).await;
                    if this
                        .update_in(cx, |this, window, cx| this.feed_island(window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            self.island = Some(IslandLink {
                tx,
                up,
                sent: None,
                _events: events,
                _feed: feed,
                wake_feed,
                seen: HashMap::new(),
            });
            self.feed_island(window, cx);
        }
    }

    /// "Show the island": brings out one that hides while nothing needs
    /// the user, for a few seconds. The link drops it while the island is away.
    pub(super) fn reveal_island(&self) {
        if let Some(link) = &self.island {
            link.tx.send(ToIsland::Reveal);
        }
    }

    /// "View", a row or a click on a desktop notification: the window in front, at the
    /// session or what the notice is about.
    pub(crate) fn open_from_island(
        &mut self,
        key: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::background::show(window);
        match Open::parse(&key) {
            Some(Open::Session(id)) => {
                let found = self.projects.iter().enumerate().find_map(|(pi, p)| {
                    p.environments
                        .iter()
                        .position(|e| e.session_index(&id).is_some())
                        .map(|ei| (pi, ei))
                });
                if let Some((pi, ei)) = found {
                    self.open_session_at(pi, ei, id, window, cx);
                }
            }
            Some(Open::Runs { root, run }) => {
                if self.show_project(&root, window, cx) {
                    self.open_runs_tab(run, window, cx);
                }
            }
            Some(Open::Branches { root }) => {
                if self.show_project(&root, window, cx) {
                    self.open_branches_tab(window, cx);
                }
            }
            Some(Open::Terminal { env, number }) => self.show_terminal(&env, number, window, cx),
            Some(Open::GitHub(thread)) => self.open_github_notice(thread, window, cx),
            Some(Open::Pilot(id)) => self.open_pilot_notice(&id, window, cx),
            #[cfg(feature = "coderlabs")]
            Some(Open::Task(id)) => {
                self.open_tasks_tab(window, cx);
                self.tasks_view.update(cx, |v, cx| v.select_task(&id, cx));
            }
            #[cfg(feature = "cloudflare")]
            Some(Open::Cloudflare) => self.open_cloudflare_tab(window, cx),
            Some(Open::Usage) => self.open_usage_tab(window, cx),
            Some(Open::Automation(id)) => self.open_automation(id, window, cx),
            Some(Open::Install(kind)) => cx.open_url(kind.install_url()),
            Some(Open::Feedback {
                error_event,
                agent,
                category,
            }) => self.open_error_feedback(error_event, agent, category, window, cx),
            Some(Open::BranchSettings) => {
                // An open dialog stays, with what was typed in it.
                if let Some((super::Modal::Settings(dialog), _)) = &self.modal {
                    dialog.update(cx, |d, cx| d.show_branches(cx));
                } else {
                    crate::settings_view::start_on_branches();
                    self.open_settings(window, cx);
                }
            }
            #[cfg(feature = "team")]
            Some(Open::Url(url)) => cx.open_url(&url),
            #[cfg(feature = "team")]
            Some(Open::Team) => self.open_team_tab(window, cx),
            #[cfg(feature = "bots")]
            Some(Open::Bot(id)) => {
                let _ = self.run_action(
                    crate::actions::Act::OpenBot(id),
                    crate::actions::Caller::Person,
                    None,
                    window,
                    cx,
                );
            }
            Some(Open::Notice { id, url }) => {
                if let Some(url) = url.filter(|u| u.starts_with("https://")) {
                    cx.open_url(&url);
                }
                self.teams.update(cx, |t, cx| t.read_notice(&id, cx));
            }
            None => {}
        }
    }

    /// The operator's messages to the account that `/me` listed, each shown
    /// once as a notice. One already in the Inbox is not shown again: it is
    /// read there, or put away on the island.
    pub(super) fn account_notices(&mut self, cx: &mut Context<Self>) {
        let notices = notice_opens(self.teams.read(cx).notices());
        for (open, text) in notices {
            let key = open.key();
            let shown = self
                .notices
                .borrow()
                .notices
                .iter()
                .any(|kept| kept.key == key.as_ref());
            if !shown {
                self.notify(AlertKind::Info, "Arakun", &text, Some(open), cx);
            }
        }
    }

    /// The error form, with what links its answer to the error.
    pub(super) fn open_error_feedback(
        &mut self,
        error_event: Option<String>,
        agent: Option<String>,
        category: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use serde_json::Value;
        let extra = [
            ("error_event", error_event),
            ("agent", agent),
            ("category", category),
        ]
        .into_iter()
        .filter_map(|(k, v)| Some((k.to_string(), Value::from(v?))))
        .collect();
        let survey = crate::surveys::store::builtin(&crate::surveys::ids::ERROR);
        self.open_survey(survey, crate::telemetry::Source::Error, extra, window, cx);
    }

    /// The project at `root` in front, if it is still open.
    pub(super) fn show_project(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pi) = self.projects.iter().position(|p| p.path == root) else {
            return false;
        };
        if pi != self.active_project {
            self.select_project(pi, window, cx);
        }
        true
    }

    /// A notice that isn't about a session's turn (CI, a deploy, a limit, a
    /// task…): a card on the island when it is there, else a desktop
    /// notification. `open`: what the card's "View" shows; without it the card
    /// has no buttons and leaves by itself.
    pub(super) fn notify(
        &self,
        kind: AlertKind,
        title: &str,
        body: &str,
        open: Option<Open>,
        cx: &mut Context<Self>,
    ) {
        self.notify_from(kind, title, body, open, None, "", cx);
    }

    /// A notice with a picture (a file on disk) and the logo of the service it
    /// comes from (`github`), either of them optional.
    pub(super) fn notify_from(
        &self,
        kind: AlertKind,
        title: &str,
        body: &str,
        open: Option<Open>,
        image: Option<&std::path::Path>,
        brand: &str,
        cx: &mut Context<Self>,
    ) {
        self.notify_full(kind, title, body, "", open, image, brand, cx);
    }

    /// `notify_from` that also keeps `full` (the whole text, when `body` is
    /// only its start) in the Inbox.
    pub(super) fn notify_full(
        &self,
        kind: AlertKind,
        title: &str,
        body: &str,
        full: &str,
        open: Option<Open>,
        image: Option<&std::path::Path>,
        brand: &str,
        cx: &mut Context<Self>,
    ) {
        let key = open.map(|o| o.key()).unwrap_or_default();
        let alert = isl::Alert {
            key: key.clone(),
            kind,
            title: title.to_string().into(),
            subtitle: brief(body).into(),
            req: SharedString::default(),
            image: image
                .map(|p| p.display().to_string())
                .unwrap_or_default()
                .into(),
            brand: brand.to_string().into(),
            ask: None,
        };
        self.announce(spoken(title, &brief(body)), cx);
        if !self.show_alert_full(alert, full, cx) {
            super::sessions::send_notification(&key, title, body, kind == AlertKind::Failure, cx);
        }
    }

    /// Says `text` to screen readers, politely: after what they say now,
    /// without moving focus. The shell's live region (`ui::announcer`) speaks it.
    pub(super) fn announce(&self, text: String, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let mut announced = self.announced.borrow_mut();
        announced.0 += 1;
        announced.1 = text.into();
        cx.notify();
    }

    /// A card already made, when the island is connected; `false` and the
    /// caller tells it some other way.
    #[cfg(feature = "team")]
    pub(super) fn island_card(&self, alert: isl::Alert) -> bool {
        self.island
            .as_ref()
            .is_some_and(|link| send_alert(&link.tx, &link.up, alert))
    }

    /// Keeps `alert` in the history, then shows it on the island when it is
    /// connected; `false` and the caller tells it some other way. Every notice
    /// the shell shows goes through here, so the Inbox misses none.
    pub(super) fn show_alert(&self, alert: isl::Alert, cx: &mut Context<Self>) -> bool {
        self.show_alert_full(alert, "", cx)
    }

    fn show_alert_full(&self, alert: isl::Alert, full: &str, cx: &mut Context<Self>) -> bool {
        self.record(&alert, full, cx);
        self.island
            .as_ref()
            .is_some_and(|link| send_alert(&link.tx, &link.up, alert))
    }

    fn record(&self, alert: &isl::Alert, full: &str, cx: &mut Context<Self>) {
        let mut notice = crate::notices::Notice::from_alert(alert, model::unix_now());
        notice.body = crate::notices::cap_body(full);
        let mut history = self.notices.borrow_mut();
        if history.push(notice) {
            crate::notices::store(&mut history);
            cx.notify();
        }
    }

    /// Hands the island what every session is up to, when that changed.
    pub(super) fn feed_island(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(mut link) = self.island.take() else {
            return;
        };
        let now = model::unix_now();
        let mut rows = Vec::new();
        #[cfg(feature = "bots")]
        let mut of_bots = super::bot_runs::BotSessions::default();
        for (p, _env, s) in self.projects.iter().flat_map(|p| {
            let envs = p.environments.iter();
            envs.flat_map(move |e| e.sessions.iter().map(move |s| (p, e, s)))
        }) {
            if let Some(live) = &s.live {
                link.seen
                    .insert(s.id.clone(), seen(s, live.thread.read(cx)));
            }
            let recent = now.saturating_sub(s.updated) < RECENT_SECS;
            let status = match s.status {
                Status::Working => isl::Status::Working,
                // Its opener answers it: it works on, as far as the person goes.
                Status::NeedsInput if s.attention() != Status::NeedsInput => isl::Status::Working,
                Status::NeedsInput => isl::Status::Waiting,
                Status::Error if recent => isl::Status::Error,
                Status::Idle if recent && link.seen.contains_key(&s.id) => isl::Status::Done,
                _ => continue,
            };
            let shown = link.seen.get(&s.id).cloned().unwrap_or_else(|| Seen {
                model: s.agent.label().into(),
                doing: s.title.clone(),
                elapsed: SharedString::default(),
                cost: SharedString::default(),
                usd: 0.,
            });
            let name = session_name(&s.title);
            let usd = shown.usd;
            let row = isl::Row {
                key: s.id.clone(),
                status,
                model: shown.model,
                // A session with nothing to say yet says its name.
                doing: if name.as_ref() == shown.doing.as_ref() {
                    SharedString::default()
                } else {
                    shown.doing
                },
                name,
                project: p.name.clone(),
                elapsed: shown.elapsed,
                cost: shown.cost,
                updated: s.updated,
                stops: cfg!(windows)
                    && s.live.is_some()
                    && matches!(status, isl::Status::Working | isl::Status::Waiting),
            };
            // A bot is one row, whatever sessions it has.
            #[cfg(feature = "bots")]
            let row = match self.bot_behind_session(&_env.path, s) {
                Some(id) => {
                    of_bots.entry(id).or_default().push((row, usd));
                    continue;
                }
                None => row,
            };
            let _ = usd;
            rows.push(row);
        }
        rows.extend(self.program_rows(now, cx));
        #[cfg(feature = "bots")]
        rows.extend(self.bot_rows(&of_bots));
        isl::sort_rows(&mut rows);
        let today = crate::platform::local_time(now).map(|t| (t.year, t.month, t.day));
        let spent: f64 = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .filter(|s| {
                crate::platform::local_time(s.updated).map(|t| (t.year, t.month, t.day)) == today
            })
            .filter_map(|s| link.seen.get(&s.id))
            .map(|seen| seen.usd)
            .sum();
        let feed = isl::Feed {
            rows: rows
                .into_iter()
                .map(|mut r| {
                    r.doing = crate::redact::text(&r.doing).into_owned().into();
                    r.name = crate::redact::text(&r.name).into_owned().into();
                    r.project = crate::redact::text(&r.project).into_owned().into();
                    r
                })
                .collect(),
            today: (spent > 0.).then(|| crate::agent::fmt_cost(spent, "USD", false).into()),
            viewing: window
                .is_window_active()
                .then(|| self.active_session_id())
                .flatten(),
            reduce_motion: Some(cx.reduce_motion()),
            show: Some(crate::island::show()),
        };
        let wake =
            !feed.rows.is_empty() && link.sent.as_ref().is_none_or(|prev| prev.rows.is_empty());
        if let Some(feed) = changed(&mut link.sent, feed) {
            let _ = link.tx.send(ToIsland::Feed { feed });
        }
        if wake {
            let _ = link.wake_feed.unbounded_send(());
        }
        self.island = Some(link);
    }

    /// The programs in dock terminals that said how they are doing, as the
    /// island lists sessions.
    fn program_rows(&self, now: u64, cx: &App) -> Vec<isl::Row> {
        use crate::terminal::osc::State;
        let mut rows = Vec::new();
        let envs = self
            .projects
            .iter()
            .flat_map(|p| p.environments.iter().map(move |e| (p, e)));
        for (p, env) in envs {
            for tab in &env.terminals {
                let Some((record, since)) = &tab.program else {
                    continue;
                };
                let recent = now.saturating_sub(*since) < RECENT_SECS;
                let status = match record.state() {
                    State::Working => isl::Status::Working,
                    State::Blocked => isl::Status::Waiting,
                    State::Error if recent => isl::Status::Error,
                    State::Done if recent => isl::Status::Done,
                    _ => continue,
                };
                let title: SharedString = tab.terminal.read(cx).title();
                let text = |t: &Option<String>| t.clone().map(SharedString::from);
                rows.push(isl::Row {
                    key: Open::Terminal {
                        env: env.path.clone(),
                        number: tab.number,
                    }
                    .key(),
                    status,
                    model: text(&record.app).unwrap_or_else(|| title.clone()),
                    name: SharedString::default(),
                    project: p.name.clone(),
                    doing: text(&record.msg)
                        .or_else(|| text(&record.title))
                        .unwrap_or(title),
                    elapsed: SharedString::default(),
                    cost: SharedString::default(),
                    updated: *since,
                    stops: false,
                });
            }
        }
        rows
    }

    /// "Stop" on a row of the island's list, like the composer's: the turn
    /// ends and the session stays, to go on with later.
    fn stop_from_island(&mut self, id: &SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .find_map(|e| {
                let s = e.sessions.iter().find(|s| s.id == *id)?;
                Some((e.path.clone(), s.live.as_ref()?.thread.clone()))
            });
        let Some((path, thread)) = found else {
            return;
        };
        if thread.read(cx).is_starting() {
            self.call_off(&path, id, window, cx);
        } else {
            thread.update(cx, |t, cx| t.cancel(cx));
        }
        cx.notify();
    }

    /// An answer clicked on the island. It counts only for the request the
    /// card showed: one answered elsewhere since, or a newer one, is left alone.
    fn answer_from_island(
        &mut self,
        id: &SharedString,
        req: &str,
        answer: isl::Answer,
        cx: &mut Context<Self>,
    ) {
        let Some((title, thread)) = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .find(|s| s.id == *id)
            .and_then(|s| Some((s.title.clone(), s.live.as_ref()?.thread.clone())))
        else {
            return;
        };
        let answered = thread.update(cx, |t, cx| {
            let Some(way) = way_to_answer(t, req, answer) else {
                return false;
            };
            match way {
                Way::Option(option) => t.respond_permission(&option, cx),
                Way::Words(words) => return t.answer_question(vec![words], cx),
            }
            true
        });
        if !answered {
            // l10n: the log.
            eprintln!("arakun: island: {id} no longer waits for {req}");
            return;
        }
        cx.notify();
        // The next one of several waited behind it, and says nothing of its own.
        let t = thread.read(cx);
        if t.pending_permission().is_some() || t.pending_question().is_some() {
            let alert = self.session_alert(id, &thread, Kind::Input, &title, cx);
            self.show_alert(alert, cx);
        }
    }

    /// Whether the session, or its project, was muted from the island's list.
    /// The island keeps its own cards away; this is for what stands in for it.
    pub(super) fn is_muted(&self, env: &Path, id: &str, kind: AlertKind) -> bool {
        let project = self
            .projects
            .iter()
            .find(|p| p.environments.iter().any(|e| e.path == env))
            .map_or("", |p| p.name.as_ref());
        crate::settings::read(|s| {
            isl::silences(
                &s.general.island_muted,
                id,
                project,
                kind,
                model::unix_now(),
            )
        })
    }

    /// The card for a turn that ended, a question, or a failure.
    pub(super) fn session_alert(
        &self,
        id: &SharedString,
        thread: &Entity<Thread>,
        notice: Kind,
        title: &str,
        cx: &App,
    ) -> isl::Alert {
        let t = thread.read(cx);
        // With several sessions on one model, its name says which one it is.
        let model = match session_name(title) {
            name if name.is_empty() => model_label(t, None),
            name => name.to_string(),
        };
        // A bot goes by its name, whatever its session is called.
        #[cfg(feature = "bots")]
        let model = self.bot_in(t.cwd()).map_or(model, |l| l.bot.name.clone());
        let (kind, head, line) = match notice {
            Kind::Done => {
                let reply = last_text(t.entries()).map(brief).filter(|b| !b.is_empty());
                (
                    AlertKind::Finished,
                    t!("island-alert-finished", model = &model),
                    reply,
                )
            }
            Kind::Input => (
                AlertKind::Input,
                t!("island-alert-input", model = &model),
                waiting_on(t, brief),
            ),
            Kind::Error => (
                AlertKind::Error,
                t!("island-alert-failed", model = &model),
                error_line(t, brief),
            ),
        };
        let mut alert = isl::Alert {
            key: id.clone(),
            kind,
            title: head,
            subtitle: line
                // On Windows the title of the card names it already.
                .unwrap_or_else(|| {
                    if cfg!(windows) {
                        String::new()
                    } else {
                        one_line(title)
                    }
                })
                .into(),
            req: SharedString::default(),
            image: SharedString::default(),
            brand: SharedString::default(),
            ask: None,
        };
        if notice == Kind::Input
            && cfg!(windows)
            && let Some(asked) = asked(t)
        {
            let project = self
                .projects
                .iter()
                .find(|p| {
                    p.environments
                        .iter()
                        .any(|e| e.sessions.iter().any(|s| s.id == *id))
                })
                .map(|p| p.name.to_string())
                .unwrap_or_default();
            alert.req = asked.req.into();
            (alert.title, alert.subtitle, alert.ask) = match asked.what {
                What::Permission(wants, what) => (
                    model.into(),
                    wants.says(&project),
                    Some(isl::Ask::Permission(what.into())),
                ),
                What::Question(question, choices) => (
                    t!("island-ask-question", session = &model),
                    question.into(),
                    Some(isl::Ask::Choices(
                        choices.into_iter().map(SharedString::from).collect(),
                    )),
                ),
            };
        }
        alert
    }
}

/// How an answer from the island reaches the agent.
enum Way {
    /// A permission's option, by its id.
    Option(String),
    /// A question's choice, as the agent wrote it.
    Words(String),
}

/// What `answer` means for what `t` waits on now. `None` when that isn't
/// `req`, or doesn't take such an answer.
fn way_to_answer(t: &Thread, req: &str, answer: isl::Answer) -> Option<Way> {
    let asked = asked(t).filter(|a| a.req == req)?;
    let allow = match (&asked.what, answer) {
        (What::Permission(..), isl::Answer::Allow) => true,
        (What::Permission(..), isl::Answer::Reject) => false,
        (What::Question(_, choices), isl::Answer::Choice(i)) => {
            return choices.get(i).cloned().map(Way::Words);
        }
        _ => return None,
    };
    // Once only: `asked` made sure there is such an option.
    t.pending_permission()?
        .options
        .iter()
        .find(|o| o.kind == if allow { "allow_once" } else { "reject_once" })
        .map(|o| Way::Option(o.id.clone()))
}

/// A request the island's card can show whole and answer.
#[derive(Debug, PartialEq)]
struct Asked {
    /// The tool call's id, which comes back with the answer.
    req: String,
    what: What,
}

#[derive(Debug, PartialEq)]
enum What {
    Permission(Wants, String),
    Question(String, Vec<String>),
}

/// What a permission is for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wants {
    Run,
    Read,
    Edit,
    Delete,
    Fetch,
}

impl Wants {
    fn says(self, project: &str) -> SharedString {
        match self {
            Wants::Run => t!("island-ask-run", project = project),
            Wants::Read => t!("island-ask-read", project = project),
            Wants::Edit => t!("island-ask-edit", project = project),
            Wants::Delete => t!("island-ask-delete", project = project),
            Wants::Fetch => t!("island-ask-fetch", project = project),
        }
    }
}

/// The longest command and question a card takes.
const COMMAND_CHARS: usize = 150;
const QUESTION_CHARS: usize = 400;

/// What `t` waits on, when the card can show all of it: phones answer the same
/// ones (`phone::notify::reply`), which leaves out plans, secret files,
/// passwords and long questionnaires. Of a permission only a command, a file
/// or an address, since a tool's title may leave its arguments out.
fn asked(t: &Thread) -> Option<Asked> {
    use crate::phone::notify;
    let (permission, question) = (t.pending_permission(), t.pending_question());
    notify::reply(permission, question)?;
    if let Some(p) = permission {
        let call = t.entries().iter().rev().find_map(|e| match &**e {
            Entry::Tool(call) if call.id == p.tool_call_id => Some(call),
            _ => None,
        })?;
        let (wants, what) = wanted(&call.kind, call.raw_input.as_ref(), &call.locations)?;
        return plain_to_see(&what, COMMAND_CHARS).then(|| Asked {
            req: p.tool_call_id.clone(),
            what: What::Permission(wants, what),
        });
    }
    let q = question?;
    let only = q.questions.first()?;
    let words = all_of(&only.question);
    let shown = plain_to_see(&words, QUESTION_CHARS)
        && only.options.iter().all(|o| plain_to_see(o, QUESTION_CHARS));
    shown.then(|| Asked {
        req: q.tool_call_id.clone(),
        what: What::Question(words, only.options.clone()),
    })
}

/// A question as the card says it: every line of it, one after the other.
fn all_of(question: &str) -> String {
    let words: Vec<_> = question.split_whitespace().collect();
    words.join(" ").replace(['`', '*'], "")
}

/// What a tool call of this kind works on, in full.
fn wanted(
    kind: &str,
    input: Option<&serde_json::Value>,
    files: &[PathBuf],
) -> Option<(Wants, String)> {
    let text = |key: &str| Some(input?.get(key)?.as_str()?.to_string());
    let file = || match files {
        [only] => Some(only.display().to_string()),
        _ => None,
    };
    Some(match kind {
        // Out of its sandbox a command can do more than the card would say.
        "execute" if input?.get("dangerouslyDisableSandbox") == Some(&true.into()) => return None,
        "execute" => (Wants::Run, text("command")?),
        "fetch" => (Wants::Fetch, text("url")?),
        "read" => (Wants::Read, file()?),
        "edit" => (Wants::Edit, file()?),
        "delete" => (Wants::Delete, file()?),
        _ => return None,
    })
}

/// Whether the card shows `text` as it is: short, on one line, with nothing
/// invisible or that turns the reading order around, and no secret in it.
fn plain_to_see(text: &str, most: usize) -> bool {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    !text.trim().is_empty()
        && text.chars().count() <= most
        && !text.contains(hidden)
        && crate::secrets::scrub(text) == text
}

/// What the island calls a session on Windows; empty elsewhere, where it names
/// the model.
fn session_name(title: &str) -> SharedString {
    if cfg!(windows) {
        one_line(title).into()
    } else {
        SharedString::default()
    }
}

/// A notice as one sentence to say: "Checks failed. Fix the login form".
fn spoken(title: &str, body: &str) -> String {
    let title = title.trim().trim_end_matches('.');
    let body = body.trim();
    match (title.is_empty(), body.is_empty()) {
        (_, true) => title.to_string(),
        (true, false) => body.to_string(),
        (false, false) => format!("{title}. {body}"),
    }
}

/// What screen readers hear when a session ends its turn, needs the user or
/// fails. `place` is where it runs ("arakun/bold-valley"), left out for the
/// session on screen: there it is plain which one.
pub(super) fn session_spoken(kind: Kind, agent: &str, place: Option<&str>) -> String {
    match place {
        None => match kind {
            Kind::Done => t!("island-spoken-done").into(),
            Kind::Input => t!("island-spoken-input", agent = agent).into(),
            Kind::Error => t!("island-spoken-failed", agent = agent).into(),
        },
        Some(place) => match kind {
            Kind::Done => t!("island-spoken-done-in", agent = agent, place = place).into(),
            Kind::Input => t!("island-spoken-input-in", agent = agent, place = place).into(),
            Kind::Error => t!("island-spoken-failed-in", agent = agent, place = place).into(),
        },
    }
}

fn log_once(message: &str) {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("{message}");
    }
}

fn seen(s: &model::Session, t: &Thread) -> Seen {
    let elapsed = if t.is_busy() {
        t.turn_elapsed()
    } else {
        crate::agent::last_turn_ms(t.entries()).map(Duration::from_millis)
    };
    let doing = match t.status() {
        ThreadStatus::Error(_) => error_line(t, one_line),
        ThreadStatus::NeedsInput => waiting_on(t, one_line),
        _ if !t.is_busy() => last_reply(t.entries()).or_else(|| doing_now(t.entries())),
        _ => doing_now(t.entries()),
    };
    let usage = t.usage();
    let (cost, usd) = match &usage.cost {
        Some((amount, currency)) => (
            crate::agent::fmt_cost(*amount, currency, false),
            if currency.eq_ignore_ascii_case("USD") {
                *amount
            } else {
                0.
            },
        ),
        None => (String::new(), 0.),
    };
    Seen {
        model: model_label(t, Some(s)).into(),
        doing: doing.unwrap_or_else(|| one_line(&s.title)).into(),
        elapsed: elapsed.map(isl::fmt_elapsed).unwrap_or_default().into(),
        cost: cost.into(),
        usd,
    }
}

/// "GLM-5.3", "Opus 5.5": the model's own name, else the agent's.
fn model_label(t: &Thread, s: Option<&model::Session>) -> String {
    t.setting_label(Setting::Model)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("default"))
        .or_else(|| {
            s.and_then(|s| s.cli_model.as_deref())
                .map(|m| m.rsplit('/').next().unwrap_or(m).to_string())
        })
        .unwrap_or_else(|| t.kind().label().to_string())
}

/// What the agent is doing now: its latest tool call, else the latest of what
/// it thought or wrote, in the running (or last) turn.
fn doing_now(entries: &[Arc<Entry>]) -> Option<String> {
    for e in entries.iter().rev() {
        let line = match &**e {
            Entry::User { .. } => return None,
            Entry::Tool(call) => one_line(&call.title),
            Entry::Agent { text } | Entry::Thought { text } => text
                .lines()
                .rev()
                .map(one_line)
                .find(|l| !l.is_empty())
                .unwrap_or_default(),
            _ => continue,
        };
        if !line.is_empty() {
            return Some(line);
        }
    }
    None
}

/// What a live session's row says under its title while its turn runs or
/// waits: its question, its failure or its latest step. None once the turn
/// ended: the session's headline says that.
pub(super) fn live_line(t: &Thread) -> Option<String> {
    match t.status() {
        ThreadStatus::Error(_) => error_line(t, one_line),
        ThreadStatus::NeedsInput => waiting_on(t, one_line),
        _ if t.is_busy() => doing_now(t.entries()),
        _ => None,
    }
}

/// The turn's last reply, whole.
pub(super) fn last_text(entries: &[Arc<Entry>]) -> Option<&str> {
    entries
        .iter()
        .rev()
        .take_while(|e| !matches!(&***e, Entry::User { .. }))
        .find_map(|e| match &**e {
            Entry::Agent { text } if !text.trim().is_empty() => Some(text.as_str()),
            _ => None,
        })
}

/// The first line of the turn's last reply: what a finished turn's row says.
pub(super) fn last_reply(entries: &[Arc<Entry>]) -> Option<String> {
    last_text(entries).and_then(|text| text.lines().map(one_line).find(|l| !l.is_empty()))
}

/// What the agent waits on, as a row (`one_line`) or a card (`brief`) puts it.
fn waiting_on(t: &Thread, shape: fn(&str) -> String) -> Option<String> {
    if let Some(p) = t.pending_permission() {
        return Some(if p.plan.is_some() {
            t!("island-plan-ready").into()
        } else {
            shape(&p.title)
        });
    }
    if let Some(r) = t.pending_secret() {
        return Some(shape(&t!("island-asks-secret", secret = &r.label)));
    }
    t.pending_question()
        .and_then(|q| q.questions.first())
        .map(|q| shape(&q.question))
}

fn error_line(t: &Thread, shape: fn(&str) -> String) -> Option<String> {
    match t.status() {
        ThreadStatus::Error(msg) => Some(shape(&msg)).filter(|l| !l.is_empty()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_changes_are_said_with_where_they_happened() {
        let place = Some("arakun/bold-valley");
        assert_eq!(
            session_spoken(Kind::Input, "Claude Code", place),
            "Claude Code in arakun/bold-valley needs you"
        );
        assert_eq!(
            session_spoken(Kind::Error, "Codex", place),
            "Codex in arakun/bold-valley failed"
        );
        // The session on screen: no need to say which one.
        assert_eq!(session_spoken(Kind::Done, "Codex", None), "Turn finished");
        assert_eq!(
            spoken("Checks failed.", "Fix the login"),
            "Checks failed. Fix the login"
        );
        assert_eq!(spoken("Checks failed", " "), "Checks failed");
    }

    fn entry(v: serde_json::Value) -> Arc<Entry> {
        serde_json::from_value(v).unwrap()
    }

    fn user() -> Arc<Entry> {
        entry(serde_json::json!({"type": "user", "text": "go", "at": 0}))
    }

    fn tool(title: &str) -> Arc<Entry> {
        entry(
            serde_json::json!({"type": "tool", "id": "1", "title": title, "kind": "execute", "status": "in_progress"}),
        )
    }

    fn agent(text: &str) -> Arc<Entry> {
        entry(serde_json::json!({"type": "agent", "text": text}))
    }

    #[test]
    fn doing_now_is_the_latest_tool_or_text_of_the_turn() {
        let entries = [
            user(),
            agent("Voy a correr las pruebas."),
            tool("cargo test -p arakun"),
        ];
        assert_eq!(doing_now(&entries).as_deref(), Some("cargo test -p arakun"));
        let entries = [
            user(),
            tool("cargo test"),
            agent("Todo pasa.\n\n## Siguiente\n- revisar `rail.rs`\n"),
        ];
        assert_eq!(doing_now(&entries).as_deref(), Some("revisar rail.rs"));
        // Nothing yet in this turn: the last one's work does not count.
        let entries = [user(), tool("ls"), user()];
        assert_eq!(doing_now(&entries), None);
    }

    #[test]
    fn only_what_shows_whole_is_answered_on_the_island() {
        let input = serde_json::json!({"command": "npm test", "url": "https://a.dev"});
        let file = [PathBuf::from("src/a.rs")];
        let two = [PathBuf::from("a"), PathBuf::from("b")];
        assert_eq!(
            wanted("execute", Some(&input), &[]),
            Some((Wants::Run, "npm test".into()))
        );
        assert_eq!(
            wanted("edit", None, &file),
            Some((Wants::Edit, "src/a.rs".into()))
        );
        // The title of any other tool may leave out what it is called with.
        assert_eq!(wanted("other", Some(&input), &file), None);
        assert_eq!(wanted("edit", None, &two), None);
        assert_eq!(wanted("execute", None, &file), None);
        let free = serde_json::json!({"command": "ls", "dangerouslyDisableSandbox": true});
        assert_eq!(wanted("execute", Some(&free), &[]), None);

        assert!(plain_to_see("npm run test -- --watch=false", COMMAND_CHARS));
        assert!(!plain_to_see(&"a".repeat(151), COMMAND_CHARS));
        assert!(!plain_to_see("ls\nrm -rf /", COMMAND_CHARS));
        assert!(!plain_to_see("echo \u{202e}gnp.exe", COMMAND_CHARS));
        assert!(!plain_to_see("ls\u{200b}", COMMAND_CHARS));
        assert!(!plain_to_see(" ", COMMAND_CHARS));
    }

    #[test]
    fn a_question_is_said_whole_or_not_answered_on_the_card() {
        // Longer than a line of the list, which is cut.
        let long = "Which of these should go first? ".repeat(6);
        assert_eq!(all_of(&long), long.trim());
        assert!(plain_to_see(&all_of(&long), QUESTION_CHARS));
        assert_eq!(
            all_of("Delete `shop`?\n\nIt has **no** backup."),
            "Delete shop? It has no backup."
        );
        assert!(!plain_to_see(&all_of(&long.repeat(3)), QUESTION_CHARS));
    }

    #[test]
    fn last_reply_is_its_first_line() {
        let entries = [
            user(),
            agent("**Listo**: qkv m32 −0.4 µs\nmás detalle"),
            tool("git diff"),
        ];
        assert_eq!(
            last_reply(&entries).as_deref(),
            Some("Listo: qkv m32 −0.4 µs")
        );
        assert_eq!(last_reply(&[agent("viejo"), user()]), None);
    }

    #[test]
    fn turning_the_island_off_tells_it_to_quit() {
        assert_eq!(farewell(true, false), Some(ToIsland::Quit));
        // Still on (the platform has no island), or never linked to one.
        assert_eq!(farewell(true, true), None);
        assert_eq!(farewell(false, false), None);
    }

    #[test]
    fn only_a_changed_feed_goes_out() {
        let row = |status| isl::Row {
            key: "s1".into(),
            status,
            model: "Opus 5.5".into(),
            name: SharedString::default(),
            project: SharedString::default(),
            doing: "cargo test".into(),
            elapsed: "0:58".into(),
            cost: SharedString::default(),
            updated: 1,
            stops: false,
        };
        let feed = |status| isl::Feed {
            rows: vec![row(status)],
            today: None,
            viewing: None,
            reduce_motion: None,
            show: None,
        };
        let mut sent = None;
        assert!(changed(&mut sent, feed(isl::Status::Working)).is_some());
        assert!(changed(&mut sent, feed(isl::Status::Working)).is_none());
        assert!(changed(&mut sent, feed(isl::Status::Waiting)).is_some());
        let mut viewing = feed(isl::Status::Waiting);
        viewing.viewing = Some("s1".into());
        assert_eq!(changed(&mut sent, viewing.clone()), Some(viewing));
        // A new link starts with nothing sent.
        assert!(changed(&mut None, isl::Feed::default()).is_some());
    }

    #[test]
    fn a_finished_card_says_more_than_its_row() {
        let entries = [
            user(),
            agent(
                "Listo, el parche ya está.\nPasé `cargo test` y todo sale verde.\n\nOtro párrafo.",
            ),
            tool("git diff"),
        ];
        assert_eq!(
            last_reply(&entries).as_deref(),
            Some("Listo, el parche ya está.")
        );
        assert_eq!(
            last_text(&entries).map(brief).as_deref(),
            Some("Listo, el parche ya está. Pasé cargo test y todo sale verde. Otro párrafo.")
        );
        assert_eq!(last_text(&[user(), agent("  \n"), tool("ls")]), None);
    }

    #[test]
    fn notice_keys_never_pass_for_sessions() {
        let all = [
            Open::Session("6f1c2d".into()),
            Open::Runs {
                root: "/home/k/app".into(),
                run: None,
            },
            Open::Runs {
                root: "/home/k/my:app".into(),
                run: Some(1234567),
            },
            Open::Branches {
                root: "/home/k/app".into(),
            },
            Open::Terminal {
                env: "/home/k/my:app".into(),
                number: 3,
            },
            Open::GitHub(None),
            Open::GitHub(Some("27219075342".into())),
            Open::Pilot("brief-95-40a1b2c".into()),
            #[cfg(feature = "coderlabs")]
            Open::Task("tsk_9".into()),
            #[cfg(feature = "cloudflare")]
            Open::Cloudflare,
            Open::Usage,
            Open::Automation(7),
            Open::Install(crate::agent::AgentKind::Droid),
            Open::Install(crate::agent::AgentKind::WorkersAi),
            Open::BranchSettings,
            Open::Feedback {
                error_event: None,
                agent: None,
                category: None,
            },
            Open::Feedback {
                error_event: Some("0190-ab".into()),
                agent: Some("claude".into()),
                category: Some("rate limited".into()),
            },
            Open::Feedback {
                error_event: None,
                agent: Some("droid".into()),
                category: None,
            },
            #[cfg(feature = "team")]
            Open::Url("https://example.com/x/y?v=2".into()),
            #[cfg(feature = "team")]
            Open::Team,
            #[cfg(feature = "bots")]
            Open::Bot("pip-2".into()),
            Open::Notice {
                id: "n1".into(),
                url: Some("https://arakun.dev/news?a=1#b:c".into()),
            },
            Open::Notice {
                id: "n2".into(),
                url: None,
            },
        ];
        for open in all {
            let key = open.key();
            assert_eq!(
                key.starts_with("open:"),
                !matches!(open, Open::Session(_)),
                "{key}"
            );
            assert_eq!(Open::parse(&key), Some(open));
        }
        assert_eq!(
            Open::Runs {
                root: "/r".into(),
                run: Some(7)
            }
            .key()
            .as_ref(),
            "open:run:7:/r"
        );
        // From a newer build, or broken: only the window comes up.
        for key in [
            "open:deploys",
            "open:run:x:/r",
            "open:run:7",
            "open:terminal:x:/r",
            "open:terminal:3",
            "open:task:",
            "open:usage:more",
            "open:automation:",
            "open:automation:x",
            "open:pilot:",
            "open:notice:",
            "open:notice:n1",
            "open:notice::https://x",
            "open:notice:a b:",
        ] {
            assert_eq!(Open::parse(key), None, "{key}");
        }
    }

    #[test]
    fn a_notice_id_with_a_colon_is_never_taken_for_another() {
        assert!(notice_id_ok("n_1-A"));
        for bad in ["", "a:b", "a b", "a/b", "é"] {
            assert!(!notice_id_ok(bad), "{bad}");
        }
        // Were "a:b" let through, its key would read back as notice "a":
        // the account's notices leave it out, and keep one with a good id.
        let notice = |id: &str| crate::cloud::Notice {
            id: id.into(),
            text: format!("about {id}"),
            url: Some("https://x".into()),
        };
        let shown = notice_opens(&[notice("a:b"), notice("n1")]);
        assert_eq!(
            shown,
            [(
                Open::Notice {
                    id: "n1".into(),
                    url: Some("https://x".into())
                },
                "about n1".to_string()
            )]
        );
    }

    #[test]
    fn an_alert_waits_for_a_connected_island() {
        let alert = || isl::Alert {
            key: "open:usage".into(),
            kind: AlertKind::Warning,
            title: "Claude Code is at 80%".into(),
            subtitle: "5-hour window is filling up".into(),
            req: SharedString::default(),
            image: SharedString::default(),
            brand: SharedString::default(),
            ask: None,
        };
        let (tx, rx) = crate::island_host::link::test_channel();
        let up = AtomicBool::new(false);
        // Reconnecting: the link would drop it, so the desktop gets it instead.
        assert!(!send_alert(&tx, &up, alert()));
        assert!(rx.try_recv().is_err());
        up.store(true, Ordering::Relaxed);
        assert!(send_alert(&tx, &up, alert()));
        assert_eq!(rx.try_recv().ok(), Some(ToIsland::Alert { alert: alert() }));
        // The link's thread is gone.
        drop(rx);
        assert!(!send_alert(&tx, &up, alert()));
    }

    #[test]
    fn one_line_trims_and_cuts() {
        assert_eq!(
            one_line("\n  #  Título   con   espacios \nresto"),
            "Título con espacios"
        );
        let long = "a".repeat(200);
        assert_eq!(one_line(&long).chars().count(), 121);
    }
}
