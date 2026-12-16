//! Crash reports and anonymous usage counts, sent to Arakun's PostHog project
//! only after the user says yes.
//!
//! Nothing is sent until the user answers the question Arakun asks on first
//! launch (`telemetry_dialog`), and only what they agreed to: crash reports
//! (panics with their stack trace, agent errors) and usage counts are two
//! choices, kept in `app_dir/telemetry.json` and changed in Settings › Privacy.
//! `DO_NOT_TRACK=1` or `ARAKUN_TELEMETRY=0` turn both off and skip the
//! question; `ARAKUN_TELEMETRY=1` turns both on. While the question is open,
//! usage events wait in memory: sent if the answer is yes, dropped otherwise.
//!
//! Never a prompt, a reply or a file's contents. An agent's error is sent as
//! a fixed category, not its text (`category`). A panic's message is the one
//! text sent: it loses URLs, paths, emails and anything shaped like a secret
//! before it leaves the machine (`scrub`), and its other words go as they are. Usage events carry a random id
//! kept in `app_dir/telemetry-id`, not tied to any account, and create no
//! person profile. An error report carries it only when usage is on too;
//! otherwise it is a smaller report under an id for this launch (`Detail`).
//! Debug builds, tests and `arakun dev` send nothing.
//!
//! Events go to PostHog's capture API over the `ureq` client the app already
//! has, from one background thread; a panic is sent right away from the
//! panicking thread, since the process may not outlive it. The panic hook
//! itself is `crash`'s, which also keeps a crash log on this machine whatever
//! the answer was.
//!
//! What PostHog took is written to `app_dir/telemetry-sent.jsonl`, one event
//! per line, so Settings › Privacy can show the user all of it (`sent_events`).
//!
//! Feature use is counted on the machine and sent once a day as one
//! `daily usage` event (`counts`).
//!
//! Feedback is different. A survey response the user sends on purpose (user
//! and error feedback) goes out even if usage is off, because pressing Send is
//! the consent (`feedback_allowed`). Agent feedback and popover surveys still
//! need usage. `DO_NOT_TRACK` and `ARAKUN_TELEMETRY=0` block all of it, and a
//! response never waits in `hold`.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::t;

mod counts;

pub use counts::{Counter, Feature, count, first_use};

/// The project token: write-only, so it is safe in the binary. A build can
/// point at another project with `ARAKUN_POSTHOG_KEY` (empty turns it off).
pub(crate) const KEY: &str = match option_env!("ARAKUN_POSTHOG_KEY") {
    Some(key) => key,
    None => "phc_kXKrLfaWumKa3mfXcFVBCRpyKa6DZiUv7hCkQW2epLQZ",
};
pub(crate) const HOST: &str = match option_env!("ARAKUN_POSTHOG_HOST") {
    Some(host) => host,
    None => "https://us.i.posthog.com",
};

/// Usage events wait this long to go out together.
const BATCH_EVERY: Duration = Duration::from_secs(5);
/// Past this many queued events the oldest are dropped (PostHog unreachable).
const MAX_QUEUE: usize = 500;
/// Usage events kept while the first-launch question is open.
const MAX_HELD: usize = 100;
/// The frames nearest the panic that are kept.
const MAX_FRAMES: usize = 64;
/// How much of an error message is sent, after scrubbing.
const MAX_MESSAGE: usize = 300;
/// Event names a full error report lists, the newest last.
const RECENT_EVENTS: usize = 10;

/// What the user agreed to send.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consent {
    #[serde(default)]
    pub crashes: bool,
    #[serde(default)]
    pub usage: bool,
}

impl Consent {
    pub const ALL: Consent = Consent {
        crashes: true,
        usage: true,
    };
    pub const NONE: Consent = Consent {
        crashes: false,
        usage: false,
    };
}

/// What is sent right now; read by every capture and by the panic hook, so no
/// lock is taken there.
static CRASHES: AtomicBool = AtomicBool::new(false);
static USAGE: AtomicBool = AtomicBool::new(false);
static STARTED: OnceLock<()> = OnceLock::new();
/// Set while the first-launch question is open: usage events wait in memory
/// for the answer, so the launch and the setup that come before it still count
/// when the user says yes. A no, or quitting first, drops them unsent.
static HOLDING: AtomicBool = AtomicBool::new(false);
static LAUNCHED: OnceLock<std::time::Instant> = OnceLock::new();

/// Whether usage events and counts are kept now: usage is on, or the first
/// answer is still open.
fn counting() -> bool {
    USAGE.load(Ordering::Relaxed) || HOLDING.load(Ordering::Relaxed)
}

fn usage() -> bool {
    USAGE.load(Ordering::Relaxed)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the environment says, which wins over the saved answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EnvChoice {
    Off,
    On,
    Unset,
}

fn env_choice(do_not_track: Option<&str>, arakun: Option<&str>) -> EnvChoice {
    let norm = |v: &str| v.trim().to_ascii_lowercase();
    // https://consoledonottrack.com: any value but empty or 0 opts out.
    if do_not_track
        .map(norm)
        .is_some_and(|v| !v.is_empty() && v != "0")
    {
        return EnvChoice::Off;
    }
    match arakun.and_then(crate::env_flag::parse) {
        Some(false) => EnvChoice::Off,
        Some(true) => EnvChoice::On,
        None => EnvChoice::Unset,
    }
}

fn env() -> EnvChoice {
    static ENV: OnceLock<EnvChoice> = OnceLock::new();
    *ENV.get_or_init(|| {
        env_choice(
            std::env::var("DO_NOT_TRACK").ok().as_deref(),
            std::env::var("ARAKUN_TELEMETRY").ok().as_deref(),
        )
    })
}

/// Whether this process may never send anything, whatever the user chose.
pub(crate) fn blocked() -> bool {
    cfg!(test)
        || KEY.is_empty()
        || crate::dev::size().is_some()
        || env() == EnvChoice::Off
        // Developers' own runs would swamp real use.
        || (cfg!(debug_assertions) && env() != EnvChoice::On)
}

fn consent_file() -> PathBuf {
    crate::paths::store(crate::paths::TELEMETRY)
}

fn saved() -> &'static Mutex<Option<Option<Consent>>> {
    static SAVED: OnceLock<Mutex<Option<Option<Consent>>>> = OnceLock::new();
    SAVED.get_or_init(|| Mutex::new(None))
}

/// The user's answer, or None while they have not given one.
pub fn consent() -> Option<Consent> {
    *lock(saved()).get_or_insert_with(|| crate::durable::load_json(consent_file()))
}

/// Whether to ask on this launch: never asked, and nothing else decides it.
pub fn should_ask() -> bool {
    !blocked() && env() == EnvChoice::Unset && consent().is_none()
}

/// What this process sends, which Settings shows.
pub fn effective() -> Consent {
    if blocked() {
        Consent::NONE
    } else if env() == EnvChoice::On {
        Consent::ALL
    } else {
        consent().unwrap_or(Consent::NONE)
    }
}

/// The variable that decides instead of the user's answer, if one does.
pub fn env_override() -> Option<&'static str> {
    match env() {
        EnvChoice::Unset => None,
        EnvChoice::Off
            if std::env::var("DO_NOT_TRACK")
                .is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0") =>
        {
            Some("DO_NOT_TRACK")
        }
        _ => Some("ARAKUN_TELEMETRY"),
    }
}

/// Starts sending what the user agreed to, if anything.
pub fn init() {
    let _ = LAUNCHED.set(std::time::Instant::now());
    // Read now, so the panic hook takes no lock for them.
    let _ = SYSTEM.set(SystemInfo {
        os_version: sysinfo::System::os_version().ok(),
        language: crate::l10n::active(),
    });
    HOLDING.store(should_ask(), Ordering::Relaxed);
    apply(effective());
    // The days Arakun was closed on, or quit before the date changed.
    counts::roll();
}

/// Saves the user's answer (from the first-launch question or Settings) and
/// applies it at once. When it cannot be saved, this process still follows
/// it, and the old answer is deleted so it cannot come back next launch,
/// which then asks again.
pub fn set_consent(choice: Consent) -> Result<(), String> {
    *lock(saved()) = Some(Some(choice));
    let now = effective();
    apply(now);
    release_held(now.usage);
    let path = consent_file();
    let bytes = serde_json::to_vec_pretty(&choice).unwrap_or_default();
    crate::durable::write(&path, &bytes).map_err(|e| {
        let _ = std::fs::remove_file(&path);
        t!("telemetry-save-failed", error = e.to_string()).to_string()
    })
}

fn apply(choice: Consent) {
    // The flags first, so nothing can be queued under the old choice after
    // the queue is cleaned below.
    CRASHES.store(choice.crashes, Ordering::Relaxed);
    USAGE.store(choice.usage, Ordering::Relaxed);
    // What was queued while a choice was on is not sent once it is off.
    lock(&queue().events).retain(|e| allowed(e, choice));
    if !choice.usage && !HOLDING.load(Ordering::Relaxed) {
        counts::forget();
    }
    if choice.crashes || choice.usage {
        start_sender();
    }
}

fn start_sender() {
    if STARTED.set(()).is_ok()
        && let Err(e) = std::thread::Builder::new()
            .name("telemetry".into())
            .spawn(send_loop)
    {
        eprintln!("arakun: telemetry not started: {e}");
    }
}

/// Where a survey response comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    User,
    Error,
    Agent,
    Popover,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::User => "user",
            Source::Error => "error",
            Source::Agent => "agent",
            Source::Popover => "popover",
        }
    }

    /// Whether the person pressed Send themselves, which is their consent.
    fn on_purpose(self) -> bool {
        matches!(self, Source::User | Source::Error)
    }
}

/// Why a response was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// `DO_NOT_TRACK` or `ARAKUN_TELEMETRY=0`.
    Blocked,
    NoUsage,
    DevBuild,
}

impl Refused {
    /// Why, for the person in the feedback dialog.
    pub fn text(&self) -> String {
        match self {
            Refused::Blocked => t!("telemetry-refused-blocked"),
            Refused::NoUsage => t!("telemetry-refused-no-usage"),
            Refused::DevBuild => t!("telemetry-refused-dev-build"),
        }
        .to_string()
    }
}

/// Why, for an agent that sent feedback (`arakun feedback`) and for the log.
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            // l10n: a reply to an agent, which stays English; `text` is the dialog's
            Refused::Blocked => "Telemetry is turned off by DO_NOT_TRACK or ARAKUN_TELEMETRY=0.",
            // l10n: a reply to an agent
            Refused::NoUsage => "Usage telemetry is off, so this was not sent.",
            // l10n: a reply to an agent
            Refused::DevBuild => "Debug builds and arakun dev send nothing.",
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Blocked {
    No,
    Env,
    Dev,
}

fn blocked_by() -> Blocked {
    if env() == EnvChoice::Off {
        Blocked::Env
    } else if blocked() {
        Blocked::Dev
    } else {
        Blocked::No
    }
}

/// The consent table for survey responses, apart from the live state so a
/// test can reach every row.
fn feedback_decision(src: Source, blocked: Blocked, consent: Consent) -> Result<(), Refused> {
    match blocked {
        Blocked::Env => return Err(Refused::Blocked),
        Blocked::Dev => return Err(Refused::DevBuild),
        Blocked::No => {}
    }
    if src.on_purpose() || consent.usage {
        Ok(())
    } else {
        Err(Refused::NoUsage)
    }
}

/// Whether a response from `src` may be sent now.
pub fn feedback_allowed(src: Source) -> Result<(), Refused> {
    feedback_decision(src, blocked_by(), effective())
}

/// A top-level field on a queued event, set only by `send_feedback`. It is
/// outside `properties` so no caller of `capture` can forge it, and it is
/// stripped before the event is posted (`payload`).
const FEEDBACK_MARK: &str = "arakun_feedback_source";

/// The event for a response from `src`. The source comes from the parameter,
/// whatever `props` says.
fn feedback_event(event: &str, src: Source, mut props: Map<String, Value>) -> Value {
    props.insert("source".into(), src.as_str().into());
    let mut e = event_json(event, props);
    e[FEEDBACK_MARK] = src.as_str().into();
    e
}

/// Sends a survey response. It never waits in `hold`: user and error feedback
/// goes out even while the first-launch question is open.
pub fn send_feedback(event: &str, src: Source, props: Map<String, Value>) -> Result<(), Refused> {
    feedback_allowed(src)?;
    enqueue(feedback_event(event, src, props));
    start_sender();
    Ok(())
}

/// Queues a usage event. `props` must say nothing about the user's work: a
/// kind, a count, a name Arakun itself gives.
pub fn capture(event: &str, props: &[(&str, &str)]) {
    capture_with(event, props, &[]);
}

/// `capture` with counts too, sent as numbers so PostHog can sum and
/// average them.
pub fn capture_with(event: &str, props: &[(&str, &str)], counts: &[(&str, u64)]) {
    // A response must go through `send_feedback`, which checks its source.
    debug_assert!(event != events::SURVEY_SENT, "use send_feedback");
    if event == events::SURVEY_SENT {
        return;
    }
    let mut map: Map<String, Value> = props
        .iter()
        .map(|(k, v)| (k.to_string(), Value::from(*v)))
        .collect();
    for (k, v) in counts {
        map.insert(k.to_string(), Value::from(*v));
    }
    map.insert("launch_id".into(), launch_id().into());
    capture_props(event, map);
}

/// Queues a usage event with `props` as they are, or holds it while the
/// first answer is open.
fn capture_props(event: &str, props: Map<String, Value>) {
    note_event(event);
    if !counting() {
        return;
    }
    let event = event_json(event, props);
    if usage() {
        enqueue(event);
    } else {
        hold(event);
    }
}

/// Most event names kept; a popover survey names a handful.
const SEEN_EVENTS_MAX: usize = 256;

fn seen_names() -> &'static Mutex<std::collections::HashSet<String>> {
    static SEEN: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

fn recent_names() -> &'static Mutex<VecDeque<String>> {
    static RECENT: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    RECENT.get_or_init(Default::default)
}

/// Remembers a name, never its properties, and before the consent check: a
/// survey can ask for an event that was not sent.
fn note_event(name: &str) {
    let mut set = seen_names().lock().unwrap_or_else(|e| e.into_inner());
    if set.len() < SEEN_EVENTS_MAX {
        set.insert(name.to_string());
    }
    drop(set);
    push_recent(&mut lock(recent_names()), name);
}

fn push_recent(recent: &mut VecDeque<String>, name: &str) {
    if recent.len() >= RECENT_EVENTS {
        recent.pop_front();
    }
    recent.push_back(name.to_string());
}

/// The last events' names, oldest first, for a full error report. Empty when
/// the list is busy: a panic may have struck while this thread held it.
fn recent_events() -> Vec<String> {
    match recent_names().try_lock() {
        Ok(recent) => recent.iter().cloned().collect(),
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner().iter().cloned().collect(),
        Err(std::sync::TryLockError::WouldBlock) => Vec::new(),
    }
}

/// The names of the events captured since launch, whether or not they were
/// sent. Popover surveys use it for their event conditions.
pub(crate) fn seen_events() -> std::collections::HashSet<String> {
    seen_names()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn held() -> &'static Mutex<Vec<Value>> {
    static HELD: OnceLock<Mutex<Vec<Value>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(Vec::new()))
}

fn hold(event: Value) {
    let mut held = lock(held());
    if held.len() < MAX_HELD {
        held.push(event);
    }
}

/// The first answer is in: what waited for it is queued, or dropped.
fn release_held(send: bool) {
    HOLDING.store(false, Ordering::Relaxed);
    let held = std::mem::take(&mut *lock(held()));
    if send {
        for event in held {
            enqueue(event);
        }
        counts::keep();
    } else {
        counts::forget();
    }
}

/// Counts the quit with how long Arakun was open, then sends what is queued,
/// waiting at most a couple of seconds.
pub fn quit() {
    let minutes = LAUNCHED.get().map_or(0, |t| t.elapsed().as_secs() / 60);
    capture_with(events::APP_QUIT, &[], &[("minutes_open", minutes)]);
    counts::save();
    // Before the flush: a kill during its wait must not look like a crash.
    crate::crash::mark_clean_exit();
    flush();
}

/// Reports an error Arakun handled, such as an agent that stopped with one:
/// `kind` is its type in PostHog (`AgentError`). Only a fixed category of
/// `message` is sent (`category`), never its text: an agent's error can hold
/// a project's name or a credential no scrubbing would recognise. `props` must
/// hold only fixed labels, numbers and flags for the same reason. How much
/// else goes with it depends on the user's usage answer (`Detail`).
///
/// Returns the event's id, or None when nothing was sent.
pub fn error(kind: &'static str, message: &str, props: &[(&str, Value)]) -> Option<String> {
    if !CRASHES.load(Ordering::Relaxed) {
        return None;
    }
    let mut map: Map<String, Value> = props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    map.insert("$exception_level".into(), "error".into());
    map.insert(
        "$exception_list".into(),
        json!([{
            "type": kind,
            "value": category(message),
            "mechanism": {"type": "generic", "handled": true, "synthetic": false},
        }]),
    );
    let event = exception_event(map, Detail::now());
    let id = event["uuid"].as_str().map(str::to_string);
    enqueue(event);
    id
}

/// How much an error report says. Crash reports alone get `Basic`; crash
/// reports with usage counts get `Full`, which ties the report to the install
/// and to the launch's usage events the user also agreed to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Detail {
    /// What failed and where: the type, the category or scrubbed message, the
    /// stack, and the version, OS and architecture every event has. Sent under
    /// an id that lasts for this launch only, never the install's.
    Basic,
    /// `Basic`, plus the install's id, the launch's id, uptime, OS version,
    /// the app's language and the names of the last events.
    Full,
}

impl Detail {
    fn now() -> Detail {
        if USAGE.load(Ordering::Relaxed) {
            Detail::Full
        } else {
            Detail::Basic
        }
    }
}

/// A top-level field on a queued `Full` report, so `allowed` can drop it if
/// usage is turned off before it is sent. Stripped in `payload`.
const FULL_MARK: &str = "arakun_full_report";

/// Read once at `init`, so a panic needs no lock to add them.
struct SystemInfo {
    os_version: Option<String>,
    language: String,
}

static SYSTEM: OnceLock<SystemInfo> = OnceLock::new();

/// The `$exception` event for `props` at `detail`.
fn exception_event(mut props: Map<String, Value>, detail: Detail) -> Value {
    if detail == Detail::Basic {
        let mut event = event_json("$exception", props);
        event["distinct_id"] = basic_report_id().into();
        return event;
    }
    props.insert("launch_id".into(), launch_id().into());
    if let Some(at) = LAUNCHED.get() {
        props.insert("uptime_secs".into(), at.elapsed().as_secs().into());
    }
    if let Some(system) = SYSTEM.get() {
        if let Some(v) = &system.os_version {
            props.insert("$os_version".into(), v.as_str().into());
        }
        props.insert("language".into(), system.language.as_str().into());
    }
    props.insert("recent_events".into(), recent_events().into());
    let mut event = event_json("$exception", props);
    event[FULL_MARK] = true.into();
    event
}

/// Sends what is queued, waiting at most a couple of seconds.
fn flush() {
    if STARTED.get().is_none() {
        return;
    }
    let batch: Vec<Value> = std::mem::take(&mut *lock(&queue().events)).into();
    send(&batch, quick_agent());
}

/// Whether `event` may go out under `choice`: crash reports and usage counts
/// are separate answers.
fn allowed(event: &Value, choice: Consent) -> bool {
    if event["event"] == "$exception" {
        // A full report also says what only a yes to usage allows.
        choice.crashes && (choice.usage || event.get(FULL_MARK).is_none())
    } else if event["event"] == events::SURVEY_SENT {
        // Feedback the person sent on purpose is its own consent, but only
        // when `send_feedback` marked it so.
        let src = event[FEEDBACK_MARK].as_str();
        matches!(src, Some("user" | "error")) || choice.usage
    } else {
        choice.usage
    }
}

fn current() -> Consent {
    Consent {
        crashes: CRASHES.load(Ordering::Relaxed),
        usage: USAGE.load(Ordering::Relaxed),
    }
}

/// What an agent's error was, as one of a few fixed labels.
pub(crate) fn category(message: &str) -> &'static str {
    let m = message.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    if crate::connection::agents::said(message).is_some() {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "not signed in"
    // l10n: a label sent to PostHog, or an agent's English error it matches
    } else if has(&["rate limit", "429", "too many requests", "quota"]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "rate limited"
    } else if has(&[
        "overloaded",
        "529",
        "503",
        "502",
        "500 ",
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "internal server error",
    ]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "provider error"
    // l10n: a label sent to PostHog, or an agent's English error it matches
    } else if has(&["timed out", "timeout"]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "timed out"
    } else if has(&[
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "connection refused",
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "connection reset",
        "dns",
        "network",
        "unreachable",
    ]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "network error"
    // Only Arakun's own wording for a missing CLI. A bare "not found" is also in
    // a provider's 404, a missing model, an adapter's stderr and a deleted folder.
    // l10n: a label sent to PostHog, or an agent's English error it matches
    } else if has(&["was not found on path", "own binary is missing"]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "agent not found"
    // l10n: a label sent to PostHog, or an agent's English error it matches
    } else if has(&["npm was not found"]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "npm not found"
    // l10n: a label sent to PostHog, or an agent's English error it matches
    } else if has(&["stopped responding"]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "stopped responding"
    } else if has(&[" exited ("]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "process exited"
    } else if m.starts_with("initialize failed") {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "initialize failed"
    // l10n: a label sent to PostHog, or an agent's English error it matches
    } else if has(&["starting the session failed", "returned no sessionid"]) {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "session start failed"
    // The CLI was found but did not run: often the session's folder is gone.
    } else if m.starts_with("starting ") {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "failed to start"
    } else if m.starts_with("the turn failed") {
        // l10n: a label sent to PostHog, or an agent's English error it matches
        "turn failed"
    } else {
        "other"
    }
}

/// The event names Arakun sends, in one place so a rename shows in review.
pub mod events {
    // l10n: a PostHog event name
    pub const APP_LAUNCHED: &str = "app launched";
    // l10n: a PostHog event name
    pub const SESSION_STARTED: &str = "session started";
    // l10n: a PostHog event name
    pub const TURN_FINISHED: &str = "agent turn finished";
    // l10n: a PostHog event name
    pub const PROJECT_ADDED: &str = "project added";
    // l10n: a PostHog event name
    pub const ENVIRONMENT_CREATED: &str = "environment created";
    // l10n: a PostHog event name
    pub const VIEW_OPENED: &str = "view opened";
    // l10n: a PostHog event name
    pub const BROWSER_TAB_OPENED: &str = "browser tab opened";
    // l10n: a PostHog event name
    pub const ONBOARDING_FINISHED: &str = "onboarding finished";
    // l10n: a PostHog event name
    pub const APP_QUIT: &str = "app quit";
    // l10n: a PostHog event name
    pub const UPDATE_ASKED: &str = "update asked";
    // l10n: a PostHog event name
    pub const SURVEY_SENT: &str = "survey sent";
    // l10n: a PostHog event name
    pub const INSTALL_SOURCE: &str = "install source";
    // l10n: a PostHog event name
    pub const DAILY_USAGE: &str = "daily usage";
    // l10n: a PostHog event name
    pub const FEATURE_FIRST_USED: &str = "feature first used";
}

// ---- events -----------------------------------------------------------------

fn event_json(name: &str, mut props: Map<String, Value>) -> Value {
    let os = match std::env::consts::OS {
        "linux" => "Linux",
        // l10n: a PostHog property
        "macos" => "Mac OS X",
        "windows" => "Windows",
        other => other,
    };
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    for (k, v) in [
        ("$lib", Value::from("arakun")),
        ("$lib_version", env!("ARAKUN_VERSION").into()),
        ("$app_name", "Arakun".into()),
        ("$app_version", env!("ARAKUN_VERSION").into()),
        ("$os", os.into()),
        ("arch", std::env::consts::ARCH.into()),
        ("build", build.into()),
        // Counted by install, never a person profile, and no location from the IP.
        ("$process_person_profile", false.into()),
        ("$geoip_disable", true.into()),
    ] {
        props.insert(k.into(), v);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    json!({
        "event": name,
        "uuid": uuid_v4(),
        "distinct_id": install_id(),
        "properties": props,
        // When it happened: an event can wait for the first answer, or for
        // the next batch, before it is sent.
        "timestamp": timestamp(now),
    })
}

/// A random version 4 UUID, which PostHog keeps as the event's id.
pub(crate) fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    // A failed read leaves zeros: still well formed, and PostHog drops a
    // repeat, so nothing worse than a lost event.
    let _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

/// `unix_ms` as RFC 3339 in UTC, as PostHog's capture API takes it.
pub fn timestamp(unix_ms: u64) -> String {
    let secs = (unix_ms / 1000) as i64;
    let (y, m, d) = crate::platform::civil_from_days(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        s / 3600,
        s / 60 % 60,
        s % 60,
        unix_ms % 1000
    )
}

/// A random id for this install, made on first use. Deleting the file starts
/// a new one.
pub(crate) fn install_id() -> String {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let path = crate::paths::shared(crate::paths::TELEMETRY_ID);
        if let Ok(id) = std::fs::read_to_string(&path) {
            let id = id.trim();
            if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return id.to_string();
            }
        }
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            return "unknown".into();
        }
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let _ = crate::durable::write(&path, id.as_bytes());
        id
    })
    .clone()
}

/// Who `flags` asks for: the install's id when the user agreed to usage
/// counts, else a random one that lives as long as this process, so a
/// feature flag check can't tie this machine to anything.
pub(crate) fn flags_id() -> String {
    if effective().usage {
        return install_id();
    }
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(random_id).clone()
}

/// This launch's id, on its usage events and full error reports, so a report
/// can be read with what the user did before it.
fn launch_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(random_id)
}

/// Who sends a basic error report: an id of its own for this launch, apart
/// from `launch_id` and `flags_id`, so turning usage on later cannot tie the
/// report to anything.
fn basic_report_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(random_id)
}

fn random_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn home() -> String {
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| crate::platform::home().to_string_lossy().into_owned())
        .clone()
}

// ---- sending ----------------------------------------------------------------

struct Queue {
    // A deque, so dropping the oldest event when full does not shift the rest.
    events: Mutex<VecDeque<Value>>,
    wake: Condvar,
}

fn queue() -> &'static Queue {
    static QUEUE: OnceLock<Queue> = OnceLock::new();
    QUEUE.get_or_init(|| Queue {
        events: Mutex::new(VecDeque::new()),
        wake: Condvar::new(),
    })
}

fn enqueue(event: Value) {
    let q = queue();
    let mut events = lock(&q.events);
    push_capped(&mut events, event);
    if events.len() >= 50 {
        q.wake.notify_one();
    }
}

/// Adds `event`, dropping the oldest first when the queue is full.
fn push_capped(events: &mut VecDeque<Value>, event: Value) {
    if events.len() >= MAX_QUEUE {
        events.pop_front();
    }
    events.push_back(event);
}

fn send_loop() {
    let q = queue();
    loop {
        let batch = {
            let events = lock(&q.events);
            let (mut events, _) = q
                .wake
                .wait_timeout(events, BATCH_EVERY)
                .unwrap_or_else(|e| e.into_inner());
            Vec::from(std::mem::take(&mut *events))
        };
        counts::roll();
        counts::save();
        send(&batch, agent());
    }
}

thread_local! {
    /// Set while this thread sends, so a panic inside the send is not sent.
    static SENDING: Cell<bool> = const { Cell::new(false) };
}

/// The request body: the events without the markers, which are ours alone.
fn payload(batch: &[&Value]) -> Value {
    let batch: Vec<Value> = batch
        .iter()
        .map(|e| {
            let mut e = (*e).clone();
            if let Some(o) = e.as_object_mut() {
                o.remove(FEEDBACK_MARK);
                o.remove(FULL_MARK);
            }
            e
        })
        .collect();
    json!({"api_key": KEY, "batch": batch})
}

/// Posts `batch`; on failure the events are dropped, as reports are best effort.
fn send(batch: &[Value], agent: &ureq::Agent) {
    // The answer may have changed since these were queued.
    let now = current();
    let batch: Vec<&Value> = batch.iter().filter(|e| allowed(e, now)).collect();
    if batch.is_empty() {
        return;
    }
    let body = payload(&batch);
    SENDING.with(|s| s.set(true));
    let url = format!("{}/batch/", HOST.trim_end_matches('/'));
    let reply =
        crate::http::json_call(agent, "POST", &url, None, Some(body.to_string()), 64 * 1024);
    // Only what PostHog took: Settings › Privacy lists it as sent.
    if reply.is_ok_and(|r| (200..300).contains(&r.status)) {
        record_sent(&sent_log(), &body, MAX_SENT_LOG);
    }
    SENDING.with(|s| s.set(false));
}

/// How much of what was sent is kept on this machine.
const MAX_SENT_LOG: u64 = 256 * 1024;

fn sent_log() -> PathBuf {
    crate::paths::store(crate::paths::TELEMETRY_SENT)
}

/// Adds the events in `body` (a `payload`) to the log at `path`, one per
/// line, without the project key.
fn record_sent(path: &std::path::Path, body: &Value, max: u64) {
    // The send thread and a panicking thread may both write.
    static WRITING: Mutex<()> = Mutex::new(());
    let Some(batch) = body["batch"].as_array() else {
        return;
    };
    let lines: String = batch.iter().map(|e| format!("{e}\n")).collect();
    let _guard = lock(&WRITING);
    let _ = crate::crash::append(path, &lines, max, b"\n");
}

/// The newest `max` events in the log at `path`, newest first. A line that
/// is not an event is skipped.
pub fn sent_events(path: &std::path::Path, max: usize) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(Value::is_object)
        .take(max)
        .collect()
}

/// [`sent_events`] from the log in the data folder.
pub fn sent_events_here(max: usize) -> Vec<Value> {
    sent_events(&sent_log(), max)
}

fn agent() -> &'static ureq::Agent {
    crate::http::agent(Duration::from_secs(10))
}

/// For a dying process or one quitting: it must not hang there.
fn quick_agent() -> &'static ureq::Agent {
    crate::http::agent(Duration::from_secs(2))
}

// ---- panics -----------------------------------------------------------------

/// Sends a panic right away, from the panicking thread, if the user agreed
/// to crash reports. `props` come from `panic_props`. Returns the event's id
/// when it was sent.
pub fn send_panic(props: Map<String, Value>) -> Option<String> {
    if CRASHES.load(Ordering::Relaxed) && !SENDING.with(Cell::get) {
        let event = exception_event(props, Detail::now());
        let id = event["uuid"].as_str().map(str::to_string);
        send(&[event], quick_agent());
        return id;
    }
    None
}

/// What is known about the panic on this thread, for the crash log and for
/// PostHog. `fatal` is false when only a thread or a task died and the app
/// carried on (`guard`): that is an error, not a crash.
pub fn panic_props(info: &std::panic::PanicHookInfo<'_>, fatal: bool) -> Map<String, Value> {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        // l10n: a PostHog property
        .unwrap_or_else(|| "panic occurred".into());
    let home = home();
    let mut props = Map::new();
    if let Some(at) = info.location() {
        // A dependency's file is under the cargo home, in the user's home.
        let file = at.file().replacen(&home, "~", 1);
        props.insert("$exception_panic_file".into(), file.into());
        props.insert("$exception_panic_line".into(), at.line().into());
        props.insert("$exception_panic_column".into(), at.column().into());
    }
    if let Some(name) = std::thread::current().name() {
        props.insert("thread".into(), name.into());
    }
    let level = if fatal { "fatal" } else { "error" };
    props.insert("$exception_level".into(), level.into());
    props.insert(
        "$exception_list".into(),
        json!([{
            "type": "Panic",
            "value": scrub(&message, &home),
            "mechanism": {"type": "panic", "handled": !fatal, "synthetic": false},
            "stacktrace": {"type": "raw", "frames": frames(&home)},
        }]),
    );
    props
}

/// The panicking thread's stack, outermost first, without this hook and the
/// standard library's panic machinery. Resolved here from the binary's line
/// tables, the way PostHog's own Rust SDK sends frames it resolved.
fn frames(home: &str) -> Vec<Value> {
    // (function, file, line), innermost first.
    let mut found: Vec<(Option<String>, Option<String>, Option<u32>)> = Vec::new();
    backtrace::trace(|frame| {
        // Inlined calls resolve to several symbols, innermost first.
        backtrace::resolve_frame(frame, |symbol| {
            let function = symbol.name().map(|n| format!("{n:#}"));
            let file = symbol.filename().map(|p| p.to_string_lossy().into_owned());
            if function.is_some() || file.is_some() {
                found.push((function, file, symbol.lineno()));
            }
        });
        true
    });
    let functions: Vec<&str> = found
        .iter()
        .map(|(f, _, _)| f.as_deref().unwrap_or(""))
        .collect();
    let skip = machinery_end(&functions);
    found.drain(..skip);
    found.truncate(MAX_FRAMES);
    found.reverse();
    found
        .into_iter()
        .map(|(function, file, line)| {
            let function = function.unwrap_or_default();
            let mut frame = json!({
                "function": function,
                "lang": "rust",
                "in_app": in_app(&function),
                "synthetic": false,
                "platform": "native",
                "client_resolved": true,
            });
            if let Some(file) = file {
                frame["filename"] = file.replacen(home, "~", 1).into();
            }
            if let Some(line) = line {
                frame["lineno"] = line.into();
            }
            frame
        })
        .collect()
}

/// How many innermost frames belong to the hook and the panic machinery: up
/// to and through the first run of `std::panicking`-like frames.
fn machinery_end(functions: &[&str]) -> usize {
    let machinery = |f: &str| {
        f.starts_with("std::panicking::")
            || f.starts_with("core::panicking::")
            || f.starts_with("std::sys::backtrace::")
            || f.starts_with("std::rt::begin_panic")
            || f.starts_with("__rust")
            || f == "rust_begin_unwind"
    };
    let Some(start) = functions.iter().position(|f| machinery(f)) else {
        return 0;
    };
    functions[start..]
        .iter()
        .position(|f| !machinery(f))
        .map_or(functions.len(), |n| start + n)
}

/// Arakun's own code, as opposed to the standard library and dependencies.
fn in_app(function: &str) -> bool {
    let path = function.trim_start_matches('<');
    path.split("::").next() == Some("arakun")
}

// ---- scrubbing --------------------------------------------------------------

/// `text` without what could identify the user or leak a secret: the home
/// folder, the secrets [`crate::secrets::find`] finds, URLs, paths, emails and
/// ids. The words around them stay, so the message still says what went wrong.
pub fn scrub(text: &str, home: &str) -> String {
    // `/` alone would turn every path into `~`.
    let text = if home.len() >= 2 {
        text.replace(home, "~")
    } else {
        text.to_string()
    };
    let text = crate::secrets::redact(&text, "<secret>");
    let mut out = String::with_capacity(text.len());
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let lead = word.len() - word.trim_start_matches(|c| "([{<\"'`".contains(c)).len();
        let body = &word[lead..];
        let core = body.trim_end_matches(|c| ")]}>\"'`,.;:!?".contains(c));
        let tail = &body[core.len()..];
        let replaced = redact(core);
        out.push_str(&word[..lead]);
        out.push_str(replaced.as_deref().unwrap_or(core));
        out.push_str(tail);
    }
    match out.char_indices().nth(MAX_MESSAGE) {
        Some((i, _)) => format!("{}…", &out[..i]),
        None => out,
    }
}

/// What replaces `word`, if it needs replacing.
fn redact(word: &str) -> Option<String> {
    if word.is_empty() {
        return None;
    }
    if word.contains("://") {
        return Some("<url>".into());
    }
    // A Windows path, before `C:` reads as `key:value`.
    let b = word.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') {
        return Some("<path>".into());
    }
    // `key=value`, `key:value`: the name says what failed, the value may be an id.
    if let Some((name, value)) = word.split_once(['=', ':'])
        && !name.is_empty()
        && !value.is_empty()
        && !name.contains(['/', '\\'])
    {
        let sep = &word[name.len()..name.len() + 1];
        // `key="value"`, as in JSON bodies: the quotes stay, the value goes.
        let inner = value.trim_start_matches(|c| "([{<\"'`".contains(c));
        let quotes = &value[..value.len() - inner.len()];
        let value = redact(inner)?;
        return Some(format!("{name}{sep}{quotes}{value}"));
    }
    if word.contains('@') && word.contains('.') && !word.starts_with('@') {
        return Some("<email>".into());
    }
    if word.contains(['/', '\\']) || word.starts_with('~') {
        return Some("<path>".into());
    }
    id_shaped(word).then(|| "<secret>".into())
}

/// A hash, a session id or another long run of letters and digits: not a
/// key, but it can tie an event to a user or a project.
fn id_shaped(word: &str) -> bool {
    let tokenish = word
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_+=.".contains(c));
    let digits = word.chars().filter(char::is_ascii_digit).count();
    let letters = word.chars().filter(char::is_ascii_alphabetic).count();
    let hex = word.len() >= 16 && word.chars().all(|c| c.is_ascii_hexdigit());
    hex || (tokenish && word.len() >= 20 && digits >= 2 && letters >= 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/ann";

    #[test]
    fn seen_events_keeps_names_even_when_nothing_is_sent() {
        capture_with("seen-events-probe", &[("secret", "x")], &[]);
        assert!(seen_events().contains("seen-events-probe"));
    }

    #[test]
    fn scrub_keeps_plain_words() {
        let s = "initialize failed: connection refused (os error 111)";
        assert_eq!(scrub(s, HOME), s);
    }

    #[test]
    fn scrub_removes_paths_inside_and_outside_home() {
        assert_eq!(
            scrub("cannot open /home/ann/work/plan.md: denied", HOME),
            "cannot open <path>: denied"
        );
        assert_eq!(
            scrub("no such file: '/srv/acme/repo/main.rs'", HOME),
            "no such file: '<path>'"
        );
        assert_eq!(
            scrub(r"failed in C:\Users\ann\acme", HOME),
            "failed in <path>"
        );
        assert_eq!(
            scrub("repo acme/payroll not found", HOME),
            "repo <path> not found"
        );
    }

    #[test]
    fn scrub_removes_tokens_urls_and_emails() {
        assert_eq!(
            scrub(
                "401 Unauthorized: invalid x-api-key sk-ant-api03-AbCdEf123456789xyz",
                HOME
            ),
            "401 Unauthorized: invalid x-api-key <secret>"
        );
        assert_eq!(
            scrub("Authorization: Bearer abc.def.ghi rejected", HOME),
            "Authorization: Bearer <secret> rejected"
        );
        assert_eq!(
            scrub("token=ghp_0123456789abcdefghij expired", HOME),
            "token=<secret> expired"
        );
        assert_eq!(
            scrub(r#"token="ghp_0123456789abcdefghij" expired"#, HOME),
            r#"token="<secret>" expired"#
        );
        assert_eq!(
            scrub(
                r#"body {"api_key":"sk-ant-api03-AbCdEf123456789xyz"}"#,
                HOME
            ),
            r#"body {"api_key":"<secret>"}"#
        );
        assert_eq!(
            scrub("GET https://api.acme.internal/v1?key=1 failed", HOME),
            "GET <url> failed"
        );
        assert_eq!(
            scrub("signed in as ann@acme.com", HOME),
            "signed in as <email>"
        );
        assert_eq!(
            scrub("session 3f2a9c1e4b5d6f708192a3b4c5d6e7f8 gone", HOME),
            "session <secret> gone"
        );
        assert_eq!(
            scrub("login failed for password=hunter22 (403)", HOME),
            "login failed for password=<secret> (403)"
        );
        assert_eq!(
            scrub("bad key: -----BEGIN PRIVATE KEY----- MIIEvQ", HOME),
            "bad key: <secret>"
        );
    }

    #[test]
    fn agent_errors_become_fixed_categories() {
        let cases = [
            (
                "Claude Code is not signed in. Run claude login",
                "not signed in",
            ),
            ("The turn failed: 429 Too Many Requests", "rate limited"),
            ("The turn failed: overloaded_error", "provider error"),
            ("initialize failed: request timed out", "timed out"),
            (
                "`droid` was not found on PATH or in ~/.local/bin",
                "agent not found",
            ),
            (
                "Claude Code's own binary is missing: /x is not there",
                "agent not found",
            ),
            (
                "npm was not found; it is needed once to install x",
                "npm not found",
            ),
            (
                "Droid exited (exit status: 1).\nat /srv/acme/x.rs",
                "process exited",
            ),
            (
                "Claude Code exited (exit status: 127).\nenv: node: No such file or directory",
                "process exited",
            ),
            (
                "starting /usr/bin/droid exec: No such file or directory (os error 2)",
                "failed to start",
            ),
            ("The turn failed: model gpt-9 not found", "turn failed"),
            (
                "Starting the session failed: Session not found",
                "session start failed",
            ),
            ("Codex stopped responding.", "stopped responding"),
            ("initialize failed: bad version", "initialize failed"),
            (
                "Starting the session failed: Project Falcon is archived",
                "session start failed",
            ),
            ("The turn failed: model said no", "turn failed"),
            ("SecretProject broke", "other"),
        ];
        for (message, want) in cases {
            assert_eq!(category(message), want, "{message}");
        }
    }

    #[test]
    fn events_follow_their_own_choice() {
        let crash = json!({"event": "$exception"});
        let usage = json!({"event": "app launched"});
        let only_crashes = Consent {
            crashes: true,
            usage: false,
        };
        assert!(allowed(&crash, only_crashes));
        assert!(!allowed(&usage, only_crashes));
        assert!(!allowed(&crash, Consent::NONE));
    }

    fn report_props() -> Map<String, Value> {
        let mut props = Map::new();
        props.insert("$exception_list".into(), json!([{"type": "AgentError"}]));
        props
    }

    #[test]
    fn a_basic_report_says_only_what_failed_under_a_launch_only_id() {
        note_event("basic-report-probe");
        let e = exception_event(report_props(), Detail::Basic);
        assert_eq!(e["event"], "$exception");
        assert_eq!(e["distinct_id"], basic_report_id());
        assert_ne!(e["distinct_id"].as_str(), Some(install_id().as_str()));
        assert_ne!(basic_report_id(), launch_id());
        assert_ne!(basic_report_id(), flags_id());
        let props = e["properties"].as_object().unwrap();
        for key in [
            "launch_id",
            "uptime_secs",
            "$os_version",
            "language",
            "recent_events",
        ] {
            assert!(!props.contains_key(key), "{key} in a basic report");
        }
        assert!(e.get(FULL_MARK).is_none());
        assert!(allowed(
            &e,
            Consent {
                crashes: true,
                usage: false
            }
        ));
    }

    #[test]
    fn a_full_report_adds_context_and_needs_usage() {
        note_event("full-report-probe");
        let e = exception_event(report_props(), Detail::Full);
        assert_eq!(e["distinct_id"], install_id());
        let props = &e["properties"];
        assert_eq!(props["launch_id"], launch_id());
        let recent = props["recent_events"].as_array().unwrap();
        assert!(!recent.is_empty() && recent.len() <= RECENT_EVENTS);
        // Usage turned off before it went out: dropped, not sent smaller.
        assert!(!allowed(
            &e,
            Consent {
                crashes: true,
                usage: false
            }
        ));
        assert!(allowed(&e, Consent::ALL));
        let body = payload(&[&e]).to_string();
        assert!(!body.contains(FULL_MARK));
    }

    #[test]
    fn recent_events_keep_only_the_newest() {
        let mut recent = VecDeque::new();
        for n in 0..RECENT_EVENTS + 3 {
            push_recent(&mut recent, &format!("e{n}"));
        }
        assert_eq!(recent.len(), RECENT_EVENTS);
        assert_eq!(recent.front().map(String::as_str), Some("e3"));
        assert_eq!(recent.back(), Some(&format!("e{}", RECENT_EVENTS + 2)));
    }

    #[test]
    fn user_sends_without_usage() {
        for src in [Source::User, Source::Error] {
            for consent in [Consent::NONE, Consent::ALL] {
                assert_eq!(feedback_decision(src, Blocked::No, consent), Ok(()));
            }
        }
    }

    #[test]
    fn agent_needs_usage() {
        for src in [Source::Agent, Source::Popover] {
            let crashes_only = Consent {
                crashes: true,
                usage: false,
            };
            assert_eq!(
                feedback_decision(src, Blocked::No, Consent::NONE),
                Err(Refused::NoUsage)
            );
            assert_eq!(
                feedback_decision(src, Blocked::No, crashes_only),
                Err(Refused::NoUsage)
            );
            assert_eq!(feedback_decision(src, Blocked::No, Consent::ALL), Ok(()));
        }
    }

    #[test]
    fn blocked_refuses_all() {
        for src in [Source::User, Source::Error, Source::Agent, Source::Popover] {
            assert_eq!(
                feedback_decision(src, Blocked::Env, Consent::ALL),
                Err(Refused::Blocked)
            );
            assert_eq!(
                feedback_decision(src, Blocked::Dev, Consent::ALL),
                Err(Refused::DevBuild)
            );
        }
    }

    #[test]
    fn feedback_is_refused_in_tests() {
        assert_eq!(feedback_allowed(Source::User), Err(Refused::DevBuild));
    }

    fn marked(src: Source) -> Value {
        let mut e = event_json(events::SURVEY_SENT, Map::new());
        e[FEEDBACK_MARK] = src.as_str().into();
        e
    }

    #[test]
    fn feedback_event_passes_send_filter() {
        for src in [Source::User, Source::Error] {
            assert!(allowed(&marked(src), Consent::NONE), "{src:?}");
        }
        for src in [Source::Agent, Source::Popover] {
            assert!(!allowed(&marked(src), Consent::NONE), "{src:?}");
            assert!(allowed(&marked(src), Consent::ALL), "{src:?}");
        }
    }

    #[test]
    fn unmarked_user_response_is_filtered_without_usage() {
        let props = json!({"source": "user"}).as_object().unwrap().clone();
        let e = event_json(events::SURVEY_SENT, props);
        assert!(!allowed(&e, Consent::NONE));
    }

    #[test]
    fn capture_cannot_send_survey_sent() {
        USAGE.store(true, Ordering::Relaxed);
        let r = std::panic::catch_unwind(|| {
            capture(
                events::SURVEY_SENT,
                &[("source", "user"), ("tag", "cap-test")],
            );
        });
        USAGE.store(false, Ordering::Relaxed);
        let _ = r;
        let found = lock(&queue().events)
            .iter()
            .any(|e| e["properties"]["tag"] == "cap-test");
        assert!(!found);
    }

    #[test]
    fn send_feedback_source_comes_from_parameter() {
        let props = json!({"source": "user"}).as_object().unwrap().clone();
        // In tests everything is refused as a dev build, so decide directly.
        let e = feedback_event(events::SURVEY_SENT, Source::Agent, props);
        assert_eq!(e["properties"]["source"], "agent");
        assert_eq!(e[FEEDBACK_MARK], "agent");
        assert!(!allowed(&e, Consent::NONE));
    }

    #[test]
    fn marker_never_reaches_the_payload() {
        let batch = [marked(Source::User)];
        let refs: Vec<&Value> = batch.iter().collect();
        let body = payload(&refs);
        assert!(!body.to_string().contains(FEEDBACK_MARK));
        assert!(batch[0].get(FEEDBACK_MARK).is_some());
    }

    #[test]
    fn events_have_a_v4_uuid() {
        let id = uuid_v4();
        let b = id.as_bytes();
        assert_eq!(id.len(), 36);
        assert_eq!(b[14], b'4');
        assert!(matches!(b[19], b'8' | b'9' | b'a' | b'b'));
        assert_ne!(id, uuid_v4());
        assert_eq!(
            event_json("x", Map::new())["uuid"].as_str().map(str::len),
            Some(36)
        );
    }

    #[test]
    fn error_returns_event_uuid() {
        assert_eq!(error("AgentError", "boom", &[]), None);
        CRASHES.store(true, Ordering::Relaxed);
        let id = error("AgentError", "boom", &[]);
        CRASHES.store(false, Ordering::Relaxed);
        let id = id.expect("sent");
        assert_eq!(id.len(), 36);
        // Take it back out: the queue is shared with other tests.
        let mut events = lock(&queue().events);
        let before = events.len();
        events.retain(|e| e["uuid"] != id.as_str());
        assert_eq!(events.len(), before - 1);
    }

    #[test]
    fn scrub_caps_the_length() {
        let long = "word ".repeat(200);
        assert!(scrub(&long, HOME).chars().count() <= MAX_MESSAGE + 1);
    }

    #[test]
    fn env_decides_before_the_saved_answer() {
        assert_eq!(env_choice(Some("1"), Some("1")), EnvChoice::Off);
        assert_eq!(env_choice(Some("0"), None), EnvChoice::Unset);
        assert_eq!(env_choice(Some(""), Some("on")), EnvChoice::On);
        assert_eq!(env_choice(None, Some("false")), EnvChoice::Off);
        assert_eq!(env_choice(None, None), EnvChoice::Unset);
    }

    #[test]
    fn panic_machinery_is_cut_up_to_the_panic_site() {
        let stack = [
            "backtrace::backtrace::trace",
            "arakun::telemetry::frames",
            "arakun::crash::install::{{closure}}",
            "std::panicking::rust_panic_with_hook",
            "std::sys::backtrace::__rust_end_short_backtrace",
            "rust_begin_unwind",
            "core::panicking::panic_bounds_check",
            "arakun::main::{{closure}}",
            "std::panicking::try",
        ];
        assert_eq!(machinery_end(&stack), 7);
        assert_eq!(machinery_end(&["arakun::main"]), 0);
    }

    #[test]
    fn only_arakun_frames_are_in_app() {
        assert!(in_app("arakun::main::{{closure}}"));
        assert!(in_app("<arakun::shell::Shell as gpui::Render>::render"));
        assert!(!in_app("core::slice::index::slice_index_fail"));
        assert!(!in_app("gpui::app::App::update"));
    }

    #[test]
    fn timestamps_are_rfc3339_utc() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(timestamp(1_763_390_096_789), "2025-11-17T14:34:56.789Z");
        assert_eq!(timestamp(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn held_events_go_out_only_after_a_yes() {
        // The only test that touches the held list, the queue and the counts.
        let event = |n: u64| json!({"event": "app launched", "n": n});
        hold(event(1));
        counts::seed("terminal_opened");
        assert_eq!(counts::counted("terminal_opened"), 1);
        release_held(false);
        assert!(lock(held()).is_empty());
        assert!(lock(&queue().events).is_empty());
        // Counts kept for the answer go with a no too.
        assert_eq!(counts::counted("terminal_opened"), 0);

        hold(event(2));
        release_held(true);
        assert!(lock(held()).is_empty());
        let queued = Vec::from(std::mem::take(&mut *lock(&queue().events)));
        assert_eq!(queued, vec![event(2)]);
        assert!(!HOLDING.load(Ordering::Relaxed));
    }

    #[test]
    fn a_full_queue_drops_the_oldest_event() {
        let event = |n: usize| json!({"event": "app launched", "n": n});
        let mut events = VecDeque::new();
        for n in 0..MAX_QUEUE + 2 {
            push_capped(&mut events, event(n));
        }
        assert_eq!(events.len(), MAX_QUEUE);
        assert_eq!(events.front(), Some(&event(2)));
        assert_eq!(events.back(), Some(&event(MAX_QUEUE + 1)));
    }

    #[test]
    fn consent_reads_partial_files() {
        let c: Consent = serde_json::from_str(r#"{"crashes":true}"#).unwrap();
        assert_eq!(
            c,
            Consent {
                crashes: true,
                usage: false
            }
        );
    }

    fn sent_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-sent-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_sent_log_keeps_each_event_without_the_key_or_markers() {
        let path = sent_dir("key").join("telemetry-sent.jsonl");
        let mut feedback = event_json("survey sent", Map::new());
        feedback[FEEDBACK_MARK] = "user".into();
        let launched = event_json(events::APP_LAUNCHED, Map::new());
        let body = payload(&[&launched, &feedback]);
        record_sent(&path, &body, MAX_SENT_LOG);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains("api_key"), "{text}");
        assert!(!text.contains(FEEDBACK_MARK), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
        let newest = sent_events(&path, 10);
        assert_eq!(newest[0]["event"], "survey sent");
        assert_eq!(newest[1]["event"], events::APP_LAUNCHED);
    }

    #[test]
    fn the_sent_log_lists_the_newest_and_skips_broken_lines() {
        let dir = sent_dir("newest");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("telemetry-sent.jsonl");
        std::fs::write(
            &path,
            "{\"event\":\"a\"}\nnot json\n{\"event\":\"b\"}\n{\"event\":\"c\"}\n",
        )
        .unwrap();
        let events: Vec<_> = sent_events(&path, 2)
            .into_iter()
            .map(|e| e["event"].clone())
            .collect();
        assert_eq!(events, ["c", "b"]);
        assert!(sent_events(&dir.join("missing"), 5).is_empty());
    }

    #[test]
    fn a_full_sent_log_loses_its_oldest_events() {
        let path = sent_dir("cap").join("telemetry-sent.jsonl");
        for n in 0..20 {
            let e = event_json(&format!("event {n}"), Map::new());
            record_sent(&path, &payload(&[&e]), 2_000);
        }
        let len = std::fs::metadata(&path).unwrap().len();
        assert!(len < 4_000, "{len}");
        let newest = sent_events(&path, 100);
        assert_eq!(newest[0]["event"], "event 19");
        assert!(newest.iter().all(|e| e["event"] != "event 0"));
        // Every line left is a whole event.
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), newest.len());
    }
}
