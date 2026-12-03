//! The membership log of a team, as "Membership log" in `cloud/PROTOCOL.md`
//! says it: who is in the team and with which role, as a chain of entries
//! that devices of owners and admins sign. A client replays it from the
//! team's start and trusts a member, a role or a first device only when the
//! log supports it, so a server cannot add one on its own.
//!
//! Devices stay outside the log. The log pins each member's first device,
//! and the member's later devices chain to it by endorsement, as before.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::api::{ApiError, DeviceRow, LogPage, Role};
use super::crypto::{self, Device};
use super::hub::trusted_devices_from;
use crate::l10n::Text;
use crate::t;

const PREFIX: &str = "arakun-teams/v1/log";
/// The most entries a log holds, as `MAX_LOG` in the Worker.
const MAX_LOG: u64 = 10_000;
/// How often a change is signed and sent before a `409` is shown: once,
/// then again each time another change came in between.
const ATTEMPTS: usize = 3;

/// What an entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Create,
    Add,
    Remove,
    Leave,
    Role,
}

impl Kind {
    fn word(self) -> &'static str {
        match self {
            Kind::Create => "create",
            Kind::Add => "add",
            Kind::Remove => "remove",
            Kind::Leave => "leave",
            Kind::Role => "role",
        }
    }
}

/// One entry, as it goes over the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub v: u8,
    pub team_id: String,
    /// 0 for the team's `create`, then one more for each entry.
    pub seq: u64,
    /// The previous entry's hash; empty for the first.
    pub prev: String,
    /// When the signer made it, by its own clock. Only for display.
    pub at: u64,
    /// The signer's `github_id`.
    pub by: u64,
    /// The signing device.
    pub device: String,
    pub kind: Kind,
    /// Who the entry is about: the signer for `create` and `leave`.
    pub subject: u64,
    /// The new role: `owner` for `create`, `member` for `add`, any for `role`.
    #[serde(default)]
    pub role: Option<Role>,
    /// The subject's first device, for `create` and `add`.
    #[serde(default)]
    pub first_device: Option<String>,
    /// That device's `enc_pub`, which its ID does not cover: pinning it
    /// keeps a server from sealing team keys to a key of its own.
    #[serde(default)]
    pub first_enc_pub: Option<String>,
    pub sig: String,
}

impl Entry {
    /// What the device signs, and what the next entry's `prev` hashes.
    pub fn signed(&self) -> String {
        format!(
            "{PREFIX}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.team_id,
            self.seq,
            self.prev,
            self.at,
            self.by,
            self.device,
            self.kind.word(),
            self.subject,
            self.role.map_or("", role_word),
            self.first_device.as_deref().unwrap_or(""),
            self.first_enc_pub.as_deref().unwrap_or(""),
        )
    }

    /// base64url of SHA-256 over [`Entry::signed`]. The signature is left
    /// out: ECDSA lets anyone make a second valid signature of the same
    /// text, and that must not make a second log.
    pub fn hash(&self) -> String {
        crypto::b64(sha2::Sha256::digest(self.signed().as_bytes()))
    }
}

fn role_word(role: Role) -> &'static str {
    match role {
        Role::Owner => "owner",
        Role::Admin => "admin",
        Role::Member => "member",
    }
}

/// A member's first device as the log pins it: both keys, since the ID
/// derives from the `sig` key alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstDevice {
    pub device_id: String,
    pub enc_pub: String,
}

impl FirstDevice {
    pub fn of(row: &DeviceRow) -> FirstDevice {
        FirstDevice {
            device_id: row.device_id.clone(),
            enc_pub: row.enc_pub.clone(),
        }
    }
}

/// A change to sign, before it is an [`Entry`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// The signer starts the team, as its owner.
    Create { first_device: FirstDevice },
    /// An admin approves a request: `subject` becomes a member.
    Add {
        subject: u64,
        first_device: FirstDevice,
    },
    /// An admin removes another member.
    Remove { subject: u64 },
    /// The signer leaves.
    Leave,
    /// An owner gives a member a role, their own included.
    Role { subject: u64, role: Role },
}

impl Change {
    fn kind(&self) -> Kind {
        match self {
            Change::Create { .. } => Kind::Create,
            Change::Add { .. } => Kind::Add,
            Change::Remove { .. } => Kind::Remove,
            Change::Leave => Kind::Leave,
            Change::Role { .. } => Kind::Role,
        }
    }

    /// The change an entry makes, if its fields fit its kind.
    fn of(e: &Entry) -> Result<Change, LogError> {
        let bad = |what| LogError::Malformed(e.seq, what);
        let device = || {
            let device_id = e
                .first_device
                .clone()
                .filter(|d| crypto::is_device_id(d))
                .ok_or(bad("first_device"))?;
            let enc_pub = e
                .first_enc_pub
                .clone()
                .filter(|k| {
                    crypto::unb64(k).is_some_and(|p| {
                        p.len() == 65 && p256::PublicKey::from_sec1_bytes(&p).is_ok()
                    })
                })
                .ok_or(bad("first_enc_pub"))?;
            Ok(FirstDevice { device_id, enc_pub })
        };
        let none = |c: Change| {
            if e.first_device.is_some() || e.first_enc_pub.is_some() {
                Err(bad("first_device"))
            } else {
                Ok(c)
            }
        };
        match (e.kind, e.role) {
            (Kind::Create, Some(Role::Owner)) if e.subject == e.by => Ok(Change::Create {
                first_device: device()?,
            }),
            (Kind::Add, Some(Role::Member)) => Ok(Change::Add {
                subject: e.subject,
                first_device: device()?,
            }),
            (Kind::Remove, None) => none(Change::Remove { subject: e.subject }),
            (Kind::Leave, None) if e.subject == e.by => none(Change::Leave),
            (Kind::Role, Some(role)) => none(Change::Role {
                subject: e.subject,
                role,
            }),
            // l10n: the names of the entry's fields.
            _ => Err(bad("kind, role or subject")),
        }
    }
}

/// A member, as the log has them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub role: Role,
    /// The first device the `create` or `add` that let them in named.
    pub first_device: FirstDevice,
}

/// The newest entry a client has checked: it keeps this and refuses a log
/// that does not extend it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub seq: u64,
    pub hash: String,
}

/// The team as the log has it after its entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    team_id: String,
    members: BTreeMap<u64, Member>,
    /// Every first device the log pinned for each user, members who left
    /// included, so what they wrote is checked against it too.
    firsts: BTreeMap<u64, Vec<FirstDevice>>,
    head: Option<Head>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogError {
    /// The entry at this `seq` is not well formed, or is out of place.
    Malformed(u64, &'static str),
    /// Its `prev` is not the hash of the entry before it.
    Broken(u64),
    /// Its signature does not check out against a trusted device of the signer.
    BadSignature(u64),
    /// The signer may not make this change.
    NotAllowed(u64, Text),
    /// The log has fewer entries than the pinned head: the server rolled it back.
    Rollback { pinned: u64, got: Option<u64> },
    /// The entry at the pinned `seq` is another one: the server forked the log.
    Fork(u64),
}

impl std::fmt::Display for LogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogError::Malformed(seq, what) => {
                f.write_str(&t!("teams-log-malformed", seq = seq, field = *what))
            }
            LogError::Broken(seq) => f.write_str(&t!("teams-log-broken", seq = seq)),
            LogError::BadSignature(seq) => f.write_str(&t!("teams-log-bad-signature", seq = seq)),
            LogError::NotAllowed(seq, why) => f.write_str(&t!(
                "teams-log-not-allowed",
                seq = seq,
                reason = why.get().to_string()
            )),
            LogError::Rollback { pinned, got } => match got {
                Some(got) => f.write_str(&t!("teams-log-rollback-at", got = got, pinned = pinned)),
                None => f.write_str(&t!("teams-log-rollback", pinned = pinned)),
            },
            LogError::Fork(seq) => f.write_str(&t!("teams-log-fork", seq = seq)),
        }
    }
}

impl State {
    pub fn new(team_id: &str) -> State {
        State {
            team_id: team_id.into(),
            ..State::default()
        }
    }

    pub fn members(&self) -> &BTreeMap<u64, Member> {
        &self.members
    }

    pub fn member(&self, github_id: u64) -> Option<&Member> {
        self.members.get(&github_id)
    }

    /// The first devices the log ever pinned for `github_id`, one per time
    /// they were let in; none for someone it never had.
    pub fn first_devices(&self, github_id: u64) -> &[FirstDevice] {
        self.firsts.get(&github_id).map_or(&[], Vec::as_slice)
    }

    pub fn role(&self, github_id: u64) -> Option<Role> {
        self.member(github_id).map(|m| m.role)
    }

    pub fn head(&self) -> Option<&Head> {
        self.head.as_ref()
    }

    fn next_seq(&self) -> u64 {
        self.head.as_ref().map_or(0, |h| h.seq + 1)
    }

    fn owners(&self) -> usize {
        self.members
            .values()
            .filter(|m| m.role == Role::Owner)
            .count()
    }

    /// Whether `by` may make `change` now, and why not.
    fn allows(&self, seq: u64, by: u64, change: &Change) -> Result<(), LogError> {
        let no = |why| Err(LogError::NotAllowed(seq, why));
        let by_role = self.role(by);
        if !matches!(change, Change::Create { .. }) && self.members.is_empty() {
            return no(Text::Key("teams-log-why-no-create"));
        }
        match change {
            Change::Create { .. } if !self.members.is_empty() || seq != 0 => {
                no(Text::Key("teams-log-why-create-first"))
            }
            Change::Create { .. } => Ok(()),
            _ if by_role.is_none() => no(Text::Key("teams-log-why-signer-not-member")),
            Change::Add { subject, .. } => {
                if !by_role.is_some_and(Role::is_admin) {
                    no(Text::Key("teams-log-why-add-admin"))
                } else if self.members.contains_key(subject) {
                    no(Text::Key("teams-log-why-already-member"))
                } else {
                    Ok(())
                }
            }
            Change::Remove { subject } => match self.role(*subject) {
                None => no(Text::Key("teams-log-why-not-member")),
                _ if *subject == by => no(Text::Key("teams-log-why-leave-self")),
                _ if !by_role.is_some_and(Role::is_admin) => {
                    no(Text::Key("teams-log-why-remove-admin"))
                }
                Some(Role::Owner) if by_role != Some(Role::Owner) => {
                    no(Text::Key("teams-log-why-remove-owner"))
                }
                _ => Ok(()),
            },
            Change::Leave if by_role == Some(Role::Owner) && self.owners() == 1 => {
                no(Text::Key("teams-log-why-last-owner"))
            }
            Change::Leave => Ok(()),
            Change::Role { subject, role } => match self.role(*subject) {
                None => no(Text::Key("teams-log-why-not-member")),
                _ if by_role != Some(Role::Owner) => no(Text::Key("teams-log-why-role-owner")),
                Some(Role::Owner) if *role != Role::Owner && self.owners() == 1 => {
                    no(Text::Key("teams-log-why-no-owner"))
                }
                _ => Ok(()),
            },
        }
    }

    fn change(&mut self, by: u64, change: Change) {
        if let Change::Create { first_device } | Change::Add { first_device, .. } = &change {
            let who = match &change {
                Change::Add { subject, .. } => *subject,
                _ => by,
            };
            let firsts = self.firsts.entry(who).or_default();
            if !firsts.contains(first_device) {
                firsts.push(first_device.clone());
            }
        }
        match change {
            Change::Create { first_device } => {
                self.members.insert(
                    by,
                    Member {
                        role: Role::Owner,
                        first_device,
                    },
                );
            }
            Change::Add {
                subject,
                first_device,
            } => {
                self.members.insert(
                    subject,
                    Member {
                        role: Role::Member,
                        first_device,
                    },
                );
            }
            Change::Remove { subject } => {
                self.members.remove(&subject);
            }
            Change::Leave => {
                self.members.remove(&by);
            }
            Change::Role { subject, role } => {
                if let Some(m) = self.members.get_mut(&subject) {
                    m.role = role;
                }
            }
        }
    }

    /// The signer's first device: the one this entry names for a `create`,
    /// else the one the log pinned for them.
    fn root_of(&self, by: u64, change: &Change) -> Option<FirstDevice> {
        match change {
            Change::Create { first_device } => Some(first_device.clone()),
            _ => self.member(by).map(|m| m.first_device.clone()),
        }
    }

    /// Checks `entry` against the state and applies it. `devices` holds the
    /// signer's device rows; only the ones that chain to their first device
    /// count. On an error the state is unchanged.
    pub fn apply(
        &mut self,
        entry: &Entry,
        devices: &HashMap<u64, Vec<DeviceRow>>,
    ) -> Result<(), LogError> {
        let seq = entry.seq;
        if entry.v != crypto::V {
            return Err(LogError::Malformed(seq, "v"));
        }
        if entry.team_id != self.team_id {
            return Err(LogError::Malformed(seq, "team_id"));
        }
        if seq != self.next_seq() {
            return Err(LogError::Malformed(seq, "seq"));
        }
        let prev = self.head.as_ref().map_or("", |h| h.hash.as_str());
        if entry.prev != prev {
            return Err(LogError::Broken(seq));
        }
        let change = Change::of(entry)?;
        self.allows(seq, entry.by, &change)?;
        let root = self.root_of(entry.by, &change);
        let rows = devices.get(&entry.by).map_or(&[][..], Vec::as_slice);
        let key = root
            .map(|root| trusted_devices_from(entry.by, rows, &root.device_id, &root.enc_pub))
            .and_then(|t| t.into_iter().find(|d| d.device_id == entry.device))
            .and_then(|d| crypto::unb64(&d.sig_pub));
        if !key.is_some_and(|k| crypto::verify(&k, &entry.signed(), &entry.sig)) {
            return Err(LogError::BadSignature(seq));
        }
        self.change(entry.by, change);
        self.head = Some(Head {
            seq,
            hash: entry.hash(),
        });
        Ok(())
    }

    /// Signs `change` as the next entry, by `device` of user `by`, if the
    /// log allows it. The caller sends it; the state stays as it is until
    /// the server has taken it and [`State::apply`] runs on it.
    pub fn sign(
        &self,
        device: &Device,
        by: u64,
        at: u64,
        change: Change,
    ) -> Result<Entry, LogError> {
        let seq = self.next_seq();
        self.allows(seq, by, &change)?;
        let kind = change.kind();
        let (subject, role, first) = match change {
            Change::Create { first_device } => (by, Some(Role::Owner), Some(first_device)),
            Change::Add {
                subject,
                first_device,
            } => (subject, Some(Role::Member), Some(first_device)),
            Change::Remove { subject } => (subject, None, None),
            Change::Leave => (by, None, None),
            Change::Role { subject, role } => (subject, Some(role), None),
        };
        let (first_device, first_enc_pub) = match first {
            Some(f) => (Some(f.device_id), Some(f.enc_pub)),
            None => (None, None),
        };
        let mut entry = Entry {
            v: crypto::V,
            team_id: self.team_id.clone(),
            seq,
            prev: self
                .head
                .as_ref()
                .map(|h| h.hash.clone())
                .unwrap_or_default(),
            at,
            by,
            device: device.id().into(),
            kind,
            subject,
            role,
            first_device,
            first_enc_pub,
            sig: String::new(),
        };
        entry.sig = device.sign(&entry.signed());
        Ok(entry)
    }
}

/// Replays a team's whole log, oldest first. With `pinned`, the head a
/// client kept from an earlier read, the log must still hold that entry,
/// or it was rolled back or forked.
pub fn replay(
    team_id: &str,
    entries: &[Entry],
    devices: &HashMap<u64, Vec<DeviceRow>>,
    pinned: Option<&Head>,
) -> Result<State, LogError> {
    let mut state = State::new(team_id);
    for entry in entries {
        state.apply(entry, devices)?;
        if let Some(pin) = pinned
            && pin.seq == entry.seq
            && pin.hash != entry.hash()
        {
            return Err(LogError::Fork(pin.seq));
        }
    }
    if let Some(pin) = pinned {
        let got = state.head().map(|h| h.seq);
        if got.is_none_or(|got| got < pin.seq) {
            return Err(LogError::Rollback {
                pinned: pin.seq,
                got,
            });
        }
    }
    Ok(state)
}

/// A team's log as read for a change: replayed, with the device rows the
/// pages carried. An empty log is a team made before the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub state: State,
    pub devices: HashMap<u64, Vec<DeviceRow>>,
}

/// Each user's device rows, by `github_id`.
type Devices = HashMap<u64, Vec<DeviceRow>>;

/// The entries after `after` (from the start with `None`) and the device
/// rows their pages carried. `room` is how many entries may come: no honest
/// log holds more, so a client stops reading what a server keeps sending.
fn fetch(
    after: Option<u64>,
    room: u64,
    mut page: impl FnMut(Option<u64>) -> Result<LogPage, ApiError>,
) -> Result<(Vec<Entry>, Devices), ApiError> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut devices = HashMap::new();
    loop {
        let p = match page(entries.last().map(|e| e.seq).or(after)) {
            // A Worker from before the log has no such path: no team has one.
            Err(ApiError::Status(404, _)) if entries.is_empty() => break,
            p => p?,
        };
        for (id, rows) in p.devices {
            let id = id.parse::<u64>().map_err(|_| ApiError::Unreadable)?;
            devices.insert(id, rows);
        }
        let got = p.entries.len();
        if entries.len().saturating_add(got) as u64 > room {
            return Err(ApiError::Local(
                t!("teams-log-too-long", max = MAX_LOG).to_string(),
            ));
        }
        entries.extend(p.entries);
        // A page that says there is more but holds nothing would never end.
        if !p.more || got == 0 {
            break;
        }
    }
    Ok((entries, devices))
}

/// What a log that does not check out says on the team.
fn refused(e: LogError) -> ApiError {
    match e {
        LogError::Rollback { .. } | LogError::Fork(_) => {
            ApiError::Local(t!("teams-log-changed", error = e.to_string()).to_string())
        }
        e => ApiError::Local(t!("teams-log-unchecked", error = e.to_string()).to_string()),
    }
}

/// Reads a team's whole log with `page` (the entries after a `seq`, or from
/// the start) and replays it. With `pinned`, the head kept from an earlier
/// read, the log must still hold it.
pub fn read(
    team_id: &str,
    pinned: Option<&Head>,
    page: impl FnMut(Option<u64>) -> Result<LogPage, ApiError>,
) -> Result<Read, ApiError> {
    let (entries, devices) = fetch(None, MAX_LOG, page)?;
    let state = replay(team_id, &entries, &devices, pinned).map_err(refused)?;
    Ok(Read { state, devices })
}

/// Brings `known`, a log this device replayed before, up to the log's end,
/// reading only from its head on. The server sends that head again, so a
/// log rolled back or forked before it shows. Without `known`, or with one
/// older than `pinned`, it replays the whole log as [`read`] does.
pub fn sync(
    team_id: &str,
    known: Option<&Read>,
    pinned: Option<&Head>,
    page: impl FnMut(Option<u64>) -> Result<LogPage, ApiError>,
) -> Result<Read, ApiError> {
    let base = known.and_then(|k| {
        let head = k.state.head()?;
        pinned
            .is_none_or(|p| head.seq >= p.seq)
            .then_some((k, head))
    });
    let Some((known, head)) = base else {
        return read(team_id, pinned, page);
    };
    let (entries, fresh) = fetch(head.seq.checked_sub(1), MAX_LOG - head.seq, page)?;
    let mut entries = entries.into_iter();
    match entries.next() {
        None => {
            return Err(refused(LogError::Rollback {
                pinned: head.seq,
                got: None,
            }));
        }
        Some(e) if e.seq != head.seq || e.hash() != head.hash => {
            return Err(refused(LogError::Fork(head.seq)));
        }
        Some(_) => {}
    }
    let mut state = known.state.clone();
    let mut devices = known.devices.clone();
    devices.extend(fresh);
    for e in entries {
        state.apply(&e, &devices).map_err(refused)?;
    }
    Ok(Read { state, devices })
}

/// Makes a membership change of a team that may keep a log: reads the log
/// with `read`, signs `change` as its next entry by `device` of user `by`,
/// and sends it with `send`. A team without a log gets the change without an
/// entry. On a `409` it reads the log again, and signs and sends again only
/// if another change came in between; any other `409` is the answer. When
/// changes keep coming in first, it gives up with its own error, so a caller
/// reads a `409` only as the server's reason.
pub fn make_change<T>(
    device: &Device,
    by: u64,
    change: &Change,
    mut read: impl FnMut() -> Result<Read, ApiError>,
    mut send: impl FnMut(Option<&Entry>) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let mut log = read()?;
    for attempt in 1.. {
        let entry = entry_for(&log, device, by, change)?;
        match send(entry.as_ref()) {
            Err(ApiError::Status(409, why)) => {
                let again = read()?;
                if again.state.head() == log.state.head() {
                    return Err(ApiError::Status(409, why));
                }
                if attempt == ATTEMPTS {
                    return Err(ApiError::Local(t!("teams-log-busy").to_string()));
                }
                log = again;
            }
            answer => return answer,
        }
    }
    unreachable!("the loop returns")
}

/// The entry `change` needs in the log as read: none for a team without a
/// log, else the next entry, signed, if the log allows it.
fn entry_for(
    log: &Read,
    device: &Device,
    by: u64,
    change: &Change,
) -> Result<Option<Entry>, ApiError> {
    let state = &log.state;
    if state.head().is_none() {
        return Ok(None);
    }
    if state.next_seq() >= MAX_LOG {
        return Err(ApiError::Local(t!("teams-log-full").to_string()));
    }
    if let Some(me) = state.member(by) {
        let rows = log.devices.get(&by).map_or(&[][..], Vec::as_slice);
        let first = &me.first_device;
        let linked = trusted_devices_from(by, rows, &first.device_id, &first.enc_pub)
            .iter()
            .any(|d| d.device_id == device.id() && d.enc_pub == device.enc_pub());
        if !linked {
            return Err(ApiError::Local(t!("teams-log-not-linked").to_string()));
        }
    }
    state
        .sign(device, by, now(), change.clone())
        .map(Some)
        .map_err(|e| {
            ApiError::Local(t!("teams-log-not-allowed-change", error = e.to_string()).to_string())
        })
}

/// The first entry of a new team's log, its `create`, by `device` of `by`
/// with `first_device` as their first device.
pub fn create(
    team_id: &str,
    device: &Device,
    by: u64,
    first_device: FirstDevice,
) -> Result<Entry, ApiError> {
    State::new(team_id)
        .sign(device, by, now(), Change::Create { first_device })
        .map_err(|e| {
            ApiError::Local(t!("teams-log-sign-failed", error = e.to_string()).to_string())
        })
}

/// A member of a team made before the log, as the owner who moves it onto
/// the log reviewed them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reviewed {
    pub github_id: u64,
    pub role: Role,
    pub first_device: FirstDevice,
}

/// The entries that move a team made before the log onto it, by `device` of
/// owner `by`: their `create`, then an `add` for each other member, then a
/// `role` for each one who is not a `member`, since an `add` makes a member.
/// Signing fails if `by` is not an owner in `roster`.
pub fn start(
    team_id: &str,
    device: &Device,
    by: u64,
    roster: &[Reviewed],
) -> Result<Vec<Entry>, ApiError> {
    let refused = |e: LogError| {
        ApiError::Local(t!("teams-log-start-refused", error = e.to_string()).to_string())
    };
    let me = roster
        .iter()
        .find(|m| m.github_id == by)
        .filter(|m| m.role == Role::Owner)
        .ok_or_else(|| ApiError::Local(t!("teams-log-start-not-owner").to_string()))?;
    let others = || roster.iter().filter(|m| m.github_id != by);
    let changes = std::iter::once(Change::Create {
        first_device: me.first_device.clone(),
    })
    .chain(others().map(|m| Change::Add {
        subject: m.github_id,
        first_device: m.first_device.clone(),
    }))
    .chain(
        others()
            .filter(|m| m.role != Role::Member)
            .map(|m| Change::Role {
                subject: m.github_id,
                role: m.role,
            }),
    );
    let mut state = State::new(team_id);
    let at = now();
    let mut entries = Vec::new();
    for change in changes {
        let entry = state
            .sign(device, by, at, change.clone())
            .map_err(refused)?;
        // Signed here a moment ago: what is left to check is the change.
        state.change(by, change);
        state.head = Some(Head {
            seq: entry.seq,
            hash: entry.hash(),
        });
        entries.push(entry);
    }
    Ok(entries)
}

/// The signer's clock, which an entry carries for display only.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEAM: &str = "01JTEAM0000000000000000000";

    struct Person {
        id: u64,
        first: Device,
        rows: Vec<DeviceRow>,
    }

    fn row(gid: u64, d: &Device, endorsed_by: Option<&Device>) -> DeviceRow {
        DeviceRow {
            device_id: d.id().into(),
            sig_pub: d.sig_pub().into(),
            enc_pub: d.enc_pub().into(),
            name: "laptop".into(),
            created_at: 1,
            endorsed_by: endorsed_by.map(|e| e.id().to_string()),
            endorsement_sig: endorsed_by.map(|e| e.endorse(gid, d.sig_pub(), d.enc_pub())),
        }
    }

    fn person(id: u64) -> Person {
        let first = Device::generate();
        let rows = vec![row(id, &first, None)];
        Person { id, first, rows }
    }

    /// A team that `owner` made, with the log so far and everyone's rows.
    struct Team {
        state: State,
        entries: Vec<Entry>,
        devices: HashMap<u64, Vec<DeviceRow>>,
    }

    impl Team {
        fn new(owner: &Person) -> Team {
            let mut team = Team {
                state: State::new(TEAM),
                entries: Vec::new(),
                devices: HashMap::new(),
            };
            team.know(owner);
            let first_device = FirstDevice::of(&owner.rows[0]);
            team.ok(owner, Change::Create { first_device });
            team
        }

        fn know(&mut self, p: &Person) {
            self.devices.insert(p.id, p.rows.clone());
        }

        fn try_with(
            &mut self,
            p: &Person,
            device: &Device,
            change: Change,
        ) -> Result<(), LogError> {
            let entry = self.state.sign(device, p.id, 1_795_000_000, change)?;
            self.state.apply(&entry, &self.devices)?;
            self.entries.push(entry);
            Ok(())
        }

        fn try_(&mut self, p: &Person, change: Change) -> Result<(), LogError> {
            self.try_with(p, &p.first, change)
        }

        fn ok(&mut self, p: &Person, change: Change) {
            self.try_(p, change).unwrap();
        }

        fn add(&mut self, admin: &Person, p: &Person) {
            self.know(p);
            let first_device = FirstDevice::of(&p.rows[0]);
            self.ok(
                admin,
                Change::Add {
                    subject: p.id,
                    first_device,
                },
            );
        }

        fn replay(&self, pinned: Option<&Head>) -> Result<State, LogError> {
            replay(TEAM, &self.entries, &self.devices, pinned)
        }
    }

    fn refused(r: Result<(), LogError>) -> String {
        match r {
            Err(LogError::NotAllowed(_, why)) => why.to_string(),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn replays_a_team_from_its_start() {
        let (o, a, m) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        t.ok(
            &o,
            Change::Role {
                subject: a.id,
                role: Role::Admin,
            },
        );
        // A later device of the admin signs, through its endorsement.
        let later = Device::generate();
        let mut a2 = person(a.id);
        a2.rows = vec![a.rows[0].clone(), row(a.id, &later, Some(&a.first))];
        t.know(&a2);
        t.try_with(
            &a2,
            &later,
            Change::Add {
                subject: m.id,
                first_device: FirstDevice::of(&m.rows[0]),
            },
        )
        .unwrap();
        t.know(&m);
        t.ok(&m, Change::Leave);

        let state = t.replay(None).unwrap();
        assert_eq!(state, t.state);
        assert_eq!(state.role(o.id), Some(Role::Owner));
        assert_eq!(state.role(a.id), Some(Role::Admin));
        assert_eq!(state.role(m.id), None);
        assert_eq!(state.members().len(), 2);
        assert_eq!(
            state.member(a.id).unwrap().first_device,
            FirstDevice::of(&a.rows[0])
        );
        assert_eq!(state.head().unwrap().seq, 4);
        // The wire form reads back as the same entries.
        let json = serde_json::to_string(&t.entries).unwrap();
        let back: Vec<Entry> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t.entries);
        assert!(json.contains(r#""kind":"add""#));
    }

    #[test]
    fn signs_a_fixed_text() {
        let e = Entry {
            v: 1,
            team_id: TEAM.into(),
            seq: 1,
            prev: "cHJldg".into(),
            at: 1_795_000_000,
            by: 9001,
            device: "AAAAAAAAAAAAAAAAAAAAAA".into(),
            kind: Kind::Add,
            subject: 9002,
            role: Some(Role::Member),
            first_device: Some("BBBBBBBBBBBBBBBBBBBBBB".into()),
            first_enc_pub: Some("BAAA".into()),
            sig: String::new(),
        };
        assert_eq!(
            e.signed(),
            "arakun-teams/v1/log|01JTEAM0000000000000000000|1|cHJldg|1795000000|9001|\
             AAAAAAAAAAAAAAAAAAAAAA|add|9002|member|BBBBBBBBBBBBBBBBBBBBBB|BAAA"
        );
        let leave = Entry {
            kind: Kind::Leave,
            subject: 9001,
            role: None,
            first_device: None,
            first_enc_pub: None,
            ..e.clone()
        };
        assert!(leave.signed().ends_with("|leave|9001|||"));
        // The hash is of the text alone, so another signature keeps it.
        let other = Entry {
            sig: "x".into(),
            ..e.clone()
        };
        assert_eq!(e.hash(), other.hash());
        assert_eq!(e.hash().len(), 43);
    }

    /// Entries WebCrypto signed, as the Worker checks them
    /// (`testdata/vectors.mjs --log`): the same text, hash and signature here.
    #[test]
    fn webcrypto_entries_sign_and_hash_the_same_text() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("testdata/vectors.json")).unwrap();
        let log = &v["log"];
        let entries: Vec<Entry> = serde_json::from_value(log["entries"].clone()).unwrap();
        assert_eq!(entries.len(), 2);
        for (i, e) in entries.iter().enumerate() {
            assert_eq!(e.signed(), log["signed"][i].as_str().unwrap());
            assert_eq!(e.hash(), log["hashes"][i].as_str().unwrap());
        }
        let field = |k: &str| v["sender"][k].as_str().unwrap().to_string();
        let sender = DeviceRow {
            device_id: field("device_id"),
            sig_pub: field("sig_pub"),
            enc_pub: field("enc_pub"),
            name: "laptop".into(),
            created_at: 1,
            endorsed_by: None,
            endorsement_sig: None,
        };
        let github_id = v["github_id"].as_u64().unwrap();
        let devices = HashMap::from([(github_id, vec![sender])]);
        let team_id = v["team_id"].as_str().unwrap();
        let state = replay(team_id, &entries, &devices, None).unwrap();
        assert_eq!(state.role(github_id), Some(Role::Owner));
        assert_eq!(state.role(github_id + 1), Some(Role::Member));
        assert_eq!(
            state.member(github_id + 1).unwrap().first_device.device_id,
            v["recipient"]["device_id"].as_str().unwrap()
        );
    }

    #[test]
    fn only_owners_and_admins_change_who_is_in() {
        let (o, m, x) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &m);
        t.know(&x);
        let add_x = Change::Add {
            subject: x.id,
            first_device: FirstDevice::of(&x.rows[0]),
        };
        assert_eq!(
            refused(t.try_(&m, add_x.clone())),
            "only an owner or admin adds a member"
        );
        assert_eq!(
            refused(t.try_(&x, add_x.clone())),
            "the signer is not a member"
        );
        let add_m = Change::Add {
            subject: m.id,
            first_device: FirstDevice::of(&m.rows[0]),
        };
        assert_eq!(refused(t.try_(&o, add_m)), "already a member");
        assert_eq!(
            refused(t.try_(&m, Change::Remove { subject: o.id })),
            "only an owner or admin removes a member"
        );
        assert_eq!(
            refused(t.try_(&o, Change::Remove { subject: o.id })),
            "a member leaves rather than removes themselves"
        );
        assert_eq!(
            refused(t.try_(&o, Change::Remove { subject: x.id })),
            "not a member"
        );
        assert_eq!(
            refused(t.try_(
                &o,
                Change::Create {
                    first_device: FirstDevice::of(&o.rows[0])
                }
            )),
            "only the first entry creates the team"
        );
        t.ok(&o, Change::Remove { subject: m.id });
        assert_eq!(t.state.role(m.id), None);
    }

    #[test]
    fn keeps_an_owner_and_lets_only_owners_touch_roles() {
        let (o, a, p) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        t.add(&o, &p);
        let admin = |s: &Person| Change::Role {
            subject: s.id,
            role: Role::Admin,
        };
        t.ok(&o, admin(&a));
        assert_eq!(
            refused(t.try_(&a, admin(&p))),
            "only an owner changes a role"
        );
        assert_eq!(
            refused(t.try_(&o, Change::Leave)),
            "the last owner cannot leave"
        );
        assert_eq!(
            refused(t.try_(&o, admin(&o))),
            "the team would have no owner"
        );
        t.ok(
            &o,
            Change::Role {
                subject: p.id,
                role: Role::Owner,
            },
        );
        // Now an admin cannot remove an owner, but an owner can, and the
        // first owner may step down.
        assert_eq!(
            refused(t.try_(&a, Change::Remove { subject: p.id })),
            "only an owner removes an owner"
        );
        t.ok(&o, admin(&o));
        assert_eq!(t.state.role(o.id), Some(Role::Admin));
        t.ok(&p, Change::Remove { subject: a.id });
        t.replay(None).unwrap();
    }

    #[test]
    fn refuses_a_device_that_does_not_chain_to_the_pinned_first_device() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        // The server serves the pinned first device with another `enc`
        // key: its ID still matches, but it is not the device the log pinned.
        let mut swapped = o.rows.clone();
        swapped[0].enc_pub = Device::generate().enc_pub().into();
        let entry = t
            .state
            .sign(&o.first, o.id, 1, Change::Remove { subject: a.id })
            .unwrap();
        let served = HashMap::from([(o.id, swapped.clone())]);
        assert_eq!(
            t.state.apply(&entry, &served),
            Err(LogError::BadSignature(2))
        );
        assert!(trusted_devices_from(o.id, &swapped, o.first.id(), o.first.enc_pub()).is_empty());
        // The server lists a second unendorsed device for the owner, and
        // has it sign: it is not the first device the log pinned.
        let fake = Device::generate();
        let mut rows = o.rows.clone();
        rows.push(row(o.id, &fake, None));
        t.devices.insert(o.id, rows);
        let entry = t
            .state
            .sign(&fake, o.id, 1, Change::Remove { subject: a.id })
            .unwrap();
        assert_eq!(
            t.state.apply(&entry, &t.devices),
            Err(LogError::BadSignature(2))
        );
        // The server's rows leave out the signer: nothing to check against.
        let entry = t
            .state
            .sign(&o.first, o.id, 1, Change::Remove { subject: a.id })
            .unwrap();
        assert_eq!(
            t.state.apply(&entry, &HashMap::new()),
            Err(LogError::BadSignature(2))
        );
        // A changed field breaks the signature.
        let mut changed = entry.clone();
        changed.at += 1;
        assert_eq!(
            t.state.apply(&changed, &t.devices),
            Err(LogError::BadSignature(2))
        );
        assert_eq!(t.state.head().unwrap().seq, 1);
    }

    #[test]
    fn refuses_entries_out_of_place() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let next = t
            .state
            .sign(&o.first, o.id, 1, Change::Remove { subject: a.id })
            .unwrap();
        let mut e = next.clone();
        e.seq = 3;
        assert_eq!(
            t.state.apply(&e, &t.devices),
            Err(LogError::Malformed(3, "seq"))
        );
        let mut e = next.clone();
        e.prev = t.entries[0].hash();
        assert_eq!(t.state.apply(&e, &t.devices), Err(LogError::Broken(2)));
        let mut e = next.clone();
        e.team_id = "01JOTHER000000000000000000".into();
        assert_eq!(
            t.state.apply(&e, &t.devices),
            Err(LogError::Malformed(2, "team_id"))
        );
        let mut e = next.clone();
        e.role = Some(Role::Member);
        assert_eq!(
            t.state.apply(&e, &t.devices),
            Err(LogError::Malformed(2, "kind, role or subject"))
        );
        let mut e = next;
        e.first_device = Some(a.first.id().into());
        assert_eq!(
            t.state.apply(&e, &t.devices),
            Err(LogError::Malformed(2, "first_device"))
        );
        let mut e = t.entries[1].clone();
        e.first_enc_pub = Some(crypto::b64([4u8; 65]));
        let mut after_create = State::new(TEAM);
        after_create.apply(&t.entries[0], &t.devices).unwrap();
        assert_eq!(
            after_create.apply(&e, &t.devices),
            Err(LogError::Malformed(1, "first_enc_pub"))
        );
        // A field the protocol does not have is refused, not ignored.
        let mut json = serde_json::to_value(&t.entries[1]).unwrap();
        json["note"] = "hi".into();
        assert!(serde_json::from_value::<Entry>(json).is_err());
        // A log must start with create.
        let mut first = t.entries[1].clone();
        first.seq = 0;
        first.prev = String::new();
        first.sig = o.first.sign(&first.signed());
        assert_eq!(
            refused(State::new(TEAM).apply(&first, &t.devices)),
            "the log does not start with create"
        );
    }

    #[test]
    fn finds_a_rollback_or_a_fork_against_the_pinned_head() {
        let (o, a, b) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let pin = t.state.head().cloned().unwrap();
        assert!(t.replay(Some(&pin)).is_ok());

        // Dropping the newest entry is a rollback.
        let short = &t.entries[..1];
        assert_eq!(
            replay(TEAM, short, &t.devices, Some(&pin)),
            Err(LogError::Rollback {
                pinned: 1,
                got: Some(0)
            })
        );
        assert_eq!(
            replay(TEAM, &[], &t.devices, Some(&pin)),
            Err(LogError::Rollback {
                pinned: 1,
                got: None
            })
        );

        // Another entry at the pinned seq, even a valid one, is a fork.
        let mut other = Team {
            state: State::new(TEAM),
            entries: vec![t.entries[0].clone()],
            devices: t.devices.clone(),
        };
        other.state.apply(&t.entries[0], &t.devices).unwrap();
        other.add(&o, &b);
        assert_eq!(other.replay(Some(&pin)), Err(LogError::Fork(1)));

        // A log that grew past the pin is fine.
        t.ok(&o, Change::Remove { subject: a.id });
        assert_eq!(t.replay(Some(&pin)).unwrap().head().unwrap().seq, 2);
    }

    /// The server's pages of `t`'s log, `per` entries each, as `GET /log`
    /// answers them after `after`.
    fn page_of(t: &Team, per: usize, after: Option<u64>) -> LogPage {
        let from = after.map_or(0, |seq| seq as usize + 1);
        let entries: Vec<Entry> = t.entries.iter().skip(from).take(per).cloned().collect();
        let devices = entries
            .iter()
            .flat_map(|e| [e.by, e.subject])
            .filter_map(|id| Some((id.to_string(), t.devices.get(&id)?.clone())))
            .collect();
        LogPage {
            more: from + entries.len() < t.entries.len(),
            entries,
            devices,
        }
    }

    fn read_of(t: &Team) -> Result<Read, ApiError> {
        read(TEAM, None, |after| Ok(page_of(t, 2, after)))
    }

    fn local(r: Result<(), ApiError>) -> String {
        match r {
            Err(ApiError::Local(why)) => why,
            other => panic!("expected a local refusal, got {other:?}"),
        }
    }

    #[test]
    fn reads_the_log_in_pages() {
        let (o, a, m) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        t.add(&o, &m);
        t.ok(&m, Change::Leave);
        t.ok(
            &o,
            Change::Role {
                subject: a.id,
                role: Role::Admin,
            },
        );
        let mut asked = Vec::new();
        let got = read(TEAM, None, |after| {
            asked.push(after);
            Ok(page_of(&t, 2, after))
        })
        .unwrap();
        assert_eq!(asked, [None, Some(1), Some(3)]);
        assert_eq!(got.state, t.state);
        assert_eq!(got.devices, t.devices);
    }

    #[test]
    fn reads_no_log_as_a_team_from_before_it() {
        let empty = |_| {
            Ok(LogPage {
                entries: Vec::new(),
                devices: HashMap::new(),
                more: false,
            })
        };
        assert_eq!(read(TEAM, None, empty).unwrap().state.head(), None);
        // A Worker from before the log has no such path.
        let old = |_| Err(ApiError::Status(404, String::new()));
        assert_eq!(read(TEAM, None, old).unwrap().state.head(), None);
        // A page that promises more but holds none ends the read.
        let stuck = |_| {
            Ok(LogPage {
                entries: Vec::new(),
                devices: HashMap::new(),
                more: true,
            })
        };
        assert_eq!(read(TEAM, None, stuck).unwrap().state.head(), None);
    }

    #[test]
    fn stops_reading_a_log_longer_than_any_team_keeps() {
        let o = person(1);
        let t = Team::new(&o);
        let mut pages = 0;
        // A server that never stops sending entries.
        let got = read(TEAM, None, |_| {
            pages += 1;
            Ok(LogPage {
                entries: vec![t.entries[0].clone(); 100],
                devices: HashMap::new(),
                more: true,
            })
        });
        let why = match got {
            Err(ApiError::Local(why)) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };
        assert!(why.contains("more than 10000 entries"), "{why}");
        assert_eq!(pages, MAX_LOG as usize / 100 + 1);
    }

    #[test]
    fn refuses_a_log_that_does_not_check_out() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        t.entries[1].subject = 99;
        let why = match read_of(&t) {
            Err(ApiError::Local(why)) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };
        assert!(why.starts_with("The team's membership log does not check out"));
    }

    #[test]
    fn keeps_the_first_device_of_someone_who_left() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        t.ok(&a, Change::Leave);
        assert_eq!(t.state.member(a.id), None);
        assert_eq!(t.state.first_devices(a.id), [FirstDevice::of(&a.rows[0])]);
        assert!(t.state.first_devices(99).is_empty());
    }

    #[test]
    fn a_known_log_reads_again_from_its_head() {
        let (o, a, m) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let known = read_of(&t).unwrap();
        t.add(&o, &m);
        t.ok(&m, Change::Leave);
        let mut asked = Vec::new();
        let got = sync(TEAM, Some(&known), None, |after| {
            asked.push(after);
            Ok(page_of(&t, 2, after))
        })
        .unwrap();
        // From the head (entry 1) again, so its hash is checked.
        assert_eq!(asked, [Some(0), Some(2)]);
        assert_eq!(got.state, t.state);

        // Nothing new: the head alone comes back.
        let again = sync(TEAM, Some(&got), None, |after| Ok(page_of(&t, 2, after))).unwrap();
        assert_eq!(again.state, t.state);
    }

    #[test]
    fn a_known_log_rolled_back_or_forked_is_refused() {
        let (o, a, b) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let known = read_of(&t).unwrap();
        let why = |r: Result<Read, ApiError>| match r {
            Err(ApiError::Local(why)) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };

        // The server dropped entry 1.
        let short = Team::new(&o);
        let got = why(sync(TEAM, Some(&known), None, |after| {
            Ok(page_of(&short, 2, after))
        }));
        assert!(got.contains("ends before entry 1"), "{got}");
        assert!(got.starts_with("The server changed the team's membership log"));

        // The server has another entry 1.
        // The same entry 0: its hash leaves the signature out.
        let mut other = Team::new(&o);
        other.add(&o, &b);
        let got = why(sync(TEAM, Some(&known), None, |after| {
            Ok(page_of(&other, 2, after))
        }));
        assert!(got.contains("entry 1 is not the one seen earlier"), "{got}");
    }

    #[test]
    fn a_pin_newer_than_the_known_log_reads_it_all() {
        let (o, a, m) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        let known = read_of(&t).unwrap();
        t.add(&o, &a);
        t.add(&o, &m);
        let pin = t.state.head().unwrap().clone();
        let mut asked = Vec::new();
        sync(TEAM, Some(&known), Some(&pin), |after| {
            asked.push(after);
            Ok(page_of(&t, 5, after))
        })
        .unwrap();
        assert_eq!(asked, [None]);
        // No known log: the pin still holds.
        t.entries.truncate(2);
        let got = sync(TEAM, None, Some(&pin), |after| Ok(page_of(&t, 5, after)));
        assert!(matches!(got, Err(ApiError::Local(why)) if why.contains("ends at entry 1")));
    }

    #[test]
    fn sends_a_change_of_a_team_without_a_log_unsigned() {
        let o = person(1);
        let none = Read {
            state: State::new(TEAM),
            devices: HashMap::new(),
        };
        let mut sent = Vec::new();
        make_change(
            &o.first,
            o.id,
            &Change::Leave,
            || Ok(none.clone()),
            |e| {
                sent.push(e.cloned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(sent, [None]);
    }

    #[test]
    fn signs_the_change_as_the_next_entry() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.know(&a);
        let change = Change::Add {
            subject: a.id,
            first_device: FirstDevice::of(&a.rows[0]),
        };
        let mut sent = Vec::new();
        make_change(
            &o.first,
            o.id,
            &change,
            || read_of(&t),
            |e| {
                sent.push(e.cloned().unwrap());
                Ok(())
            },
        )
        .unwrap();
        let [entry] = &sent[..] else {
            panic!("sent {sent:?}")
        };
        assert_eq!(entry.seq, 1);
        assert_eq!(entry.kind, Kind::Add);
        t.state.apply(entry, &t.devices).unwrap();
    }

    #[test]
    fn signs_again_when_another_change_came_in_between() {
        let (o, a, m) = (person(1), person(2), person(3));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        t.ok(
            &o,
            Change::Role {
                subject: a.id,
                role: Role::Admin,
            },
        );
        t.know(&m);
        let t = std::cell::RefCell::new(t);
        let mut sent: Vec<Entry> = Vec::new();
        make_change(
            &o.first,
            o.id,
            &Change::Add {
                subject: m.id,
                first_device: FirstDevice::of(&m.rows[0]),
            },
            || read_of(&t.borrow()),
            |e| {
                let e = e.cloned().unwrap();
                sent.push(e.clone());
                if sent.len() == 1 {
                    // The admin made a change first: the owner's entry no
                    // longer follows the newest.
                    t.borrow_mut().ok(&a, Change::Leave);
                    return Err(ApiError::Status(409, "the log is at entry 4".into()));
                }
                let devices = t.borrow().devices.clone();
                t.borrow_mut().state.apply(&e, &devices).unwrap();
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(sent.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(t.borrow().state.role(m.id), Some(Role::Member));
    }

    #[test]
    fn answers_a_409_when_the_log_did_not_move() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let mut tries = 0;
        let got = make_change(
            &o.first,
            o.id,
            &Change::Remove { subject: a.id },
            || read_of(&t),
            |_| -> Result<(), ApiError> {
                tries += 1;
                Err(ApiError::Status(409, "a device was added".into()))
            },
        );
        assert_eq!(got, Err(ApiError::Status(409, "a device was added".into())));
        assert_eq!(tries, 1);
    }

    #[test]
    fn stops_signing_again_after_a_few_tries() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let t = std::cell::RefCell::new(t);
        let mut tries = 0;
        let got = make_change(
            &o.first,
            o.id,
            &Change::Role {
                subject: a.id,
                role: Role::Admin,
            },
            || read_of(&t.borrow()),
            |_| -> Result<(), ApiError> {
                tries += 1;
                // Each time, another role change lands first.
                let role = if tries % 2 == 1 {
                    Role::Admin
                } else {
                    Role::Member
                };
                t.borrow_mut().ok(
                    &o,
                    Change::Role {
                        subject: a.id,
                        role,
                    },
                );
                Err(ApiError::Status(409, "moved".into()))
            },
        );
        let why = local(got);
        assert!(
            why.starts_with("Other changes to the team kept coming in first"),
            "{why}"
        );
        assert_eq!(tries, ATTEMPTS);
    }

    #[test]
    fn refuses_before_sending_what_the_log_does_not_allow() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let send = |_: Option<&Entry>| -> Result<(), ApiError> { panic!("sent") };
        let why = local(make_change(
            &a.first,
            a.id,
            &Change::Remove { subject: o.id },
            || read_of(&t),
            send,
        ));
        assert!(
            why.contains("only an owner or admin removes a member"),
            "{why}"
        );
    }

    #[test]
    fn refuses_to_sign_from_a_device_not_linked_to_the_pinned_one() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.know(&a);
        // A device of the owner's account that does not chain to the first
        // device the log pinned for them.
        let stray = Device::generate();
        let mut rows = o.rows.clone();
        rows.push(row(o.id, &stray, None));
        t.devices.insert(o.id, rows);
        let send = |_: Option<&Entry>| -> Result<(), ApiError> { panic!("sent") };
        let why = local(make_change(
            &stray,
            o.id,
            &Change::Add {
                subject: a.id,
                first_device: FirstDevice::of(&a.rows[0]),
            },
            || read_of(&t),
            send,
        ));
        assert!(why.starts_with("This device is not linked"), "{why}");
    }

    #[test]
    fn refuses_a_change_when_the_log_is_full() {
        let (o, a) = (person(1), person(2));
        let mut t = Team::new(&o);
        t.add(&o, &a);
        let mut full = read_of(&t).unwrap();
        full.state.head = Some(Head {
            seq: MAX_LOG - 1,
            hash: String::new(),
        });
        let send = |_: Option<&Entry>| -> Result<(), ApiError> { panic!("sent") };
        let why = local(make_change(
            &o.first,
            o.id,
            &Change::Remove { subject: a.id },
            || Ok(full.clone()),
            send,
        ));
        assert!(
            why.starts_with("This team's membership log is full"),
            "{why}"
        );
    }

    #[test]
    fn starts_a_team_with_its_create() {
        let o = person(1);
        let e = create(TEAM, &o.first, o.id, FirstDevice::of(&o.rows[0])).unwrap();
        assert_eq!(
            (e.seq, e.kind, e.role),
            (0, Kind::Create, Some(Role::Owner))
        );
        let mut devices = HashMap::new();
        devices.insert(o.id, o.rows.clone());
        let state = replay(TEAM, &[e], &devices, None).unwrap();
        assert_eq!(state.role(o.id), Some(Role::Owner));
    }

    fn reviewed(p: &Person, role: Role) -> Reviewed {
        Reviewed {
            github_id: p.id,
            role,
            first_device: FirstDevice::of(&p.rows[0]),
        }
    }

    #[test]
    fn moves_a_team_from_before_the_log_onto_it_as_it_is() {
        let (o, o2, a, m) = (person(1), person(2), person(3), person(4));
        let roster = [
            reviewed(&m, Role::Member),
            reviewed(&o, Role::Owner),
            reviewed(&a, Role::Admin),
            reviewed(&o2, Role::Owner),
        ];
        let entries = start(TEAM, &o.first, o.id, &roster).unwrap();
        let kinds: Vec<(Kind, u64)> = entries.iter().map(|e| (e.kind, e.subject)).collect();
        assert_eq!(
            kinds,
            [
                (Kind::Create, o.id),
                (Kind::Add, m.id),
                (Kind::Add, a.id),
                (Kind::Add, o2.id),
                (Kind::Role, a.id),
                (Kind::Role, o2.id),
            ]
        );
        // The Worker's cap: a create, an add per other member, a role per member.
        assert!(entries.len() <= 2 * roster.len());
        let devices: HashMap<u64, Vec<DeviceRow>> = [&o, &o2, &a, &m]
            .iter()
            .map(|p| (p.id, p.rows.clone()))
            .collect();
        let state = replay(TEAM, &entries, &devices, None).unwrap();
        for r in &roster {
            let got = state.member(r.github_id).unwrap();
            assert_eq!((got.role, &got.first_device), (r.role, &r.first_device));
        }
        assert_eq!(state.members().len(), roster.len());
        assert_eq!(state.head().unwrap().seq, 5);
    }

    #[test]
    fn a_team_of_one_moves_with_its_create_alone() {
        let o = person(1);
        let entries = start(TEAM, &o.first, o.id, &[reviewed(&o, Role::Owner)]).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, Kind::Create);
    }

    #[test]
    fn only_an_owner_on_the_roster_moves_a_team() {
        let (o, a) = (person(1), person(2));
        let roster = [reviewed(&o, Role::Owner), reviewed(&a, Role::Admin)];
        assert!(matches!(
            start(TEAM, &a.first, a.id, &roster),
            Err(ApiError::Local(_))
        ));
        assert!(matches!(
            start(TEAM, &o.first, o.id, &roster[1..]),
            Err(ApiError::Local(_))
        ));
    }
}
