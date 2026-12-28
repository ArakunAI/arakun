//! The keychain as agents reach it: the secrets those on this computer may
//! ask for, and saving one that a person types into an agent's card. The app
//! says how to reach the signed-in account's ([`set_reach`]). A server has no
//! account, so its agents find nothing here.

use std::sync::{Arc, RwLock};

use super::{
    AnyKeychain, Change, Contents, Draft, Entry, Environment, Open, Problem, RecoveryCode, State,
    device_name,
};
use crate::cloud;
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

/// What a card can do with the keychain for an agent on the person's computers
/// or servers, or in the cloud environment `label`.
#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    /// A secret can be saved now. These are the ones it has.
    Open(Vec<Kept>),
    /// The account has no keychain.
    NoneYet,
    SignedOut,
    /// This computer cannot open it.
    Shut,
    /// It can be read at most, not changed.
    Offline,
    /// The person has not unlocked the environment: it would get every other
    /// secret with this one.
    Locked,
    Failed(Problem),
}

/// A secret the keychain has, without its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// The secret as it is, to put a new value in.
    pub draft: Draft,
    /// Whether an agent in the place that was asked about gets it.
    pub here: bool,
}

pub fn access(label: Option<&str>) -> Access {
    let c = match opened(label) {
        Ok(contents) => contents,
        Err(why) => return why,
    };
    let there = label.map(|l| c.for_cloud(l));
    let here = |s: &Entry| match &there {
        Some(there) => there.iter().any(|t| t.id == s.id),
        None => s.computers,
    };
    let kept = |s: &Entry| Kept {
        draft: s.draft(),
        here: here(s),
    };
    Access::Open(c.secrets.iter().map(kept).collect())
}

/// What the keychain has, when it can be changed for an agent in that place,
/// or else why not.
fn opened(label: Option<&str>) -> Result<Contents, Access> {
    let reach = reach().ok_or(Access::SignedOut)?;
    let open = match reach.keychain().state() {
        Ok(State::Open(open)) => open,
        Ok(State::None { .. }) => return Err(Access::NoneYet),
        Ok(State::Outside(_)) => return Err(Access::Shut),
        Err(Problem::Cloud(cloud::Error::SignedOut)) => return Err(Access::SignedOut),
        Err(Problem::Cloud(cloud::Error::Unreachable(_))) => return Err(Access::Offline),
        Err(e) => return Err(Access::Failed(e)),
    };
    if open.offline {
        return Err(Access::Offline);
    }
    if label.is_some_and(|l| !open.contents.trusts(l)) {
        return Err(Access::Locked);
    }
    Ok(open.contents)
}

/// Makes the person's keychain and saves the first secrets in it. The code is
/// theirs to see also when saving failed: it is shown only once.
#[allow(clippy::type_complexity)]
pub fn make_and_save(
    drafts: Vec<Draft>,
    label: Option<&str>,
) -> Result<(RecoveryCode, Result<Vec<Secret>, Problem>), Problem> {
    let k = reach().ok_or(Problem::NotOpen)?.keychain();
    let code = k.make(&device_name())?;
    // The card said that the environment gets what is saved from there, and
    // the keychain has nothing else yet.
    let listed = match label {
        Some(l) => k.change(&Change::Trust(l.to_string())).map(|_| ()),
        None => Ok(()),
    };
    Ok((code, listed.and_then(|()| save(drafts, label))))
}

/// The code of a keychain that a card made, until the app shows it. It is not
/// in the session's view, which can close before that.
pub struct UnseenCode(pub RecoveryCode);

impl gpui::Global for UnseenCode {}

/// Saves the secrets of one card, all or none, and returns what the agent
/// that waits gets for each: its value here, or its placeholder in the cloud
/// environment `label`. After an error the same drafts can be saved again,
/// but not over a secret that another device changed since they were made.
pub fn save(drafts: Vec<Draft>, label: Option<&str>) -> Result<Vec<Secret>, Problem> {
    let reach = reach().ok_or(Problem::NotOpen)?;
    let k = reach.keychain();
    let mut contents = opened(label).map_err(|_| Problem::NotOpen)?;
    let as_it_was = |d: &&Draft| {
        let same = |s: &Entry| s.id == d.id && Some(s.changed) == d.was;
        d.was.is_none() || contents.secrets.iter().any(same)
    };
    if let Some(d) = drafts.iter().find(|d| !as_it_was(d)) {
        return Err(Problem::Changed(d.name.clone()));
    }
    let ids: Vec<String> = drafts.iter().map(|d| d.id.clone()).collect();
    let all = Change::SaveAll(drafts);
    if let Some(l) = label {
        // Told before it is saved: a secret chosen for the environment can
        // have the same variable, and that one goes first.
        contents.apply(&all, 0)?;
        let there = contents.for_cloud(l);
        if !ids.iter().all(|id| there.iter().any(|s| s.id == *id)) {
            return Err(Problem::NotThere);
        }
    }
    k.change(&all)?;
    hand_out(&*reach, &ids, label)
}

/// What the agent that waits gets for secrets the person picked on its card,
/// as [`save`] returns it. Each has to be there still, and to work in the
/// agent's place.
pub fn use_kept(picked: &[Kept], label: Option<&str>) -> Result<Vec<Secret>, Problem> {
    let reach = reach().ok_or(Problem::NotOpen)?;
    let Access::Open(kept) = access(label) else {
        return Err(Problem::NotOpen);
    };
    let there = |p: &&Kept| kept.iter().any(|k| k.here && k.draft.id == p.draft.id);
    if let Some(gone) = picked.iter().find(|p| !there(p)) {
        return Err(Problem::Changed(gone.draft.name.clone()));
    }
    let ids: Vec<String> = picked.iter().map(|p| p.draft.id.clone()).collect();
    hand_out(&*reach, &ids, label)
}

/// The value of each secret, or its placeholder in the cloud environment
/// `label`, which is given its secrets first.
fn hand_out(
    reach: &dyn Reach,
    ids: &[String],
    label: Option<&str>,
) -> Result<Vec<Secret>, Problem> {
    let State::Open(open) = reach.keychain().state()? else {
        return Err(Problem::NotOpen);
    };
    let Some(label) = label else {
        let secrets = &open.contents.secrets;
        let value = |id: &String| {
            let entry = secrets.iter().find(|s| s.id == *id);
            entry.map(|s| s.value.clone()).ok_or(Problem::NotOpen)
        };
        return ids.iter().map(value).collect();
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

    fn takes(label: Option<&str>) -> bool {
        matches!(access(label), Access::Open(_))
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
        let refused = save(vec![every], there);
        assert!(matches!(refused, Err(Problem::NotThere)));
        let Ok(State::Open(open)) = k.state() else {
            panic!("not open");
        };
        assert!(open.contents.secrets.iter().all(|s| s.name != "Every"));
    }

    #[test]
    fn a_card_hears_why_the_keychain_takes_nothing() {
        let (_held, me) = signed_in();
        let there = Some("cloudcloudcloud1");
        assert_eq!(access(None), Access::NoneYet);
        let k = me.keychain();
        k.make("Laptop").unwrap();
        assert_eq!(access(None), Access::Open(Vec::new()));
        assert_eq!(access(there), Access::Locked);

        // Another computer of the account.
        let other = Pretend {
            line: me.line.clone(),
            drawer: Drawer::default(),
            given: Arc::default(),
        };
        set_reach(Some(Arc::new(other)));
        assert_eq!(access(None), Access::Shut);
        set_reach(Some(me.clone()));

        me.line.cut(true);
        assert_eq!(access(None), Access::Offline);
        assert_eq!(access(there), Access::Offline);
        set_reach(None);
        assert_eq!(access(None), Access::SignedOut);
        assert_eq!(access(there), Access::SignedOut);
    }

    #[test]
    fn a_card_sees_what_there_is_without_the_values() {
        let (_held, me) = signed_in();
        let k = me.keychain();
        k.make("Laptop").unwrap();
        k.change(&Change::Trust("cloudcloudcloud1".into())).unwrap();
        let mut local = draft("Local", "", true);
        (local.hosts, local.cloud) = (Vec::new(), Cloud::Only(Vec::new()));
        for d in [local, draft("Away", "AWAY", false)] {
            k.change(&Change::Save(d)).unwrap();
        }
        let here = |label| {
            let Access::Open(kept) = access(label) else {
                panic!("not open");
            };
            assert!(kept.iter().all(|k| k.draft.value.is_none()));
            let here = kept.into_iter().filter(|k| k.here);
            here.map(|k| k.draft.name).collect::<Vec<_>>()
        };
        assert_eq!(here(None), ["Local"]);
        assert_eq!(here(Some("cloudcloudcloud1")), ["Away"]);
    }

    #[test]
    fn a_secret_that_changed_elsewhere_is_not_replaced() {
        let (_held, me) = signed_in();
        me.keychain().make("Laptop").unwrap();
        let first = draft("Stripe", "STRIPE_API_KEY", true);
        save(vec![first.clone()], None).unwrap();
        let Access::Open(kept) = access(None) else {
            panic!("not open");
        };
        let new = Draft {
            value: Some("newer".into()),
            ..kept[0].draft.clone()
        };
        let stale = Draft {
            was: new.was.map(|at| at - 1),
            ..new.clone()
        };
        let refused = save(vec![stale], None);
        assert!(matches!(refused, Err(Problem::Changed(name)) if name == "Stripe"));
        assert_eq!(save(vec![new.clone()], None).unwrap()[0].expose(), "newer");

        me.keychain().change(&Change::Delete(first.id)).unwrap();
        assert!(matches!(save(vec![new], None), Err(Problem::Changed(_))));
        assert!(names().is_empty());
    }

    #[test]
    fn a_picked_secret_is_given_alone_and_only_where_it_works() {
        let (_held, me) = signed_in();
        me.keychain().make("Laptop").unwrap();
        let there = Some("cloudcloudcloud1");
        let trust = Change::Trust("cloudcloudcloud1".into());
        me.keychain().change(&trust).unwrap();
        let mut home = draft("Home", "HOME_KEY", true);
        home.cloud = Cloud::Only(Vec::new());
        let away = draft("Away", "AWAY_KEY", false);
        save(vec![home, away, draft("Both", "BOTH_KEY", true)], None).unwrap();
        let pick = |name: &str, label| {
            let Access::Open(kept) = access(label) else {
                panic!("not open");
            };
            let found = kept.into_iter().find(|k| k.draft.name == name);
            vec![found.unwrap()]
        };
        let got = |name, label| use_kept(&pick(name, label), label);
        let here = got("Both", None).unwrap();
        assert_eq!((here.len(), here[0].expose()), (1, "value of Both"));
        assert!(matches!(got("Away", None), Err(Problem::Changed(n)) if n == "Away"));
        // In a cloud environment the agent never gets the value.
        let placeholder = got("Away", there).unwrap();
        assert_ne!(placeholder[0].expose(), "value of Away");
        assert!(matches!(got("Home", there), Err(Problem::Changed(_))));

        // Deleted on another device since the card listed it.
        let picked = pick("Both", None);
        let id = picked[0].draft.id.clone();
        me.keychain().change(&Change::Delete(id)).unwrap();
        assert!(matches!(use_kept(&picked, None), Err(Problem::Changed(_))));
    }

    #[test]
    fn a_first_secret_makes_the_keychain() {
        let (_held, me) = signed_in();
        let there = Some("cloudcloudcloud1");
        let d = draft("Stripe", "STRIPE_API_KEY", true);
        let (code, saved) = make_and_save(vec![d.clone()], there).unwrap();
        assert_eq!(saved.unwrap()[0].expose(), "stand-in for Stripe");
        assert!(takes(None) && takes(there));
        assert!(!takes(Some("cloudcloudcloud2")));
        // The code is the one of this keychain.
        let other = Keychain::new(ACCOUNT, me.line.clone(), Drawer::default());
        other.recover(&code, "Phone").unwrap();
        assert!(matches!(make_and_save(vec![d], None), Err(Problem::Exists)));
    }

    #[test]
    fn the_code_is_kept_when_the_first_secret_is_refused() {
        let (_held, _me) = signed_in();
        let mut bad = draft("Stripe", "STRIPE_API_KEY", true);
        bad.hosts = vec!["localhost".into()];
        let (_code, saved) = make_and_save(vec![bad], None).unwrap();
        assert!(matches!(saved, Err(Problem::Refused(_))));
        // The keychain is there, so the next try only saves.
        assert_eq!(access(None), Access::Open(Vec::new()));
    }
}
