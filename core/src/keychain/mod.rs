//! The keychain: secrets a person saves once, for their agents on every
//! computer and in every cloud environment. The account's server keeps it
//! sealed (`cloud/src/keychain.ts`, ADR 0014); this side has the keys.
//!
//! A device is in one of three places ([`State`]): there is no keychain, there
//! is one it cannot open yet, or it is open. It gets in when an approved
//! device seals the key to it, after a person compared numbers on both, or
//! with the recovery code.
//!
//! The server is not trusted with more than keeping it. A device remembers
//! ([`Pin`]) which keychain it opened, how far it had come and who was
//! approved. It then refuses an older one, another one, and a new key from a
//! device it did not know.
//!
//! Every call blocks, so callers run them off any UI thread.

mod contents;
mod crypto;
mod home;

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

pub use contents::{Approved, Change, Cloud, Contents, Draft, Entry, MAX_NAME, Refused};
pub use crypto::{RecoveryCode, new_id};
pub use home::{Computer, Mine};

use crate::cloud;
use crate::secret::Secret;
use crate::t;
use crypto::{Device, DeviceKeys, Envelope, Key, Of, Public, Unopened};

/// The keychain as the server answers it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub account_id: u64,
    pub keychain: Option<Sealed>,
    pub devices: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sealed {
    pub revision: u64,
    pub generation: u64,
    pub sealed: String,
    pub recovery: String,
}

/// A device as the server lists it. One without an envelope waits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub sig_pub: String,
    pub enc_pub: String,
    pub name: String,
    pub envelope: Option<String>,
}

/// One save, as the server takes it.
#[derive(Clone, Debug, Serialize)]
pub struct Save {
    /// One more than the revision it was made on.
    pub revision: u64,
    pub generation: u64,
    pub sealed: String,
    /// Only with a new generation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
    pub envelopes: BTreeMap<String, String>,
}

/// The account's server: the real one, or a fake in the tests.
pub trait Service {
    fn read(&self) -> Result<Answer, cloud::Error>;
    /// False when another save came first.
    fn save(&self, save: &Save) -> Result<bool, cloud::Error>;
    fn delete(&self) -> Result<(), cloud::Error>;
    fn join(&self, sig_pub: &str, enc_pub: &str, name: &str) -> Result<(), cloud::Error>;
    fn withdraw(&self, id: &str) -> Result<(), cloud::Error>;
}

/// Where a device keeps its own part: the keyring, or a fake in the tests.
pub trait Home {
    fn load(&self) -> Result<Option<Local>, String>;
    fn keep(&self, local: &Local) -> Result<(), String>;
    fn forget(&self);
    /// The last answer, still sealed, for when the server cannot be reached.
    fn cached(&self) -> Option<Answer>;
    fn cache(&self, answer: &Answer);
}

/// What a device keeps in its keyring.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Local {
    device: DeviceKeys,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pin: Option<Pin>,
    /// The approved devices whose numbers a person said match, while this one
    /// waits. Only an envelope from one of them is opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    matched: Option<Vec<String>>,
}

/// The keychain this device last opened.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pin {
    keychain: String,
    generation: u64,
    revision: u64,
    key: Secret,
    devices: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum State {
    /// The account has none. `deleted` when this device had opened one.
    None {
        deleted: bool,
    },
    Outside(Outside),
    Open(Open),
}

/// There is a keychain, and this device cannot open it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outside {
    /// It has not asked to join.
    New,
    /// It asked. The numbers are for a person to compare with those on an
    /// approved device.
    Waiting {
        numbers: [String; 6],
        /// The person said that they match.
        matched: bool,
    },
    /// Another device removed this one.
    Removed,
    /// The keychain was deleted and made again.
    Replaced,
    /// It has a new key from a device this one does not know.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Open {
    pub contents: Contents,
    /// This device's id.
    pub me: String,
    pub waiting: Vec<Asking>,
    /// The server could not be reached, so this is the last copy, to read only.
    pub offline: bool,
}

/// A device that asks to join, as an approved one shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asking {
    pub id: String,
    pub name: String,
    pub numbers: [String; 6],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Refused(Refused),
    Cloud(cloud::Error),
    /// The keyring could not say.
    Keyring(String),
    /// This device cannot open the keychain.
    NotOpen,
    /// There already is one.
    Exists,
    /// The server gave an older one than this device has seen.
    Older,
    /// It does not open with the key this device has.
    Unreadable,
    WrongCode,
    /// Other devices kept saving at the same time.
    Busy,
    /// The device no longer asks to join.
    NotAsking,
    /// A device cannot remove itself: it would make the new key.
    Itself,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Problem::Refused(r) => return r.fmt(f),
            Problem::Cloud(e) => return e.fmt(f),
            Problem::Keyring(e) => t!("keychain-keyring", error = e),
            Problem::NotOpen => t!("keychain-not-open"),
            Problem::Exists => t!("keychain-exists"),
            Problem::Older => t!("keychain-older"),
            Problem::Unreadable => t!("keychain-unreadable"),
            Problem::WrongCode => t!("keychain-wrong-code"),
            Problem::Busy => t!("keychain-busy"),
            Problem::NotAsking => t!("keychain-not-asking"),
            Problem::Itself => t!("keychain-itself"),
        })
    }
}

impl From<Refused> for Problem {
    fn from(r: Refused) -> Self {
        Problem::Refused(r)
    }
}

impl From<cloud::Error> for Problem {
    fn from(e: cloud::Error) -> Self {
        Problem::Cloud(e)
    }
}

impl From<Unopened> for Problem {
    fn from(_: Unopened) -> Self {
        Problem::Unreadable
    }
}

/// How often a change is made again when other devices save in between.
const TRIES: usize = 5;

/// One reads and writes this device's part at a time.
static ONE: Mutex<()> = Mutex::new(());

pub struct Keychain<S, H> {
    account: u64,
    service: S,
    home: H,
}

/// An opened keychain, with what is needed to save it again.
struct Opened {
    contents: Contents,
    device: Device,
    pin: Pin,
    key: Key,
}

enum Look {
    None { deleted: bool },
    Outside(Outside),
    Open(Box<Opened>),
}

impl<S: Service, H: Home> Keychain<S, H> {
    pub fn new(account: u64, service: S, home: H) -> Self {
        Keychain {
            account,
            service,
            home,
        }
    }

    /// Where this device stands, from the server or else from the last copy.
    pub fn state(&self) -> Result<State, Problem> {
        let _one = lock();
        let (answer, offline) = match self.fetch() {
            Ok(answer) => (answer, false),
            Err(e @ cloud::Error::Unreachable(_)) => match self.home.cached() {
                Some(kept) if kept.account_id == self.account => (kept, true),
                _ => return Err(e.into()),
            },
            Err(e) => return Err(e.into()),
        };
        Ok(match self.look(&answer)? {
            Look::None { deleted } => State::None { deleted },
            Look::Outside(outside) => State::Outside(outside),
            Look::Open(opened) => {
                let approved = ids(&opened.contents);
                State::Open(Open {
                    me: opened.device.id().to_string(),
                    waiting: answer
                        .devices
                        .iter()
                        .filter(|d| d.envelope.is_none())
                        .map(|d| Asking {
                            id: d.id.clone(),
                            name: d.name.clone(),
                            numbers: crypto::compare_numbers(&d.id, &approved),
                        })
                        .collect(),
                    contents: opened.contents,
                    offline,
                })
            }
        })
    }

    /// Makes the account's keychain, with this device as the first. The code
    /// is shown once.
    pub fn make(&self, name: &str) -> Result<RecoveryCode, Problem> {
        let _one = lock();
        if self.fetch()?.keychain.is_some() {
            return Err(Problem::Exists);
        }
        let device = self.join_as(Device::generate(), name)?;
        let opened = Opened {
            contents: Contents::first(Approved::new(device.id(), name, now())),
            key: crypto::new_key(),
            pin: Pin {
                keychain: new_id(),
                generation: 0,
                revision: 0,
                key: Secret::default(),
                devices: Vec::new(),
            },
            device,
        };
        self.renew(opened, &self.fetch()?)?.ok_or(Problem::Exists)
    }

    /// Asks the approved devices to let this one in.
    pub fn ask_to_join(&self, name: &str) -> Result<(), Problem> {
        let _one = lock();
        let device = match self.home.load().map_err(Problem::Keyring)? {
            // One that was in before starts afresh: its old keys are listed
            // as approved or as removed.
            Some(Local {
                device, pin: None, ..
            }) => Device::from_keys(&device)?,
            _ => Device::generate(),
        };
        self.join_as(device, name).map(|_| ())
    }

    fn join_as(&self, device: Device, name: &str) -> Result<Device, Problem> {
        let local = Local {
            device: device.keys(),
            pin: None,
            matched: None,
        };
        // Kept first: a device the server knows and nobody has the keys of
        // would wait for ever.
        self.home.keep(&local).map_err(Problem::Keyring)?;
        let public = device.public();
        self.service.join(&public.sig_pub, &public.enc_pub, name)?;
        Ok(device)
    }

    /// The person says that `numbers`, which this device showed, are on the
    /// approved device too.
    pub fn numbers_match(&self, numbers: &[String; 6]) -> Result<(), Problem> {
        let _one = lock();
        let answer = self.fetch()?;
        let mut local = self.local()?.ok_or(Problem::NotOpen)?;
        let me = Device::from_keys(&local.device)?;
        let approved = listed(&answer, me.id());
        // The list changed since they were shown.
        if crypto::compare_numbers(me.id(), &approved) != *numbers {
            return Err(Problem::Busy);
        }
        local.matched = Some(approved);
        self.home.keep(&local).map_err(Problem::Keyring)
    }

    /// Lets this device in with the recovery code.
    pub fn recover(&self, code: &RecoveryCode, name: &str) -> Result<(), Problem> {
        let _one = lock();
        let kept = self.fetch()?.keychain.ok_or(Problem::NotOpen)?;
        // Before the server hears of a new device.
        code.open(self.account, kept.generation, &kept.recovery)
            .map_err(|_| Problem::WrongCode)?;
        let device = self.join_as(Device::generate(), name)?;
        for _ in 0..TRIES {
            let answer = self.fetch()?;
            let kept = answer.keychain.as_ref().ok_or(Problem::NotOpen)?;
            let (keychain, key) = code
                .open(self.account, kept.generation, &kept.recovery)
                .map_err(|_| Problem::WrongCode)?;
            let mut opened =
                self.unseal(kept, keychain, key, Device::from_keys(&device.keys())?)?;
            let me = Approved::new(device.id(), name, now());
            opened.contents.devices.push(me);
            if self.put(opened, &[device.public().clone()])? {
                return Ok(());
            }
        }
        Err(Problem::Busy)
    }

    /// Makes `change` on the newest keychain. True when it wrote over a change
    /// another device made to the same secret.
    pub fn change(&self, change: &Change) -> Result<bool, Problem> {
        let _one = lock();
        for _ in 0..TRIES {
            let (mut opened, _) = self.open()?;
            let clash = opened.contents.apply(change, now())?;
            if self.put(opened, &[])? {
                return Ok(clash);
            }
        }
        Err(Problem::Busy)
    }

    /// Lets in the device `id`, whose numbers a person compared. The id stands
    /// for its keys, so the server cannot put others in their place.
    pub fn approve(&self, id: &str) -> Result<(), Problem> {
        let _one = lock();
        for _ in 0..TRIES {
            let (mut opened, answer) = self.open()?;
            let row = answer
                .devices
                .iter()
                .find(|d| d.id == id && d.envelope.is_none())
                .ok_or(Problem::NotAsking)?;
            let device = Public::checked(&row.id, &row.sig_pub, &row.enc_pub)?;
            let approved = Approved::new(id, &row.name, now());
            opened.contents.devices.retain(|d| d.id != id);
            opened.contents.devices.push(approved);
            if self.put(opened, &[device])? {
                return Ok(());
            }
        }
        Err(Problem::Busy)
    }

    pub fn decline(&self, id: &str) -> Result<(), Problem> {
        Ok(self.service.withdraw(id)?)
    }

    /// Removes an approved device by sealing everything again under a new key
    /// it does not get. The old recovery code goes with the old key, so a
    /// device that is lost cannot help anyone fool a later recovery.
    pub fn remove_device(&self, id: &str) -> Result<RecoveryCode, Problem> {
        self.renewed(Some(id))
    }

    /// Makes a new recovery code; the old one stops working.
    pub fn new_recovery_code(&self) -> Result<RecoveryCode, Problem> {
        self.renewed(None)
    }

    fn renewed(&self, without: Option<&str>) -> Result<RecoveryCode, Problem> {
        let _one = lock();
        for _ in 0..TRIES {
            let (mut opened, answer) = self.open()?;
            if without == Some(opened.device.id()) {
                return Err(Problem::Itself);
            }
            opened
                .contents
                .devices
                .retain(|d| Some(d.id.as_str()) != without);
            opened.key = crypto::new_key();
            if let Some(code) = self.renew(opened, &answer)? {
                return Ok(code);
            }
        }
        Err(Problem::Busy)
    }

    /// Deletes the keychain for every device.
    pub fn delete(&self) -> Result<(), Problem> {
        let _one = lock();
        self.service.delete()?;
        self.home.forget();
        Ok(())
    }

    fn fetch(&self) -> Result<Answer, cloud::Error> {
        let answer = self.service.read()?;
        if answer.account_id != self.account {
            return Err(cloud::Error::SignedOut);
        }
        Ok(answer)
    }

    fn local(&self) -> Result<Option<Local>, Problem> {
        self.home.load().map_err(Problem::Keyring)
    }

    fn open(&self) -> Result<(Opened, Answer), Problem> {
        let answer = self.fetch()?;
        match self.look(&answer)? {
            Look::Open(opened) => Ok((*opened, answer)),
            _ => Err(Problem::NotOpen),
        }
    }

    /// Opens the answer if this device can, and remembers how far it came.
    fn look(&self, answer: &Answer) -> Result<Look, Problem> {
        let local = self.local()?;
        let pin = local.as_ref().and_then(|l| l.pin.as_ref());
        let Some(kept) = &answer.keychain else {
            return Ok(Look::None {
                deleted: pin.is_some(),
            });
        };
        let Some(local) = &local else {
            return Ok(Look::Outside(Outside::New));
        };
        let device = Device::from_keys(&local.device)?;
        let row = answer.devices.iter().find(|d| d.id == device.id());
        let envelope = row
            .and_then(|r| r.envelope.as_deref())
            .map(Envelope::read)
            .transpose()?;
        let outside = |why| Ok(Look::Outside(why));
        let (keychain, key) = match (pin, envelope) {
            (Some(_), None) => return outside(Outside::Removed),
            (Some(pin), Some(e)) if e.keychain != pin.keychain => {
                return outside(Outside::Replaced);
            }
            (Some(pin), Some(e)) => {
                if kept.generation < pin.generation || kept.revision < pin.revision {
                    return Err(Problem::Older);
                }
                let key = if kept.generation == pin.generation {
                    pin.key()?
                } else if pin.devices.contains(&e.from) {
                    self.open_envelope(&e, kept, answer, &device)?
                } else {
                    return outside(Outside::Unknown);
                };
                (e.keychain, key)
            }
            (None, _) if row.is_none() => return outside(Outside::New),
            (None, e) => {
                let matched = local.matched.as_deref();
                // This device's own envelope is one it sealed just before it
                // stopped, when it made or recovered the keychain.
                let known = |e: &Envelope| {
                    e.from == device.id() || matched.is_some_and(|m| m.contains(&e.from))
                };
                match e {
                    Some(e) if known(&e) => {
                        let key = self.open_envelope(&e, kept, answer, &device)?;
                        (e.keychain, key)
                    }
                    e => {
                        let approved = listed(answer, device.id());
                        return outside(Outside::Waiting {
                            numbers: crypto::compare_numbers(device.id(), &approved),
                            // One from a device that was not compared asks again.
                            matched: e.is_none() && matched == Some(&approved[..]),
                        });
                    }
                }
            }
        };
        let opened = self.unseal(kept, keychain, key, device)?;
        if pin != Some(&opened.pin) {
            self.remember(&opened)?;
        }
        self.home.cache(answer);
        Ok(Look::Open(Box::new(opened)))
    }

    fn open_envelope(
        &self,
        e: &Envelope,
        kept: &Sealed,
        answer: &Answer,
        me: &Device,
    ) -> Result<Key, Problem> {
        let from = answer
            .devices
            .iter()
            .find(|d| d.id == e.from)
            .ok_or(Problem::Unreadable)?;
        let from = Public::checked(&from.id, &from.sig_pub, &from.enc_pub)?;
        Ok(e.open(self.account, kept.generation, me, &from)?)
    }

    fn unseal(
        &self,
        kept: &Sealed,
        keychain: String,
        key: Key,
        device: Device,
    ) -> Result<Opened, Problem> {
        let of = Of {
            account: self.account,
            keychain: &keychain,
            generation: kept.generation,
        };
        let plain = crypto::open(of, kept.revision, &key, &kept.sealed)?;
        let contents = Contents::parse(&plain).ok_or(Problem::Unreadable)?;
        Ok(Opened {
            pin: Pin {
                generation: kept.generation,
                revision: kept.revision,
                key: crypto::b64(&key[..]).into(),
                devices: ids(&contents),
                keychain,
            },
            contents,
            device,
            key,
        })
    }

    fn remember(&self, opened: &Opened) -> Result<(), Problem> {
        self.home
            .keep(&Local {
                device: opened.device.keys(),
                pin: Some(opened.pin.clone()),
                matched: None,
            })
            .map_err(Problem::Keyring)
    }

    /// Saves under the same key, with an envelope for each device let in.
    fn put(&self, opened: Opened, let_in: &[Public]) -> Result<bool, Problem> {
        self.send(opened, let_in, None)
    }

    /// Saves as a new generation under `opened.key`, for the devices listed in
    /// it. None when another save came first.
    fn renew(&self, mut opened: Opened, answer: &Answer) -> Result<Option<RecoveryCode>, Problem> {
        // Only a device whose keys the server gives right can get the key. One
        // it left out has to join again.
        let stay: Vec<Public> = answer
            .devices
            .iter()
            .filter(|d| opened.contents.devices.iter().any(|a| a.id == d.id))
            .filter_map(|d| Public::checked(&d.id, &d.sig_pub, &d.enc_pub).ok())
            .collect();
        opened
            .contents
            .devices
            .retain(|a| stay.iter().any(|s| s.id == a.id));
        opened.pin.generation += 1;
        opened.contents.code_made = now();
        let code = RecoveryCode::generate();
        let saved = self.send(opened, &stay, Some(&code))?;
        Ok(saved.then_some(code))
    }

    fn send(
        &self,
        mut opened: Opened,
        envelopes: &[Public],
        code: Option<&RecoveryCode>,
    ) -> Result<bool, Problem> {
        opened.pin.revision += 1;
        opened.pin.key = crypto::b64(&opened.key[..]).into();
        opened.pin.devices = ids(&opened.contents);
        let of = Of {
            account: self.account,
            keychain: &opened.pin.keychain,
            generation: opened.pin.generation,
        };
        let plain =
            zeroize::Zeroizing::new(serde_json::to_vec(&opened.contents).expect("plain JSON"));
        if plain.len() > contents::MAX_BYTES {
            return Err(Refused::Full.into());
        }
        let save = Save {
            revision: opened.pin.revision,
            generation: opened.pin.generation,
            sealed: crypto::seal(of, opened.pin.revision, &opened.key, &plain),
            recovery: code.map(|c| c.seal(of, &opened.key)).transpose()?,
            envelopes: envelopes
                .iter()
                .map(|to| {
                    let sealed = crypto::seal_envelope(of, &opened.key, to, &opened.device)?;
                    Ok((to.id.clone(), sealed))
                })
                .collect::<Result<_, Unopened>>()?,
        };
        if !self.service.save(&save)? {
            return Ok(false);
        }
        self.remember(&opened)?;
        Ok(true)
    }
}

impl Pin {
    fn key(&self) -> Result<Key, Problem> {
        Ok(crypto::key_from(self.key.expose())?)
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    crate::model::unix_now()
}

fn ids(contents: &Contents) -> Vec<String> {
    contents.devices.iter().map(|d| d.id.clone()).collect()
}

/// The devices the server says are approved, without this one: once it is in
/// the list, its numbers stay those the person compares.
fn listed(answer: &Answer, me: &str) -> Vec<String> {
    let mut out: Vec<String> = answer
        .devices
        .iter()
        .filter(|d| d.envelope.is_some() && d.id != me)
        .map(|d| d.id.clone())
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::contents::tests::draft;
    use super::*;

    const ACCOUNT: u64 = 42;

    /// The Worker's side, as `cloud/src/keychain.ts` does it.
    #[derive(Default)]
    struct Server {
        kept: Option<Sealed>,
        devices: Vec<Row>,
        down: bool,
        /// Runs before the next save: another device that is faster.
        first: Option<Box<dyn FnOnce()>>,
    }

    #[derive(Clone, Default)]
    struct Line(Rc<RefCell<Server>>);

    impl Service for Line {
        fn read(&self) -> Result<Answer, cloud::Error> {
            let s = self.0.borrow();
            if s.down {
                return Err(cloud::Error::Unreachable("down".into()));
            }
            Ok(Answer {
                account_id: ACCOUNT,
                keychain: s.kept.clone(),
                devices: s.devices.clone(),
            })
        }

        fn save(&self, save: &Save) -> Result<bool, cloud::Error> {
            let first = self.0.borrow_mut().first.take();
            if let Some(first) = first {
                first();
            }
            let s = &mut *self.0.borrow_mut();
            let (revision, generation) = match &s.kept {
                Some(k) => (k.revision, k.generation),
                None => (0, 0),
            };
            let renewed = save.generation == generation + 1;
            assert_eq!(renewed, save.recovery.is_some());
            if save.revision != revision + 1 || !(renewed || save.generation == generation) {
                return Ok(false);
            }
            let had = s.kept.take().map(|k| k.recovery);
            s.kept = Some(Sealed {
                revision: save.revision,
                generation: save.generation,
                sealed: save.sealed.clone(),
                recovery: save.recovery.clone().or(had).unwrap(),
            });
            if renewed {
                s.devices
                    .retain(|d| d.envelope.is_none() || save.envelopes.contains_key(&d.id));
            }
            for d in &mut s.devices {
                if (renewed || d.envelope.is_none())
                    && let Some(e) = save.envelopes.get(&d.id)
                {
                    d.envelope = Some(e.clone());
                }
            }
            Ok(true)
        }

        fn delete(&self) -> Result<(), cloud::Error> {
            *self.0.borrow_mut() = Server::default();
            Ok(())
        }

        fn join(&self, sig_pub: &str, enc_pub: &str, name: &str) -> Result<(), cloud::Error> {
            use base64::Engine as _;
            use sha2::Digest as _;
            let raw = |t: &str| {
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(t)
                    .unwrap()
            };
            let digest = sha2::Sha256::digest([raw(sig_pub), raw(enc_pub)].concat());
            let id = crypto::hex(&digest[..16]);
            let s = &mut *self.0.borrow_mut();
            if !s.devices.iter().any(|d| d.id == id) {
                s.devices.push(Row {
                    id,
                    sig_pub: sig_pub.into(),
                    enc_pub: enc_pub.into(),
                    name: name.into(),
                    envelope: None,
                });
            }
            Ok(())
        }

        fn withdraw(&self, id: &str) -> Result<(), cloud::Error> {
            let gone = |d: &Row| d.id == id && d.envelope.is_none();
            self.0.borrow_mut().devices.retain(|d| !gone(d));
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct Drawer(Rc<RefCell<(Option<Local>, Option<Answer>)>>);

    impl Home for Drawer {
        fn load(&self) -> Result<Option<Local>, String> {
            // Through JSON, as the keyring keeps it.
            let text = serde_json::to_string(&self.0.borrow().0).unwrap();
            Ok(serde_json::from_str(&text).unwrap())
        }
        fn keep(&self, local: &Local) -> Result<(), String> {
            self.0.borrow_mut().0 = Some(local.clone());
            Ok(())
        }
        fn forget(&self) {
            *self.0.borrow_mut() = Default::default();
        }
        fn cached(&self) -> Option<Answer> {
            self.0.borrow().1.clone()
        }
        fn cache(&self, answer: &Answer) {
            self.0.borrow_mut().1 = Some(answer.clone());
        }
    }

    type Test = Keychain<Line, Drawer>;

    fn device(line: &Line) -> Test {
        Keychain::new(ACCOUNT, line.clone(), Drawer::default())
    }

    fn open(k: &Test) -> Open {
        match k.state().unwrap() {
            State::Open(open) => open,
            other => panic!("not open: {other:?}"),
        }
    }

    fn outside(k: &Test) -> Outside {
        match k.state().unwrap() {
            State::Outside(why) => why,
            other => panic!("not outside: {other:?}"),
        }
    }

    fn numbers(k: &Test) -> [String; 6] {
        match outside(k) {
            Outside::Waiting { numbers, .. } => numbers,
            other => panic!("not waiting: {other:?}"),
        }
    }

    fn add(k: &Test, id: &str) {
        k.change(&Change::Save(draft(id, &id.to_uppercase())))
            .unwrap();
    }

    fn names(k: &Test) -> Vec<String> {
        open(k).contents.secrets.into_iter().map(|s| s.id).collect()
    }

    /// Lets `new` in through `old`, with a person who compares the numbers.
    fn let_in(old: &Test, new: &Test, name: &str) {
        new.ask_to_join(name).unwrap();
        let shown = numbers(new);
        let asking = open(old).waiting.pop().unwrap();
        assert_eq!((asking.name.as_str(), &asking.numbers), (name, &shown));
        new.numbers_match(&shown).unwrap();
        old.approve(&asking.id).unwrap();
        open(new);
    }

    #[test]
    fn a_second_device_reads_what_the_first_saved() {
        let line = Line::default();
        let (mac, phone) = (device(&line), device(&line));
        assert!(matches!(mac.state(), Ok(State::None { deleted: false })));
        mac.make("Mac").unwrap();
        assert_eq!(mac.make("Mac").unwrap_err(), Problem::Exists);
        add(&mac, "a");
        assert_eq!(outside(&phone), Outside::New);
        assert_eq!(
            phone.change(&Change::Delete("a".into())),
            Err(Problem::NotOpen)
        );
        let_in(&mac, &phone, "Phone");
        assert_eq!(names(&phone), ["a"]);
        add(&phone, "b");
        assert_eq!(names(&mac), ["a", "b"]);
        assert_eq!(open(&mac).contents.devices.len(), 2);
        assert!(open(&mac).waiting.is_empty());
        // The server saw nothing of it.
        let seen = serde_json::to_string(&line.read().unwrap()).unwrap();
        assert!(!seen.contains("value-a") && !seen.contains("example.com"));
    }

    #[test]
    fn an_approval_waits_for_the_person_on_the_new_device() {
        let line = Line::default();
        let (mac, phone) = (device(&line), device(&line));
        mac.make("Mac").unwrap();
        phone.ask_to_join("Phone").unwrap();
        let shown = numbers(&phone);
        mac.approve(&open(&mac).waiting[0].id).unwrap();
        assert_eq!(
            outside(&phone),
            Outside::Waiting {
                numbers: shown.clone(),
                matched: false
            }
        );
        phone.numbers_match(&shown).unwrap();
        open(&phone);
    }

    #[test]
    fn numbers_differ_when_the_server_lies_about_who_is_approved() {
        let line = Line::default();
        let (mac, phone) = (device(&line), device(&line));
        mac.make("Mac").unwrap();
        phone.ask_to_join("Phone").unwrap();
        let honest = numbers(&phone);
        // A keychain of the server's own, under the same account.
        let fake = Line::default();
        let thief = device(&fake);
        thief.make("Mac").unwrap();
        thief.service.0.borrow_mut().devices.push(Row {
            envelope: None,
            ..line.0.borrow().devices[1].clone()
        });
        thief.approve(&open(&thief).waiting[0].id).unwrap();
        let theirs = fake.0.take();
        let ours = line.0.replace(theirs);
        assert_ne!(numbers(&phone), honest);
        assert_eq!(phone.numbers_match(&honest), Err(Problem::Busy));
        // Compared against the real one, the fake's envelope stays shut.
        let lie = line.0.replace(ours);
        phone.numbers_match(&honest).unwrap();
        *line.0.borrow_mut() = lie;
        assert!(matches!(outside(&phone), Outside::Waiting { .. }));
    }

    #[test]
    fn a_device_with_swapped_keys_is_not_approved() {
        let line = Line::default();
        let (mac, phone) = (device(&line), device(&line));
        mac.make("Mac").unwrap();
        phone.ask_to_join("Phone").unwrap();
        let id = open(&mac).waiting[0].id.clone();
        let thief = Device::generate();
        line.0.borrow_mut().devices[1].enc_pub = thief.public().enc_pub.clone();
        assert_eq!(mac.approve(&id), Err(Problem::Unreadable));
        mac.decline(&id).unwrap();
        assert_eq!(mac.approve(&id), Err(Problem::NotAsking));
    }

    #[test]
    fn a_change_is_made_again_on_top_of_a_faster_one() {
        let line = Line::default();
        let (mac, phone) = (device(&line), device(&line));
        mac.make("Mac").unwrap();
        let_in(&mac, &phone, "Phone");
        let faster = Rc::new(phone);
        let saves = faster.clone();
        // `change` holds the lock, which the other device would not share.
        let quick = move || {
            let (mut opened, _) = saves.open().unwrap();
            opened
                .contents
                .apply(&Change::Save(draft("theirs", "THEIRS")), 1)
                .unwrap();
            assert!(saves.put(opened, &[]).unwrap());
        };
        line.0.borrow_mut().first = Some(Box::new(quick));
        add(&mac, "mine");
        assert_eq!(names(&mac), ["theirs", "mine"]);
        assert_eq!(names(&faster), ["theirs", "mine"]);
    }

    #[test]
    fn a_removed_device_is_out_and_its_code_too() {
        let line = Line::default();
        let (mac, lost, new) = (device(&line), device(&line), device(&line));
        let old_code = mac.make("Mac").unwrap();
        let_in(&mac, &lost, "Lost");
        let lost_id = open(&lost).me;
        assert_eq!(lost.remove_device(&lost_id), Err(Problem::Itself));
        let code = mac.remove_device(&lost_id).unwrap();
        add(&mac, "after");
        assert_eq!(outside(&lost), Outside::Removed);
        // Even with the new sealed copy, its key opens nothing.
        let kept = line.0.borrow().kept.clone().unwrap();
        let pin = lost.local().unwrap().unwrap().pin.unwrap();
        let of = Of {
            account: ACCOUNT,
            keychain: &pin.keychain,
            generation: kept.generation,
        };
        assert!(crypto::open(of, kept.revision, &pin.key().unwrap(), &kept.sealed).is_err());
        assert_eq!(new.recover(&old_code, "New"), Err(Problem::WrongCode));
        assert_eq!(line.0.borrow().devices.len(), 1, "no request was left");
        new.recover(&code, "New").unwrap();
        assert_eq!(names(&new), ["after"]);
        assert_eq!(names(&mac), ["after"]);
        // It may ask again, as a new device.
        lost.ask_to_join("Lost").unwrap();
        assert_ne!(open(&mac).waiting[0].id, lost_id);
    }

    #[test]
    fn a_new_code_replaces_the_old() {
        let line = Line::default();
        let (mac, new) = (device(&line), device(&line));
        let old = mac.make("Mac").unwrap();
        let code = mac.new_recovery_code().unwrap();
        assert_eq!(new.recover(&old, "New"), Err(Problem::WrongCode));
        new.recover(&code, "New").unwrap();
    }

    #[test]
    fn an_older_or_another_keychain_is_refused() {
        let line = Line::default();
        let mac = device(&line);
        mac.make("Mac").unwrap();
        let before = line.0.borrow().kept.clone();
        add(&mac, "a");
        let devices = line.0.borrow().devices.clone();
        let after = line.0.replace(Server {
            kept: before,
            devices,
            ..Server::default()
        });
        assert_eq!(mac.state().unwrap_err(), Problem::Older);
        *line.0.borrow_mut() = after;
        open(&mac);

        // The server deletes it and has a device of its own make another, for
        // the same keys.
        line.delete().unwrap();
        assert!(matches!(mac.state(), Ok(State::None { deleted: true })));
        let thief = device(&line);
        thief.make("Mac").unwrap();
        let me = Device::from_keys(&mac.local().unwrap().unwrap().device).unwrap();
        let me = me.public();
        line.join(&me.sig_pub, &me.enc_pub, "Mac").unwrap();
        thief.approve(&me.id).unwrap();
        assert_eq!(outside(&mac), Outside::Replaced);
        assert_eq!(
            mac.change(&Change::Delete("a".into())),
            Err(Problem::NotOpen)
        );
    }

    #[test]
    fn a_new_key_comes_only_from_a_device_it_knew() {
        let line = Line::default();
        let (mac, away, new) = (device(&line), device(&line), device(&line));
        mac.make("Mac").unwrap();
        let_in(&mac, &away, "Away");
        // While one was away, another came and changed the key.
        let_in(&mac, &new, "New");
        new.new_recovery_code().unwrap();
        assert_eq!(outside(&away), Outside::Unknown);
        assert!(matches!(mac.state(), Ok(State::Open(_))));
        let_in(&mac, &away, "Away");
    }

    #[test]
    fn it_opens_the_last_copy_without_a_connection() {
        let line = Line::default();
        let mac = device(&line);
        mac.make("Mac").unwrap();
        add(&mac, "a");
        assert!(!open(&mac).offline);
        line.0.borrow_mut().down = true;
        let last = open(&mac);
        assert!(last.offline);
        assert_eq!(last.contents.secrets.len(), 1);
        assert!(matches!(
            mac.change(&Change::Delete("a".into())),
            Err(Problem::Cloud(cloud::Error::Unreachable(_)))
        ));
        assert!(matches!(device(&line).state(), Err(Problem::Cloud(_))));
    }

    #[test]
    fn a_device_that_stopped_while_making_one_still_opens_it() {
        let line = Line::default();
        let mac = device(&line);
        mac.make("Mac").unwrap();
        mac.home.0.borrow_mut().0.as_mut().unwrap().pin = None;
        open(&mac);
        assert!(mac.local().unwrap().unwrap().pin.is_some());
    }

    #[test]
    fn deleting_it_forgets_the_device() {
        let line = Line::default();
        let mac = device(&line);
        mac.make("Mac").unwrap();
        mac.delete().unwrap();
        assert!(matches!(mac.state(), Ok(State::None { deleted: false })));
        mac.make("Mac").unwrap();
    }
}
