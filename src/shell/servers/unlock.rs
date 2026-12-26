//! Giving the account's cloud environments their secrets from the keychain.
//! One the keychain lists gets them without a word: once it first runs, after
//! a restore, and when a secret changes. Any other waits for **Unlock** on its
//! page. `core/src/keychain/unlock.rs` does the work.

use std::collections::BTreeMap;

use super::*;
use crate::cloud::{self, CloudKeychain, CloudMachine, Lock};
use crate::keychain::{Act, Change, Contents, Done, Problem, State, differs, print};
use crate::servers_view::{CloudRow, CloudState, KeyRow, Keys, KeysState};

/// What this app last gave an environment, by its label.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Given {
    Giving,
    /// The mark of what it has ([`print`]).
    Gave(u64),
    /// Not tried again by itself with the same secrets.
    Failed {
        print: u64,
        why: String,
    },
}

/// Whether the environment can take secrets now. The first ones need it
/// awake, with its server installed; later ones reach it asleep too.
fn takes(m: &CloudMachine) -> bool {
    m.keychain == Some(Lock::Unlocked) || (m.running && !m.installing)
}

/// Whether to give the environment its secrets without asking.
fn due(c: &Contents, m: &CloudMachine, has: Option<&CloudKeychain>, given: Option<&Given>) -> bool {
    if !c.trusts(&m.label) || !takes(m) {
        return false;
    }
    let list = c.for_cloud(&m.label);
    match (m.keychain, given) {
        (None | Some(Lock::Update), _) | (_, Some(Given::Giving)) => false,
        (_, Some(Given::Failed { print: tried, .. })) if *tried == print(&list) => false,
        (Some(Lock::Locked), _) => true,
        (Some(Lock::Unlocked), Some(Given::Gave(had))) => *had != print(&list),
        (Some(Lock::Unlocked), _) => has.is_some_and(|has| differs(has, &list)),
    }
}

/// The Keychain card of an environment, or `None` when there is nothing to
/// say: a service without keychains, or an account without one.
fn keys(
    mine: Option<&State>,
    m: &CloudMachine,
    has: Option<&CloudKeychain>,
    given: Option<&Given>,
) -> Option<Keys> {
    let lock = m.keychain?;
    let open = match mine? {
        State::Open(open) => Some(open),
        State::None { .. } if lock != Lock::Unlocked => return None,
        _ => None,
    };
    let theirs = || -> Vec<KeyRow> {
        let secrets = has.map(|h| h.secrets.as_slice()).unwrap_or_default();
        let row = |s: &cloud::CloudSecret| KeyRow {
            id: None,
            name: s.name.clone(),
            variable: s.variable.clone(),
            hosts: s.hosts.join(", "),
            taken_back: false,
        };
        secrets.iter().map(row).collect()
    };
    let (state, rows) = match (open, lock) {
        (_, Lock::Update) => (KeysState::Update, Vec::new()),
        (None, _) => (KeysState::Shut, theirs()),
        (Some(open), _) if !open.contents.trusts(&m.label) => (KeysState::New, theirs()),
        (Some(_), Lock::Locked) => (KeysState::Locked, Vec::new()),
        (Some(open), Lock::Unlocked) => {
            let c = &open.contents;
            let row = |taken_back: bool| {
                move |s: &crate::keychain::Entry| KeyRow {
                    id: Some(s.id.clone()),
                    name: s.name.clone(),
                    variable: s.variable.clone(),
                    hosts: s.hosts.join(", "),
                    taken_back,
                }
            };
            let mut rows: Vec<_> = c.for_cloud(&m.label).into_iter().map(row(false)).collect();
            rows.extend(c.taken_back(&m.label).into_iter().map(row(true)));
            (KeysState::Unlocked, rows)
        }
    };
    Some(Keys {
        state,
        unlocked: lock == Lock::Unlocked,
        rows,
        busy: given == Some(&Given::Giving),
        offline: open.is_some_and(|o| o.offline),
        failed: match given {
            Some(Given::Failed { why, .. }) => Some(why.clone()),
            _ => None,
        },
    })
}

/// Shows what the environment has now before the account is asked again.
fn took(row: &mut CloudRow, label: &str, now: CloudKeychain) {
    if let CloudState::Ready { machines, .. } = &mut row.state
        && let Some(m) = machines.iter_mut().find(|m| m.label == label)
    {
        m.keychain = Some(now.state);
    }
    row.more.entry(label.to_string()).or_default().keychain = Some(now);
}

fn machines(row: &CloudRow) -> &[CloudMachine] {
    match &row.state {
        CloudState::Ready { machines, .. } => machines,
        _ => &[],
    }
}

impl Shell {
    /// The Keychain cards, by the label of their environment.
    pub(super) fn servers_keys(&self, row: &CloudRow, cx: &App) -> BTreeMap<String, Keys> {
        let store = self.keychain.read(cx);
        let given = self.servers.as_ref().map(|l| &l.cloud.given);
        machines(row)
            .iter()
            .filter_map(|m| {
                let has = row.more.get(&m.label).and_then(|m| m.keychain.as_ref());
                let given = given.and_then(|g| g.get(&m.label));
                Some((m.label.clone(), keys(store.state(), m, has, given)?))
            })
            .collect()
    }

    /// The account's environments were read: the keychain is too, which then
    /// gives those it lists what they lack.
    pub(super) fn servers_keys_read(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let row = &link.cloud.row;
        // A wake tries again.
        link.cloud.given.retain(|label, given| {
            !matches!(given, Given::Failed { .. })
                || machines(row).iter().any(|m| m.label == *label && takes(m))
        });
        if machines(row).iter().any(|m| m.keychain.is_some()) {
            self.keychain.update(cx, |k, cx| k.refresh(cx));
        }
    }

    /// Gives every environment that is due its secrets. Called when the
    /// keychain was read or changed.
    pub(in crate::shell) fn servers_keys_changed(&mut self, cx: &mut Context<Self>) {
        let Some(link) = &self.servers else {
            return;
        };
        let row = &link.cloud.row;
        let due: Vec<String> = match self.keychain.read(cx).editable() {
            Some(c) => machines(row)
                .iter()
                .filter(|m| {
                    let has = row.more.get(&m.label).and_then(|m| m.keychain.as_ref());
                    due(c, m, has, link.cloud.given.get(&m.label))
                })
                .map(|m| m.label.clone())
                .collect(),
            None => Vec::new(),
        };
        for label in due {
            self.servers_keychain(label, Act::Give, cx);
        }
        self.sync_servers_view(cx);
    }

    /// Does what the Keychain card of the environment `label` asked for.
    pub(super) fn servers_keychain(&mut self, label: String, act: Act, cx: &mut Context<Self>) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let store = self.keychain.read(cx);
        let Some(there) = store.environment(&label) else {
            return;
        };
        let Some(m) = machines(&link.cloud.row).iter().find(|m| m.label == label) else {
            return;
        };
        if link.cloud.given.get(&label) == Some(&Given::Giving) {
            return;
        }
        let takes = takes(m);
        let tried = store
            .open()
            .map_or(0, |o| print(&o.contents.for_cloud(&label)));
        link.cloud.given.insert(label.clone(), Given::Giving);
        let asked = link.cloud.asked.clone();
        let run = {
            let label = label.clone();
            self.keychain.update(cx, |k, cx| {
                k.run(
                    move |k| crate::keychain::act(k, &label, takes, &act, &*there),
                    cx,
                )
            })
        };
        cx.spawn(async move |this, cx| {
            let done = run.await;
            let _ = this.update(cx, |this, cx| {
                let Some(link) = &mut this.servers else {
                    return;
                };
                // Signed in again as someone else meanwhile: not theirs.
                if link.cloud.asked != asked {
                    return;
                }
                let given = &mut link.cloud.given;
                match done {
                    Ok(Done { keychain, print }) => {
                        match keychain {
                            Some(now) if now.state == Lock::Unlocked => {
                                given.insert(label.clone(), Given::Gave(print));
                                took(&mut link.cloud.row, &label, now);
                            }
                            Some(now) => {
                                given.remove(&label);
                                took(&mut link.cloud.row, &label, now);
                            }
                            None => {
                                given.remove(&label);
                            }
                        }
                        // It may have changed again meanwhile.
                        this.servers_keys_changed(cx);
                    }
                    Err(e) => {
                        let why = e.to_string();
                        given.insert(label, Given::Failed { print: tried, why });
                        this.sync_servers_view(cx);
                    }
                }
            });
        })
        .detach();
        self.sync_servers_view(cx);
    }

    /// An environment made in this app gets its secrets without asking.
    pub(super) fn servers_keychain_made(&mut self, label: String, cx: &mut Context<Self>) {
        self.keychain_change(Change::Trust(label), cx);
    }

    /// One that was removed is not listed any more.
    pub(super) fn servers_keychain_removed(&mut self, label: String, cx: &mut Context<Self>) {
        let store = self.keychain.read(cx);
        if store.editable().is_some_and(|c| c.mentions(&label)) {
            self.keychain_change(Change::Forget(label), cx);
        }
    }

    /// Without a keychain, or one this computer can open, there is nothing to
    /// change. A new environment then asks on its page.
    fn keychain_change(&mut self, change: Change, cx: &mut Context<Self>) {
        let run = self
            .keychain
            .update(cx, |k, cx| k.run(move |k| k.change(&change), cx));
        cx.background_spawn(async move {
            match run.await {
                Ok(_) | Err(Problem::NotOpen) => {}
                Err(e) => eprintln!("arakun: the keychain did not list the environment: {e}"),
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::{Cloud, Draft, Open};

    const LABEL: &str = "abcdefghijklmnop";

    fn contents(trusted: bool) -> Contents {
        let mut c = Contents::default();
        let draft = Draft {
            id: "a".into(),
            name: "Anthropic API key".into(),
            variable: "ANTHROPIC_API_KEY".into(),
            hosts: vec!["api.anthropic.com".into()],
            value: Some("made-up".into()),
            cloud: Cloud::Every,
            computers: true,
            was: None,
        };
        c.apply(&Change::Save(draft), 1_000).unwrap();
        if trusted {
            c.apply(&Change::Trust(LABEL.into()), 1_000).unwrap();
        }
        c
    }

    fn open(contents: Contents) -> State {
        State::Open(Open {
            contents,
            me: "me".into(),
            waiting: Vec::new(),
            offline: false,
        })
    }

    fn machine(lock: Option<Lock>, running: bool) -> CloudMachine {
        CloudMachine {
            keychain: lock,
            label: LABEL.into(),
            ..super::super::cloud::machine_for_tests(running)
        }
    }

    fn has(names: &[&str], at: u64) -> CloudKeychain {
        CloudKeychain {
            state: Lock::Unlocked,
            secrets: names
                .iter()
                .map(|n| cloud::CloudSecret {
                    name: n.to_string(),
                    variable: "ANTHROPIC_API_KEY".into(),
                    hosts: vec!["api.anthropic.com".into()],
                })
                .collect(),
            at: Some(at),
            placeholders: BTreeMap::new(),
        }
    }

    #[test]
    fn a_listed_environment_is_unlocked_once_its_server_is_there() {
        let c = contents(true);
        let locked = |running| machine(Some(Lock::Locked), running);
        assert!(due(&c, &locked(true), None, None));
        assert!(!due(&c, &locked(false), None, None));
        let installing = CloudMachine {
            installing: true,
            ..locked(true)
        };
        assert!(!due(&c, &installing, None, None));
        assert!(!due(&c, &locked(true), None, Some(&Given::Giving)));
        // One nobody made or unlocked asks first.
        assert!(!due(&contents(false), &locked(true), None, None));
        assert!(!due(&c, &machine(Some(Lock::Update), true), None, None));
        assert!(!due(&c, &machine(None, true), None, None));
        // Restored since this app gave it its secrets.
        let gave = Given::Gave(print(&c.for_cloud(LABEL)));
        assert!(due(&c, &locked(true), None, Some(&gave)));
    }

    #[test]
    fn a_changed_secret_is_given_again_also_asleep() {
        let c = contents(true);
        let m = machine(Some(Lock::Unlocked), false);
        let same = has(&["Anthropic API key"], 90_000);
        assert!(!due(&c, &m, Some(&same), None));
        assert!(due(&c, &m, Some(&has(&[], 90_000)), None));
        let gave = Given::Gave(print(&c.for_cloud(LABEL)));
        assert!(!due(&c, &m, Some(&same), Some(&gave)));
        assert!(due(&c, &m, Some(&same), Some(&Given::Gave(1))));
    }

    #[test]
    fn a_failure_is_not_repeated_until_something_changes() {
        let c = contents(true);
        let m = machine(Some(Lock::Locked), true);
        let failed = |print| Given::Failed {
            print,
            why: "no".into(),
        };
        assert!(!due(
            &c,
            &m,
            None,
            Some(&failed(print(&c.for_cloud(LABEL))))
        ));
        assert!(due(&c, &m, None, Some(&failed(1))));
    }

    #[test]
    fn the_card_says_what_this_computer_can_do() {
        let state = |mine: &State, lock| keys(Some(mine), &machine(Some(lock), true), None, None);
        let kind = |mine: &State, lock| state(mine, lock).map(|k| k.state);
        let (known, new) = (open(contents(true)), open(contents(false)));
        assert_eq!(kind(&known, Lock::Unlocked), Some(KeysState::Unlocked));
        assert_eq!(kind(&known, Lock::Locked), Some(KeysState::Locked));
        assert_eq!(kind(&known, Lock::Update), Some(KeysState::Update));
        assert_eq!(kind(&new, Lock::Locked), Some(KeysState::New));
        let outside = State::Outside(crate::keychain::Outside::New);
        assert_eq!(kind(&outside, Lock::Locked), Some(KeysState::Shut));
        // No keychain: nothing to say, unless one was deleted elsewhere.
        let none = State::None { deleted: false };
        assert_eq!(kind(&none, Lock::Locked), None);
        assert_eq!(kind(&none, Lock::Unlocked), Some(KeysState::Shut));
        // Not read yet, or a service without keychains.
        assert_eq!(
            keys(None, &machine(Some(Lock::Locked), true), None, None),
            None
        );
        assert_eq!(keys(Some(&known), &machine(None, true), None, None), None);
    }

    #[test]
    fn a_secret_taken_back_can_be_given_back() {
        let mut c = contents(true);
        let change = Change::TakeBack {
            id: "a".into(),
            label: LABEL.into(),
        };
        c.apply(&change, 1_001).unwrap();
        let m = machine(Some(Lock::Unlocked), true);
        let card = keys(Some(&open(c)), &m, None, None).unwrap();
        assert_eq!(card.rows.len(), 1);
        assert!(card.rows[0].taken_back);
        assert_eq!(card.rows[0].id.as_deref(), Some("a"));
    }
}
