//! Every connection, in the order it is listed. Core registers what it has;
//! the app adds the account and the services, whose code is in `src/`.

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use super::{Connection, Group, Status};

#[derive(Default, Clone)]
pub struct Registry {
    connections: Vec<Arc<dyn Connection>>,
}

impl Registry {
    /// Adds `c`, or replaces the one with its id in place.
    pub fn register(&mut self, c: Arc<dyn Connection>) {
        match self.connections.iter_mut().find(|old| old.id() == c.id()) {
            Some(old) => *old = c,
            None => self.connections.push(c),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Arc<dyn Connection>> {
        self.connections.iter().find(|c| c.id() == id)
    }

    pub fn in_group(&self, group: Group) -> impl Iterator<Item = &Arc<dyn Connection>> {
        self.connections.iter().filter(move |c| c.group() == group)
    }

    /// Checks every connection at once and waits at most `limit` for them.
    /// One that has not answered by then is Offline: what hangs is a network
    /// or a CLI that can't reach its service. In registry order, with ids.
    pub fn check_all(&self, limit: Duration) -> Vec<(String, Status)> {
        let (tx, rx) = mpsc::channel();
        for (i, c) in self.connections.iter().enumerate() {
            let (c, tx) = (Arc::clone(c), tx.clone());
            // Detached: a check that hangs is left to end on its own, and
            // its answer goes nowhere.
            std::thread::spawn(move || {
                let _ = tx.send((i, c.check()));
            });
        }
        drop(tx);
        let mut found: Vec<Option<Status>> = vec![None; self.connections.len()];
        let deadline = Instant::now() + limit;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok((i, status)) => found[i] = Some(status),
                Err(_) => break,
            }
        }
        self.connections
            .iter()
            .zip(found)
            .map(|(c, s)| (c.id().to_string(), s.unwrap_or(Status::Offline)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::SharedString;

    struct Fake {
        id: &'static str,
        group: Group,
        status: Status,
        delay: Duration,
    }

    impl Connection for Fake {
        fn id(&self) -> &str {
            self.id
        }
        fn group(&self) -> Group {
            self.group
        }
        fn label(&self) -> SharedString {
            self.id.into()
        }
        fn check(&self) -> Status {
            std::thread::sleep(self.delay);
            self.status.clone()
        }
    }

    fn fake(id: &'static str, group: Group, status: Status) -> Arc<dyn Connection> {
        Arc::new(Fake {
            id,
            group,
            status,
            delay: Duration::ZERO,
        })
    }

    fn ready() -> Status {
        Status::Ready { who: None }
    }

    #[test]
    fn registering_an_id_again_replaces_it_in_place() {
        let mut r = Registry::default();
        r.register(fake("git", Group::Code, Status::NeedsSignIn));
        r.register(fake("agent:claude", Group::Agents, ready()));
        r.register(fake("git", Group::Code, ready()));
        let ids: Vec<&str> = r.connections.iter().map(|c| c.id()).collect();
        assert_eq!(ids, ["git", "agent:claude"]);
        assert_eq!(r.get("git").unwrap().check(), ready());
        assert!(r.get("linear").is_none());
    }

    #[test]
    fn a_group_lists_its_own() {
        let mut r = Registry::default();
        r.register(fake("agent:claude", Group::Agents, ready()));
        r.register(fake("git", Group::Code, ready()));
        r.register(fake("agent:codex", Group::Agents, ready()));
        let ids: Vec<&str> = r.in_group(Group::Agents).map(|c| c.id()).collect();
        assert_eq!(ids, ["agent:claude", "agent:codex"]);
    }

    #[test]
    fn check_all_keeps_the_order_and_a_hung_check_is_offline() {
        let mut r = Registry::default();
        r.register(Arc::new(Fake {
            id: "slow",
            group: Group::Services,
            status: ready(),
            delay: Duration::from_secs(5),
        }));
        r.register(fake("git", Group::Code, Status::NeedsSignIn));
        let started = std::time::Instant::now();
        let all = r.check_all(Duration::from_millis(200));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            all,
            [
                ("slow".to_string(), Status::Offline),
                ("git".to_string(), Status::NeedsSignIn),
            ]
        );
    }
}
