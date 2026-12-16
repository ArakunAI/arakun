//! Feature use, counted on this machine and sent once a day as one
//! `daily usage` event: counts only, never which action came when.
//!
//! Counts follow the usage answer like usage events do: kept while the
//! first-launch question is open, dropped on a no, and dropped with the file
//! when usage counts are turned off. The file is `telemetry-counts.json`,
//! written only with usage counts on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{blocked, counting, lock, usage};

/// What can be counted. The names are Arakun's own: an action's or a
/// setting's id, never its arguments or value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counter {
    /// An action run from the palette, by its id in `crate::actions`.
    PaletteCommand(&'static str),
    /// An action run by its keys, by its id in `crate::actions`.
    Shortcut(&'static str),
    /// A switch turned on or off, by its row's key in `settings_registry`.
    SettingChanged(&'static str),
    TerminalOpened,
    WorktreeCreated,
    LinearSessionStarted,
    CloudEnvironmentWoken,
    PhoneConnected,
    ArtifactOpened,
    #[cfg(feature = "canvas")]
    CanvasOpened,
    SessionResumed,
    SubagentStarted,
}

impl Counter {
    /// Its property in `daily usage`.
    pub fn key(self) -> String {
        match self {
            Counter::PaletteCommand(id) => format!("palette_command:{id}"),
            Counter::Shortcut(id) => format!("shortcut:{id}"),
            Counter::SettingChanged(id) => format!("setting_changed:{id}"),
            Counter::TerminalOpened => "terminal_opened".into(),
            Counter::WorktreeCreated => "worktree_created".into(),
            Counter::LinearSessionStarted => "linear_session_started".into(),
            Counter::CloudEnvironmentWoken => "cloud_environment_woken".into(),
            Counter::PhoneConnected => "phone_connected".into(),
            Counter::ArtifactOpened => "artifact_opened".into(),
            #[cfg(feature = "canvas")]
            Counter::CanvasOpened => "canvas_opened".into(),
            Counter::SessionResumed => "session_resumed".into(),
            Counter::SubagentStarted => "subagent_started".into(),
        }
    }
}

/// A feature whose first use on this install goes as one `feature first used`
/// event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Linear,
    CloudEnvironment,
    Phone,
    Server,
    #[cfg(feature = "posthog")]
    Posthog,
    #[cfg(feature = "cloudflare")]
    Cloudflare,
}

impl Feature {
    /// Its `feature` property.
    pub fn as_str(self) -> &'static str {
        match self {
            Feature::Linear => "linear",
            Feature::CloudEnvironment => "cloud_environment",
            Feature::Phone => "phone",
            Feature::Server => "server",
            #[cfg(feature = "posthog")]
            Feature::Posthog => "posthog",
            #[cfg(feature = "cloudflare")]
            Feature::Cloudflare => "cloudflare",
        }
    }
}

/// The most keys one day keeps, `OTHER` included.
const MAX_KEYS: usize = 200;
/// Where uses go past `MAX_KEYS`, or under a key that isn't a plain name.
const OTHER: &str = "other";
/// The longest key kept as it is.
const MAX_KEY_LEN: usize = 64;

/// Whether `key` is a plain name: `^[a-z0-9_:.-]+$`, and short.
fn plain(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY_LEN
        && key
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b':' | b'.' | b'-'))
}

/// One day's counts, as kept in `telemetry-counts.json`.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Tally {
    /// The UTC day the counts are for, `YYYY-MM-DD`; empty before the first.
    #[serde(default)]
    day: String,
    #[serde(default)]
    counts: BTreeMap<String, u64>,
    /// The features whose first use was sent.
    #[serde(default)]
    features: BTreeSet<String>,
}

/// A day that is over, ready to send.
#[derive(Debug, PartialEq)]
pub(super) struct Finished {
    pub day: String,
    pub counts: BTreeMap<String, u64>,
}

impl Tally {
    /// Adds one to `key` on `today`.
    pub fn add(&mut self, key: &str, today: &str) -> Option<Finished> {
        let done = self.roll(today);
        let room = self.counts.contains_key(key) || self.counts.len() < MAX_KEYS - 1;
        let key = if plain(key) && room { key } else { OTHER };
        *self.counts.entry(key.to_string()).or_default() += 1;
        done
    }

    /// Starts `today` if the kept day is another, handing back that day's
    /// counts. A clock set back also ends the day: its counts still go once.
    pub fn roll(&mut self, today: &str) -> Option<Finished> {
        if self.day == today {
            return None;
        }
        let day = std::mem::replace(&mut self.day, today.to_string());
        let counts = std::mem::take(&mut self.counts);
        (!day.is_empty() && !counts.is_empty()).then_some(Finished { day, counts })
    }

    /// Whether this is the first use of `feature` on this install.
    pub fn first_use(&mut self, feature: Feature) -> bool {
        self.features.insert(feature.as_str().to_string())
    }
}

impl Finished {
    /// The properties of its `daily usage` event: the day, with no time, and
    /// each count. A counter that was not used is not there.
    pub fn props(&self) -> Map<String, Value> {
        let mut props = Map::new();
        props.insert("day".into(), self.day.as_str().into());
        for (k, n) in &self.counts {
            props.insert(k.clone(), (*n).into());
        }
        props
    }
}

// ---- this process's counts ---------------------------------------------------

#[derive(Default)]
struct State {
    tally: Tally,
    /// Changed since the file was last written.
    dirty: bool,
}

fn state() -> &'static Mutex<Option<State>> {
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    &STATE
}

fn file() -> PathBuf {
    crate::paths::store(crate::paths::TELEMETRY_COUNTS)
}

/// Runs `f` on the counts, read from the file the first time.
fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut state = lock(state());
    f(state.get_or_insert_with(|| State {
        tally: if blocked() {
            Tally::default()
        } else {
            crate::durable::load_json(file()).unwrap_or_default()
        },
        dirty: false,
    }))
}

/// The UTC day of `unix_ms`, `YYYY-MM-DD`.
fn day_of(unix_ms: u64) -> String {
    super::timestamp(unix_ms)[..10].to_string()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn send_day(done: Option<Finished>) {
    if let Some(done) = done {
        super::capture_props(super::events::DAILY_USAGE, done.props());
    }
}

/// Counts one use of `counter`, when the user agreed to usage counts or has
/// not answered yet.
pub fn count(counter: Counter) {
    if !counting() {
        return;
    }
    let today = day_of(now_ms());
    send_day(with(|s| {
        s.dirty = true;
        s.tally.add(&counter.key(), &today)
    }));
}

/// Sends `feature first used` the first time `feature` is used on this
/// install with usage counts on.
pub fn first_use(feature: Feature) {
    if !counting() {
        return;
    }
    let first = with(|s| {
        let first = s.tally.first_use(feature);
        s.dirty |= first;
        first
    });
    if first {
        super::capture(
            super::events::FEATURE_FIRST_USED,
            &[("feature", feature.as_str())],
        );
    }
}

/// Sends the counts of a day that is over: at launch, and on the sending
/// thread's tick, which sees the UTC date change while Arakun is open.
pub(super) fn roll() {
    if !usage() {
        return;
    }
    let today = day_of(now_ms());
    send_day(with(|s| {
        let done = s.tally.roll(&today);
        s.dirty |= done.is_some();
        done
    }));
}

/// Writes the counts if they changed: on the sending thread's tick, which
/// keeps writes to one per few seconds, and on quit.
pub(super) fn save() {
    if !usage() || blocked() {
        return;
    }
    let bytes = {
        let mut state = lock(state());
        let Some(s) = state.as_mut().filter(|s| s.dirty) else {
            return;
        };
        s.dirty = false;
        serde_json::to_vec(&s.tally).unwrap_or_default()
    };
    let _ = crate::durable::write(&file(), &bytes);
}

/// Marks the counts held while the first answer was open as to be written.
pub(super) fn keep() {
    if let Some(s) = lock(state()).as_mut() {
        s.dirty = true;
    }
}

/// Drops the counts and the features sent, here and in the file: the user
/// said no, or turned usage counts off.
pub(super) fn forget() {
    *lock(state()) = Some(State::default());
    if !blocked() {
        let _ = std::fs::remove_file(file());
    }
}

/// Counts a use of `key` today whatever the answer, for a test.
#[cfg(test)]
pub(super) fn seed(key: &str) {
    let today = day_of(now_ms());
    with(|s| s.tally.add(key, &today));
}

/// Today's count of `key`.
#[cfg(test)]
pub(super) fn counted(key: &str) -> u64 {
    with(|s| s.tally.counts.get(key).copied().unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_day_hands_back_the_finished_days_counts() {
        let mut t = Tally::default();
        assert_eq!(t.add("terminal_opened", "2026-12-15"), None);
        assert_eq!(t.add("terminal_opened", "2026-12-15"), None);
        assert_eq!(t.add("canvas_opened", "2026-12-15"), None);
        let done = t
            .add("terminal_opened", "2026-12-16")
            .expect("the 15th is over");
        assert_eq!(done.day, "2026-12-15");
        assert_eq!(
            done.counts,
            BTreeMap::from([("canvas_opened".into(), 1), ("terminal_opened".into(), 2)])
        );
        // The 16th starts with the use that ended the 15th.
        let next = t.add("canvas_opened", "2026-12-17").unwrap();
        assert_eq!(next.counts, BTreeMap::from([("terminal_opened".into(), 1)]));
    }

    #[test]
    fn counter_keys_are_fixed_names() {
        let keys = [
            Counter::PaletteCommand("new-terminal").key(),
            Counter::Shortcut("open-palette").key(),
            Counter::SettingChanged("set-island").key(),
            Counter::TerminalOpened.key(),
            Counter::SubagentStarted.key(),
        ];
        assert_eq!(
            keys,
            [
                "palette_command:new-terminal",
                "shortcut:open-palette",
                "setting_changed:set-island",
                "terminal_opened",
                "subagent_started",
            ]
        );
    }

    #[test]
    fn a_key_outside_the_format_counts_as_other() {
        let mut t = Tally::default();
        t.add("palette_command:Open Notes.md", "2026-12-15");
        t.add("shortcut:/home/ann", "2026-12-15");
        t.add("", "2026-12-15");
        let done = t.roll("2026-12-16").unwrap();
        assert_eq!(done.counts, BTreeMap::from([(OTHER.into(), 3)]));
    }

    #[test]
    fn a_day_keeps_at_most_200_keys() {
        let mut t = Tally::default();
        for n in 0..300 {
            t.add(&format!("shortcut:a{n}"), "2026-12-15");
        }
        t.add("shortcut:a0", "2026-12-15");
        let done = t.roll("2026-12-16").unwrap();
        assert_eq!(done.counts.len(), MAX_KEYS);
        assert_eq!(done.counts[OTHER], 300 - (MAX_KEYS as u64 - 1));
        // A key that made it in still counts past the cap.
        assert_eq!(done.counts["shortcut:a0"], 2);
    }

    #[test]
    fn daily_usage_says_the_day_and_each_count_as_a_number() {
        let mut t = Tally::default();
        t.add("terminal_opened", "2026-12-15");
        t.add("terminal_opened", "2026-12-15");
        t.add("palette_command:new-env", "2026-12-15");
        let props = t.roll("2026-12-16").unwrap().props();
        assert_eq!(
            Value::Object(props.clone()),
            serde_json::json!({
                "day": "2026-12-15",
                "terminal_opened": 2,
                "palette_command:new-env": 1,
            })
        );
        assert!(props.keys().all(|k| plain(k)), "{props:?}");
    }

    #[test]
    fn a_feature_is_first_used_once_even_after_a_restart() {
        let mut t = Tally::default();
        assert!(t.first_use(Feature::Linear));
        assert!(!t.first_use(Feature::Linear));
        let saved = serde_json::to_string(&t).unwrap();
        let mut t: Tally = serde_json::from_str(&saved).unwrap();
        assert!(!t.first_use(Feature::Linear));
        assert!(t.first_use(Feature::Server));
    }

    #[test]
    fn the_day_turns_at_utc_midnight() {
        let midnight = 1_765_929_600_000; // 2025-12-17T00:00:00Z
        assert_eq!(day_of(midnight - 1), "2025-12-16");
        assert_eq!(day_of(midnight), "2025-12-17");
    }
}
