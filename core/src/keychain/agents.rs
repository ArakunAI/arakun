//! The keychain as agents reach it: the secrets those on this computer may
//! ask for, and saving one that a person types into an agent's card. The app
//! says how to reach the signed-in account's ([`set_reach`]). A server has no
//! account, so its agents find nothing here.

use std::sync::{Arc, RwLock};

use super::{AnyKeychain, Change, Draft, Entry, Environment, Open, Problem, State};
use crate::secret::Secret;

/// The signed-in account's keychain and its cloud environments.
pub trait Reach: Send + Sync {
    fn keychain(&self) -> AnyKeychain;
    fn environment(&self, label: &str) -> Box<dyn Environment + Send>;
}

static REACH: RwLock<Option<Arc<dyn Reach>>> = RwLock::new(None);

/// `None` when nobody is signed in.
pub fn set_reach(reach: Option<Arc<dyn Reach>>) {
    *REACH.write().unwrap_or_else(|e| e.into_inner()) = reach;
}

fn reach() -> Option<Arc<dyn Reach>> {
    REACH.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn open() -> Result<Option<Open>, Problem> {
    let Some(reach) = reach() else {
        return Ok(None);
    };
    Ok(match reach.keychain().state()? {
        State::Open(open) => Some(open),
        _ => None,
    })
}

/// The secrets that agents on the person's computers may ask for. None when
/// this computer has no keychain open.
pub fn for_computers() -> Result<Vec<Entry>, Problem> {
    let mut secrets = open()?.map(|o| o.contents.secrets).unwrap_or_default();
    secrets.retain(|s| s.computers);
    Ok(secrets)
}

/// Whether a secret can be saved now for an agent here, or for one in the
/// cloud environment `label`. An environment the person has not unlocked is
/// left out: it would get every other secret with this one.
pub fn takes(label: Option<&str>) -> bool {
    matches!(open(), Ok(Some(o)) if !o.offline && label.is_none_or(|l| o.contents.trusts(l)))
}

/// Saves the secrets of one card, all or none, and returns what the agent
/// that waits gets for each: its value here, or its placeholder in the cloud
/// environment `label`. After an error the same drafts can be saved again.
pub fn save(drafts: Vec<Draft>, label: Option<&str>) -> Result<Vec<Secret>, Problem> {
    let reach = reach().ok_or(Problem::NotOpen)?;
    let k = reach.keychain();
    if !takes(label) {
        return Err(Problem::NotOpen);
    }
    let ids: Vec<String> = drafts.iter().map(|d| d.id.clone()).collect();
    k.change(&Change::SaveAll(drafts))?;
    let State::Open(open) = k.state()? else {
        return Err(Problem::NotOpen);
    };
    let Some(label) = label else {
        let secrets = &open.contents.secrets;
        let value = |id| {
            secrets
                .iter()
                .find(|s| s.id == *id)
                .map(|s| s.value.clone())
        };
        return ids
            .iter()
            .map(|id| value(id).ok_or(Problem::NotOpen))
            .collect();
    };
    let secrets = open.contents.for_cloud(label);
    // Another secret can have the same variable there and go first.
    let variables = ids
        .iter()
        .map(|id| secrets.iter().find(|s| s.id == *id).map(|s| &s.variable))
        .collect::<Option<Vec<_>>>()
        .ok_or(Problem::NotGiven)?;
    let given = reach.environment(label).give(&secrets)?;
    let placeholder = |v| given.placeholders.get(v).map(|p| Secret::new(p.clone()));
    variables
        .into_iter()
        .map(|v| placeholder(v).ok_or(Problem::NotGiven))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Mutex, MutexGuard};

    use super::super::pretend::{ACCOUNT, Drawer, Line};
    use super::super::{Cloud, Keychain, new_id};
    use super::*;
    use crate::cloud::{self, CloudKeychain, Lock};

    /// A signed-in account in memory. The keychain is this computer's while
    /// the guard is held.
    pub(crate) struct Pretend {
        pub line: Line,
        drawer: Drawer,
        given: Arc<Mutex<Vec<String>>>,
    }

    struct There(Arc<Mutex<Vec<String>>>);

    impl Environment for There {
        fn give(&self, secrets: &[&Entry]) -> Result<CloudKeychain, cloud::Error> {
            *self.0.lock().unwrap() = secrets.iter().map(|s| s.variable.clone()).collect();
            Ok(CloudKeychain {
                state: Lock::Unlocked,
                secrets: Vec::new(),
                at: None,
                placeholders: secrets
                    .iter()
                    .map(|s| (s.variable.clone(), format!("stand-in for {}", s.name)))
                    .collect(),
            })
        }
        fn lock(&self) -> Result<CloudKeychain, cloud::Error> {
            Err(cloud::Error::SignedOut)
        }
    }

    impl Reach for Pretend {
        fn keychain(&self) -> AnyKeychain {
            Keychain::new(ACCOUNT, self.line.clone(), self.drawer.clone()).boxed()
        }
        fn environment(&self, _label: &str) -> Box<dyn Environment + Send> {
            Box::new(There(self.given.clone()))
        }
    }

    pub(crate) struct Held(#[allow(dead_code)] MutexGuard<'static, ()>);

    impl Drop for Held {
        fn drop(&mut self) {
            set_reach(None);
        }
    }

    pub(crate) fn signed_in() -> (Held, Arc<Pretend>) {
        static ONE: Mutex<()> = Mutex::new(());
        let held = Held(ONE.lock().unwrap_or_else(|e| e.into_inner()));
        let me = Arc::new(Pretend {
            line: Line::default(),
            drawer: Drawer::default(),
            given: Arc::default(),
        });
        set_reach(Some(me.clone()));
        (held, me)
    }

    pub(crate) fn draft(name: &str, variable: &str, computers: bool) -> Draft {
        Draft {
            id: new_id(),
            name: name.into(),
            variable: variable.into(),
            hosts: vec!["api.example.com".into()],
            value: Some(format!("value of {name}").into()),
            cloud: Cloud::Every,
            computers,
            was: None,
        }
    }

    fn names() -> Vec<String> {
        let list = for_computers().unwrap();
        list.into_iter().map(|s| s.name).collect()
    }

    #[test]
    fn agents_here_find_only_what_is_for_the_computers() {
        let (_held, me) = signed_in();
        assert!(names().is_empty(), "there is no keychain yet");
        assert!(!takes(None));
        let k = me.keychain();
        k.make("Laptop").unwrap();
        assert!(takes(None));
        for d in [draft("Here", "HERE", true), draft("Away", "AWAY", false)] {
            k.change(&Change::Save(d)).unwrap();
        }
        assert_eq!(names(), ["Here"]);

        // The last copy can be read, and not saved to.
        me.line.cut(true);
        assert_eq!(names(), ["Here"]);
        assert!(!takes(None));
        set_reach(None);
        assert!(names().is_empty());
    }

    #[test]
    fn a_secret_saved_here_gives_the_agent_its_value() {
        let (_held, me) = signed_in();
        me.keychain().make("Laptop").unwrap();
        let d = draft("Stripe", "STRIPE_API_KEY", true);
        let got = save(vec![d.clone()], None).unwrap();
        assert_eq!(got[0].expose(), "value of Stripe");
        // A second try of the same card is not a second secret.
        save(vec![d], None).unwrap();
        assert_eq!(names(), ["Stripe"]);
        assert!(matches!(
            save(vec![draft("stripe", "OTHER", true)], None),
            Err(Problem::Refused(_))
        ));
        assert!(me.given.lock().unwrap().is_empty());

        // The fields of a card come back in its order.
        let pair = ["Password", "Login"].map(|n| draft(n, &n.to_uppercase(), true));
        let got = save(pair.to_vec(), None).unwrap();
        let got: Vec<&str> = got.iter().map(Secret::expose).collect();
        assert_eq!(got, ["value of Password", "value of Login"]);
    }

    #[test]
    fn a_cloud_environment_gets_a_placeholder_and_only_once_it_was_unlocked() {
        let (_held, me) = signed_in();
        let k = me.keychain();
        k.make("Laptop").unwrap();
        let there = Some("cloudcloudcloud1");
        assert!(!takes(there));
        let d = draft("Stripe", "STRIPE_API_KEY", true);
        let first = save(vec![d.clone()], there);
        assert!(matches!(first, Err(Problem::NotOpen)));
        assert!(me.given.lock().unwrap().is_empty());

        k.change(&Change::Trust("cloudcloudcloud1".into())).unwrap();
        assert!(takes(there));
        let got = save(vec![d], there).unwrap();
        assert_eq!(got[0].expose(), "stand-in for Stripe");
        assert_eq!(*me.given.lock().unwrap(), ["STRIPE_API_KEY"]);

        // One chosen for the environment has the variable already.
        let mut chosen = draft("Mine", "NPM_TOKEN", true);
        chosen.cloud = Cloud::Only(vec!["cloudcloudcloud1".into()]);
        k.change(&Change::Save(chosen)).unwrap();
        let every = draft("Every", "NPM_TOKEN", true);
        assert!(matches!(save(vec![every], there), Err(Problem::NotGiven)));
    }
}
