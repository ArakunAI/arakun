//! An event fires once: which ones an automation fired on, and from when on
//! it counts them.

use super::memory::{KEYS_KEPT, Memory};
use super::trigger::Trigger;

impl Memory {
    /// For an automation made at `now`.
    pub fn made(now: u64) -> Self {
        Self {
            since: now,
            checked: now,
            ..Self::default()
        }
    }

    /// It is turned on at `now`: what happened while it was off never fires
    /// it, and one that runs once waits again. A moment that passed is over.
    pub fn turned_on(&mut self, trigger: &Trigger, now: u64) {
        *self = Self::made(now);
        if let Trigger::At { at } = trigger
            && *at < now
        {
            self.remember(moment(*at));
        }
    }

    pub fn fired_on(&self, key: &str) -> bool {
        let mut keys = self.fired.iter().chain(&self.passed_over);
        keys.any(|k| k == key)
    }

    /// The event with this key fired it and started nothing after all: it
    /// waits for the next one, and never fires on this one again.
    pub(super) fn pass_over(&mut self, key: &str) {
        self.fired.retain(|k| k != key);
        self.passed_over.push_back(key.to_string());
        let extra = self.passed_over.len().saturating_sub(KEYS_KEPT);
        self.passed_over.drain(..extra);
    }

    /// Keeps `key`, and gives the ones dropped to make room for it.
    pub(super) fn remember(&mut self, key: String) -> Vec<String> {
        self.fired.push_back(key);
        let extra = self.fired.len().saturating_sub(KEYS_KEPT);
        self.fired.drain(..extra).collect()
    }
}

/// The key of a moment.
pub(super) fn moment(at: u64) -> String {
    format!("at:{at}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_remembers_the_last_keys() {
        let mut m = Memory::made(5);
        for i in 0..KEYS_KEPT {
            assert!(m.remember(format!("run:{i}")).is_empty());
        }
        assert_eq!(m.remember("run:new".into()), ["run:0"]);
        assert_eq!(m.fired.len(), KEYS_KEPT);
        assert!(m.fired_on("run:1") && m.fired_on("run:new"));
        assert!(!m.fired_on("run:0"));
    }

    #[test]
    fn turned_on_again_it_starts_over() {
        let mut m = Memory::made(5);
        m.remember("run:1".into());
        m.off_by_limit = true;
        m.seen_working = true;
        m.recent = vec![6, 7];
        m.turned_on(&Trigger::ByHand, 100);
        assert_eq!(m, Memory::made(100));
    }

    #[test]
    fn a_moment_that_passed_does_not_come_back() {
        let mut m = Memory::made(5);
        m.turned_on(&Trigger::At { at: 50 }, 100);
        assert!(m.fired_on(&moment(50)));
        m.turned_on(&Trigger::At { at: 150 }, 100);
        assert!(m.fired.is_empty());
    }
}
