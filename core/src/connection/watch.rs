//! Waiting for a sign-in that happens elsewhere: in a terminal, or in the
//! browser. Each check after it starts says whether it came back, so the row
//! turns Ready by itself instead of when the page is opened again.

use std::time::{Duration, Instant};

/// How often a waiting sign-in is checked.
pub const POLL: Duration = Duration::from_secs(2);

/// How long a sign-in is waited for. A browser sign-in may need a password
/// manager and a second factor.
pub const WAIT: Duration = Duration::from_secs(5 * 60);

/// How a wait ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waited {
    Waiting,
    Done,
    /// The wait ran out with no sign-in.
    TimedOut,
}

#[derive(Clone, Debug)]
pub struct Watch {
    until: Instant,
    state: Waited,
}

impl Watch {
    pub fn new(now: Instant, wait: Duration) -> Self {
        Self {
            until: now + wait,
            state: Waited::Waiting,
        }
    }

    pub fn state(&self) -> Waited {
        self.state
    }

    pub fn waiting(&self) -> bool {
        self.state == Waited::Waiting
    }

    /// Takes what a check says. True when this ended the wait.
    pub fn update(&mut self, ready: bool, now: Instant) -> bool {
        if !self.waiting() {
            return false;
        }
        if ready {
            self.state = Waited::Done;
        } else if now >= self.until {
            self.state = Waited::TimedOut;
        } else {
            return false;
        }
        true
    }

    /// Whether an ended wait no longer says how the connection is: it signed
    /// in and lost it since, or it came back after the wait ran out.
    pub fn outdated(&self, ready: bool) -> bool {
        match self.state {
            Waited::Waiting => false,
            Waited::Done => !ready,
            Waited::TimedOut => ready,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ready_check_ends_the_wait() {
        let now = Instant::now();
        let mut w = Watch::new(now, WAIT);
        assert!(w.waiting());
        assert!(!w.update(false, now + POLL));
        assert_eq!(w.state(), Waited::Waiting);
        assert!(w.update(true, now + POLL * 2));
        assert_eq!(w.state(), Waited::Done);
    }

    #[test]
    fn the_wait_runs_out() {
        let now = Instant::now();
        let mut w = Watch::new(now, WAIT);
        assert!(!w.update(false, now + WAIT - POLL));
        assert!(w.update(false, now + WAIT));
        assert_eq!(w.state(), Waited::TimedOut);
    }

    #[test]
    fn an_ended_wait_stays_as_it_ended() {
        let now = Instant::now();
        let mut w = Watch::new(now, WAIT);
        w.update(true, now);
        assert!(!w.update(false, now + POLL));
        assert_eq!(w.state(), Waited::Done);

        let mut w = Watch::new(now, WAIT);
        w.update(false, now + WAIT);
        assert!(!w.update(true, now + WAIT + POLL));
        assert_eq!(w.state(), Waited::TimedOut);
    }

    #[test]
    fn an_ended_wait_is_outdated_when_the_connection_changes() {
        let now = Instant::now();
        let mut done = Watch::new(now, WAIT);
        done.update(true, now);
        assert!(!done.outdated(true));
        assert!(done.outdated(false));

        let mut late = Watch::new(now, WAIT);
        late.update(false, now + WAIT);
        assert!(!late.outdated(false));
        assert!(late.outdated(true));

        assert!(!Watch::new(now, WAIT).outdated(true));
    }
}
