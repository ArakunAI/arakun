//! A keychain in memory for the made-up account of `ARAKUN_TEAMS_FIXTURE`.
//! `ARAKUN_KEYCHAIN_FIXTURE` says where this computer starts: `open` (the
//! default), `none`, `new` (another device has one), `offline`, or `ask`
//! (its cloud environments were not made on this computer).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::Handle;
use crate::cloud::{self, CloudKeychain, CloudSecret, Lock};
use crate::keychain::pretend::{ACCOUNT, Drawer, Line};
use crate::keychain::{self as core, Change, Cloud, Draft, Keychain};

type Device = Keychain<Line, Drawer>;

struct Pretend {
    line: Line,
    mine: Drawer,
}

static PRETEND: OnceLock<Mutex<Pretend>> = OnceLock::new();

pub fn handle() -> Handle {
    let kept = PRETEND
        .get_or_init(|| Mutex::new(start()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    Device::new(ACCOUNT, kept.line.clone(), kept.mine.clone()).boxed()
}

/// The made-up cloud environments that have their secrets, by label.
static THERE: Mutex<BTreeMap<String, CloudKeychain>> = Mutex::new(BTreeMap::new());

fn there() -> std::sync::MutexGuard<'static, BTreeMap<String, CloudKeychain>> {
    THERE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn environment(label: &str) -> CloudKeychain {
    there().get(label).cloned().unwrap_or(CloudKeychain {
        state: Lock::Locked,
        secrets: Vec::new(),
        at: None,
        placeholders: BTreeMap::new(),
    })
}

pub fn unlocked() -> Vec<String> {
    there().keys().cloned().collect()
}

pub struct There(pub String);

/// How long the fixture's service takes, so the steps can be seen.
const ANSWERS: Duration = Duration::from_millis(1500);

impl core::Environment for There {
    fn give(&self, secrets: &[&core::Entry]) -> Result<CloudKeychain, cloud::Error> {
        std::thread::sleep(ANSWERS);
        let names = secrets.iter().map(|s| CloudSecret {
            name: s.name.clone(),
            variable: s.variable.clone(),
            hosts: s.hosts.clone(),
        });
        let now = CloudKeychain {
            state: Lock::Unlocked,
            secrets: names.collect(),
            at: Some(crate::model::unix_now()),
            placeholders: secrets
                .iter()
                .map(|s| (s.variable.clone(), format!("stand-in-for-{}", s.id)))
                .collect(),
        };
        there().insert(self.0.clone(), now.clone());
        Ok(now)
    }

    fn lock(&self) -> Result<CloudKeychain, cloud::Error> {
        std::thread::sleep(ANSWERS);
        there().remove(&self.0);
        Ok(environment(&self.0))
    }
}

fn start() -> Pretend {
    let line = Line::default();
    let mine = Drawer::default();
    let start = std::env::var("ARAKUN_KEYCHAIN_FIXTURE").unwrap_or_default();
    let device = |drawer: &Drawer| Device::new(ACCOUNT, line.clone(), drawer.clone());
    let made = match start.as_str() {
        "none" => Ok(()),
        "new" => {
            let other = device(&Drawer::default());
            let made = other.make("Studio Mac").and_then(|_| fill(&other));
            std::thread::spawn(move || approve_whoever_asks(&other));
            made
        }
        other => fill_mine(&device(&mine), &device(&Drawer::default()), &line)
            .and_then(|()| match other {
                "ask" => Ok(false),
                _ => device(&mine).change(&Change::Trust("cloudcloudcloud3".into())),
            })
            // Read once more: the last copy is the keychain as it is now.
            .and_then(|_| device(&mine).state())
            .map(|_| line.cut(other == "offline")),
    };
    if let Err(e) = made {
        eprintln!("arakun: the keychain fixture did not start: {e}");
    }
    Pretend { line, mine }
}

/// This computer's keychain, with a phone let in and a laptop that asks.
fn fill_mine(mine: &Device, phone: &Device, line: &Line) -> Result<(), core::Problem> {
    mine.make("Work laptop")?;
    fill(mine)?;
    phone.ask_to_join("iPhone")?;
    for asking in waiting(mine) {
        mine.approve(&asking.id)?;
    }
    Device::new(ACCOUNT, line.clone(), Drawer::default()).ask_to_join("Studio Mac")
}

fn fill(k: &Device) -> Result<(), core::Problem> {
    let cloud = |labels: &[&str]| Cloud::Only(labels.iter().map(|l| l.to_string()).collect());
    for (known, value, cloud, computers) in [
        (&core::ANTHROPIC, "sk-ant-api03-made-up", Cloud::Every, true),
        (
            core::known("sk_test_").expect("a known key"),
            "sk_test_made_up",
            cloud(&["cloudcloudcloud3"]),
            true,
        ),
        (
            core::known("npm_").expect("a known key"),
            "npm_made_up",
            cloud(&[]),
            true,
        ),
        (
            core::known("sntrys_").expect("a known key"),
            "sntrys_made_up",
            Cloud::Every,
            false,
        ),
    ] {
        k.change(&Change::Save(Draft {
            id: core::new_id(),
            name: known.name.into(),
            variable: known.variable.into(),
            hosts: known.hosts.iter().map(|h| h.to_string()).collect(),
            value: Some(value.into()),
            cloud,
            computers,
            was: None,
        }))?;
    }
    Ok(())
}

fn waiting(k: &Device) -> Vec<core::Asking> {
    match k.state() {
        Ok(core::State::Open(open)) => open.waiting,
        _ => Vec::new(),
    }
}

/// The other device's owner, who takes a few seconds to compare.
fn approve_whoever_asks(other: &Device) {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        for asking in waiting(other) {
            std::thread::sleep(Duration::from_secs(15));
            let _ = other.approve(&asking.id);
        }
    }
}
