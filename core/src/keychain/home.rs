//! This computer's part of the keychain: the device's keys in the keyring, and
//! the last sealed copy in a file for when there is no connection.

use super::{Answer, Home, Local, Row, Save, Service};
use crate::cloud;
use crate::secret::Secret;
use crate::stored::{File, Keep};

/// The signed-in account on this computer.
pub struct Computer {
    base: String,
    session: Secret,
    account: u64,
}

/// The keychain as this computer uses it.
pub type Mine = super::Keychain<Computer, Computer>;

impl Computer {
    pub fn keychain(base: &str, session: &Secret, account: u64) -> Mine {
        let me = || Computer {
            base: base.to_string(),
            session: session.clone(),
            account,
        };
        super::Keychain::new(account, me(), me())
    }

    fn entry(&self) -> String {
        crate::secret_store::account(&format!("keychain:{}", self.account))
    }
}

impl Service for Computer {
    fn read(&self) -> Result<Answer, cloud::Error> {
        cloud::keychain(&self.base, self.session.expose())
    }

    fn save(&self, save: &Save) -> Result<bool, cloud::Error> {
        cloud::save_keychain(&self.base, self.session.expose(), save)
    }

    fn delete(&self) -> Result<(), cloud::Error> {
        cloud::delete_keychain(&self.base, self.session.expose())
    }

    fn join(&self, sig_pub: &str, enc_pub: &str, name: &str) -> Result<(), cloud::Error> {
        cloud::join_keychain(&self.base, self.session.expose(), sig_pub, enc_pub, name)
    }

    fn withdraw(&self, id: &str) -> Result<(), cloud::Error> {
        cloud::withdraw_keychain_device(&self.base, self.session.expose(), id)
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Cached {
    last: Option<Answer>,
}

static CACHE: File<Cached> = File::new(
    || crate::paths::store(crate::paths::KEYCHAIN),
    Keep::Cache,
    true,
);

impl Home for Computer {
    fn load(&self) -> Result<Option<Local>, String> {
        let Some(text) = crate::secret_store::get(&self.entry())? else {
            return Ok(None);
        };
        // Not an empty start: that would make this a new device and leave the
        // person without the one that was approved.
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| crate::t!("keychain-local-unreadable").to_string())
    }

    fn keep(&self, local: &Local) -> Result<(), String> {
        let text = serde_json::to_string(local).map_err(|e| e.to_string())?;
        // l10n: the entry's name in the system's own keyring app.
        crate::secret_store::set(&self.entry(), "arakun: keychain", &text)
    }

    fn forget(&self) {
        crate::secret_store::forget(&self.entry());
        let _ = std::fs::remove_file(CACHE.path());
    }

    fn cached(&self) -> Option<Answer> {
        CACHE.load().last
    }

    fn cache(&self, answer: &Answer) {
        let mut answer = answer.clone();
        // Who waits is news only while there is a connection.
        answer.devices.retain(|d: &Row| d.envelope.is_some());
        if CACHE.load().last.as_ref() == Some(&answer) {
            return;
        }
        let kept = Cached { last: Some(answer) };
        if let Err(e) = CACHE.save(&kept) {
            eprintln!("arakun: could not keep a copy of the keychain: {e}");
        }
    }
}
