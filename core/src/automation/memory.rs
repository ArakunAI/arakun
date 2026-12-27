use serde::{Deserialize, Serialize};

/// What the engine remembers about one automation between checks. Saved with it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// Unix seconds it was made or last turned on. Nothing from before counts.
    pub since: u64,
    /// Keys of the events it fired on, oldest first, at most KEYS_KEPT.
    pub fired: std::collections::VecDeque<String>,
    /// Unix seconds up to which its schedule was checked.
    pub checked: u64,
    /// When its recent runs started, for the limit per hour.
    pub recent: Vec<u64>,
    /// A limit turned it off.
    pub off_by_limit: bool,
    /// For a session trigger: the session was seen working.
    pub seen_working: bool,
    /// What it waits for, as one line.
    pub note: String,
}
pub const KEYS_KEPT: usize = 200;
