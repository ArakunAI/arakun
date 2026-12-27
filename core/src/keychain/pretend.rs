//! A server and a device's keyring in memory, for the tests and for a test
//! Arakun without an account (`ARAKUN_TEAMS_FIXTURE`).

use std::sync::{Arc, Mutex};

use super::{Answer, Home, Local, Row, Save, Sealed, Service, crypto};
use crate::cloud;

/// The one account it has.
pub const ACCOUNT: u64 = 42;

/// The Worker's side, as `cloud/src/keychain.ts` does it.
#[derive(Default)]
pub struct Server {
    pub(super) kept: Option<Sealed>,
    pub(super) devices: Vec<Row>,
    pub(super) down: bool,
    /// Runs before the next save: another device that is faster.
    pub(super) first: Option<Box<dyn FnOnce() + Send>>,
}

#[derive(Clone, Default)]
pub struct Line(pub(super) Arc<Mutex<Server>>);

impl Service for Line {
    fn read(&self) -> Result<Answer, cloud::Error> {
        let s = self.0.lock().unwrap();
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
        let first = self.0.lock().unwrap().first.take();
        if let Some(first) = first {
            first();
        }
        let s = &mut *self.0.lock().unwrap();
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
        *self.0.lock().unwrap() = Server::default();
        Ok(())
    }

    fn join(&self, sig_pub: &str, enc_pub: &str, name: &str) -> Result<(), cloud::Error> {
        let id = crypto::id_for(sig_pub, enc_pub).expect("a device's own keys");
        let s = &mut *self.0.lock().unwrap();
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
        self.0.lock().unwrap().devices.retain(|d| !gone(d));
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Drawer(pub(super) Arc<Mutex<(Option<Local>, Option<Answer>)>>);

impl Home for Drawer {
    fn load(&self) -> Result<Option<Local>, String> {
        // Through JSON, as the keyring keeps it.
        let text = serde_json::to_string(&self.0.lock().unwrap().0).unwrap();
        Ok(serde_json::from_str(&text).unwrap())
    }
    fn keep(&self, local: &Local) -> Result<(), String> {
        self.0.lock().unwrap().0 = Some(local.clone());
        Ok(())
    }
    fn forget(&self) {
        *self.0.lock().unwrap() = Default::default();
    }
    fn cached(&self) -> Option<Answer> {
        self.0.lock().unwrap().1.clone()
    }
    fn cache(&self, answer: &Answer) {
        self.0.lock().unwrap().1 = Some(answer.clone());
    }
}

impl Line {
    /// No connection from now on, or a connection again.
    pub fn cut(&self, down: bool) {
        self.0.lock().unwrap().down = down;
    }
}
