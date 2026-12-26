//! Giving a cloud environment its secrets. An environment is locked until a
//! device that has the keychain open gives them. The keychain lists the ones a
//! person made or unlocked: only those get theirs without asking, so the
//! server cannot invent one to collect secrets.

use std::hash::{Hash as _, Hasher as _};

use super::{AnyKeychain, Change, Entry, Problem, State};
use crate::cloud::{self, CloudKeychain, CloudSecret, Lock};
use crate::secret::Secret;

/// What a person or the app asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// The person unlocks it, now and from now on.
    Unlock,
    /// It is one of theirs already: give it what the keychain has for it now.
    Give,
    /// Without the secret with this id.
    TakeBack(String),
    GiveBack(String),
    /// Take everything back, and ask again next time.
    Lock,
}

/// The environment, as the account's server reaches it, or a fake one.
pub trait Environment {
    fn give(&self, secrets: &[&Entry]) -> Result<CloudKeychain, cloud::Error>;
    fn lock(&self) -> Result<CloudKeychain, cloud::Error>;
}

pub struct Online {
    pub base: String,
    pub session: Secret,
    pub label: String,
}

impl Environment for Online {
    fn give(&self, secrets: &[&Entry]) -> Result<CloudKeychain, cloud::Error> {
        cloud::give_cloud_keychain(&self.base, self.session.expose(), &self.label, secrets)
    }
    fn lock(&self) -> Result<CloudKeychain, cloud::Error> {
        cloud::lock_cloud_keychain(&self.base, self.session.expose(), &self.label)
    }
}

/// How the environment is after an act.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// None when it was not reached: it sleeps, and gets them once it runs.
    pub keychain: Option<CloudKeychain>,
    /// Of what it has now, for [`differs`].
    pub print: u64,
}

/// Does `act` for the environment `label`. The keychain is read again first,
/// so a computer that was behind does not give back what another took away.
/// `takes` is whether the environment can take secrets now.
pub fn act(
    k: &AnyKeychain,
    label: &str,
    takes: bool,
    act: &Act,
    environment: &dyn Environment,
) -> Result<Done, Problem> {
    let label = label.to_string();
    let change = match act {
        Act::Give => None,
        Act::Unlock => Some(Change::Trust(label.clone())),
        Act::TakeBack(id) => Some(Change::TakeBack {
            id: id.clone(),
            label: label.clone(),
        }),
        Act::GiveBack(id) => Some(Change::GiveBack {
            id: id.clone(),
            label: label.clone(),
        }),
        // First, so no other device unlocks it again meanwhile.
        Act::Lock => Some(Change::Distrust(label.clone())),
    };
    if let Some(change) = change {
        match k.change(&change) {
            // A computer that cannot open the keychain can still take back.
            Err(Problem::NotOpen) if *act == Act::Lock => {}
            done => {
                done?;
            }
        }
    }
    if *act == Act::Lock {
        return Ok(Done {
            keychain: Some(environment.lock()?),
            print: print(&[]),
        });
    }
    let open = match k.state()? {
        State::Open(open) if !open.offline => open,
        _ => return Err(Problem::NotOpen),
    };
    if !open.contents.trusts(&label) {
        return Err(Problem::NotOpen);
    }
    let secrets = open.contents.for_cloud(&label);
    Ok(Done {
        keychain: takes.then(|| environment.give(&secrets)).transpose()?,
        print: print(&secrets),
    })
}

/// A mark of these secrets with their values, to tell when they changed. It
/// is only kept in memory.
pub fn print(secrets: &[&Entry]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    for s in secrets {
        (&s.name, &s.variable, &s.hosts, s.value.expose()).hash(&mut h);
    }
    h.finish()
}

/// How far a device's clock may be behind the service's before a change on it
/// looks older than it is.
const CLOCKS: u64 = 600;

/// Whether an unlocked environment may have other secrets than these. The
/// service does not tell the values, so one that changed lately counts.
pub fn differs(has: &CloudKeychain, secrets: &[&Entry]) -> bool {
    if has.state != Lock::Unlocked {
        return true;
    }
    let mut now: Vec<CloudSecret> = secrets
        .iter()
        .map(|s| CloudSecret {
            name: s.name.clone(),
            variable: s.variable.clone(),
            hosts: s.hosts.clone(),
        })
        .collect();
    let mut had = has.secrets.clone();
    now.sort();
    had.sort();
    let at = has.at.unwrap_or(0);
    now != had || secrets.iter().any(|s| s.changed + CLOCKS > at)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::keychain::Keychain;
    use crate::keychain::contents::tests::draft;
    use crate::keychain::pretend::{ACCOUNT, Drawer, Line};

    const LABEL: &str = "abcdefghijklmnop";

    /// An environment in memory: the variables and values it was given.
    #[derive(Default)]
    struct Fake(RefCell<Option<Vec<(String, String)>>>);

    impl Fake {
        fn has(&self) -> Option<Vec<String>> {
            let given = self.0.borrow();
            given
                .as_ref()
                .map(|g| g.iter().map(|(v, _)| v.clone()).collect())
        }
    }

    fn answer(state: Lock, secrets: &[&Entry]) -> CloudKeychain {
        CloudKeychain {
            state,
            secrets: secrets
                .iter()
                .map(|s| CloudSecret {
                    name: s.name.clone(),
                    variable: s.variable.clone(),
                    hosts: s.hosts.clone(),
                })
                .collect(),
            at: Some(5_000),
            placeholders: Default::default(),
        }
    }

    impl Environment for Fake {
        fn give(&self, secrets: &[&Entry]) -> Result<CloudKeychain, cloud::Error> {
            let given = secrets
                .iter()
                .map(|s| (s.variable.clone(), s.value.expose().to_string()));
            *self.0.borrow_mut() = Some(given.collect());
            Ok(answer(Lock::Unlocked, secrets))
        }
        fn lock(&self) -> Result<CloudKeychain, cloud::Error> {
            *self.0.borrow_mut() = None;
            Ok(answer(Lock::Locked, &[]))
        }
    }

    /// Two computers with the same keychain, which holds two secrets.
    fn two() -> (AnyKeychain, AnyKeychain) {
        let line = Line::default();
        let device = || Keychain::new(ACCOUNT, line.clone(), Drawer::default()).boxed();
        let (one, two) = (device(), device());
        let code = one.make("One").unwrap();
        for (id, variable) in [("a", "STRIPE_API_KEY"), ("b", "NPM_TOKEN")] {
            one.change(&Change::Save(draft(id, variable))).unwrap();
        }
        two.recover(&code, "Two").unwrap();
        (one, two)
    }

    #[test]
    fn only_an_environment_the_keychain_lists_is_given_secrets() {
        let (k, _) = two();
        let there = Fake::default();
        assert!(matches!(
            act(&k, LABEL, true, &Act::Give, &there),
            Err(Problem::NotOpen)
        ));
        assert_eq!(there.has(), None);
        act(&k, LABEL, true, &Act::Unlock, &there).unwrap();
        assert_eq!(there.has().unwrap(), ["STRIPE_API_KEY", "NPM_TOKEN"]);
        // Without asking from now on.
        there.lock().unwrap();
        act(&k, LABEL, true, &Act::Give, &there).unwrap();
        assert!(there.has().is_some());
    }

    #[test]
    fn one_that_sleeps_is_unlocked_once_it_runs() {
        let (k, _) = two();
        let there = Fake::default();
        let done = act(&k, LABEL, false, &Act::Unlock, &there).unwrap();
        assert_eq!(done.keychain, None);
        assert_eq!(there.has(), None);
        act(&k, LABEL, true, &Act::Give, &there).unwrap();
        assert!(there.has().is_some());
    }

    #[test]
    fn a_computer_that_is_behind_does_not_give_back_what_another_took() {
        let (one, two) = two();
        let there = Fake::default();
        act(&one, LABEL, true, &Act::Unlock, &there).unwrap();
        act(&two, LABEL, true, &Act::TakeBack("a".into()), &there).unwrap();
        assert_eq!(there.has().unwrap(), ["NPM_TOKEN"]);
        act(&one, LABEL, true, &Act::Give, &there).unwrap();
        assert_eq!(there.has().unwrap(), ["NPM_TOKEN"]);
        act(&one, LABEL, true, &Act::GiveBack("a".into()), &there).unwrap();
        assert_eq!(there.has().unwrap().len(), 2);
    }

    #[test]
    fn a_lock_takes_all_back_and_asks_again() {
        let (one, two) = two();
        let there = Fake::default();
        act(&one, LABEL, true, &Act::Unlock, &there).unwrap();
        act(&one, LABEL, true, &Act::Lock, &there).unwrap();
        assert_eq!(there.has(), None);
        assert!(act(&two, LABEL, true, &Act::Give, &there).is_err());
        assert_eq!(there.has(), None);

        // Also from a computer that cannot open the keychain.
        act(&one, LABEL, true, &Act::Unlock, &there).unwrap();
        let stranger = Keychain::new(ACCOUNT, Line::default(), Drawer::default()).boxed();
        act(&stranger, LABEL, true, &Act::Lock, &there).unwrap();
        assert_eq!(there.has(), None);
    }

    #[test]
    fn a_change_is_seen_in_the_names_or_by_its_time() {
        let (k, _) = two();
        let Ok(State::Open(open)) = k.state() else {
            panic!("not open");
        };
        let mut c = open.contents;
        for s in &mut c.secrets {
            s.changed = 1_000;
        }
        let list = c.for_cloud(LABEL);
        let had = answer(Lock::Unlocked, &list);
        assert!(!differs(&had, &list));
        assert!(differs(&had, &list[1..]));
        assert!(differs(&answer(Lock::Locked, &[]), &list));
        let before = print(&list);
        c.secrets[0].value = "another".into();
        assert_ne!(print(&c.for_cloud(LABEL)), before);
        c.secrets[0].changed = 4_900;
        assert!(differs(&had, &c.for_cloud(LABEL)));
    }
}
