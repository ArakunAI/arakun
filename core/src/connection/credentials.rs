//! Where service sign-ins are kept. Who signed in goes in the service's
//! `sessions.json`; the secret goes to [`secret_store`](crate::secret_store)
//! under `<service>:<id>`. A file from before the keyring held its secrets
//! still has them, until [`move_to_keyring`] moves them.

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// One sign-in in a sessions file.
pub trait Entry: Clone + Serialize + DeserializeOwned {
    /// What tells it apart: the same person signing in again replaces it.
    fn id(&self) -> &str;

    /// What the person is told when the file could not be saved.
    fn not_saved(error: String) -> String;
}

/// A sessions file as it is on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct List<T> {
    pub sessions: Vec<T>,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        List {
            sessions: Vec::new(),
        }
    }
}

impl<T: Entry> List<T> {
    /// The sessions in `file`; none when there is no file or it doesn't parse.
    pub fn read_from(file: &Path) -> Self {
        crate::durable::load_json(file).unwrap_or_default()
    }

    /// Writes the file, readable only by this user.
    pub fn write_to(&self, file: &Path) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::durable::write_private(file, &json).map_err(|e| T::not_saved(e.to_string()))
    }

    /// Adds `s`, or replaces the session with its id.
    pub fn upsert(&mut self, s: T) {
        match self.sessions.iter_mut().find(|o| o.id() == s.id()) {
            Some(o) => *o = s,
            None => self.sessions.push(s),
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.sessions.len();
        self.sessions.retain(|s| s.id() != id);
        self.sessions.len() != before
    }

    pub fn has(&self, id: &str) -> bool {
        self.sessions.iter().any(|s| s.id() == id)
    }
}

/// A service's sign-ins: its sessions file, one writer at a time, and its
/// secrets in the keyring.
pub struct Sessions<T> {
    service: &'static str,
    label: &'static str,
    file: fn() -> PathBuf,
    lock: Mutex<()>,
    entry: PhantomData<fn() -> T>,
}

impl<T: Entry> Sessions<T> {
    /// `service` starts each keyring account name, `label` is what the
    /// keyring's own app shows, `file` is where the sessions file is.
    pub const fn new(service: &'static str, label: &'static str, file: fn() -> PathBuf) -> Self {
        Sessions {
            service,
            label,
            file,
            lock: Mutex::new(()),
            entry: PhantomData,
        }
    }

    /// The file, held until the guard drops: sign-ins save from background
    /// threads.
    pub fn lock(&self) -> Held<'_, T> {
        Held {
            file: (self.file)(),
            _guard: self.lock.lock().unwrap_or_else(|e| e.into_inner()),
            entry: PhantomData,
        }
    }

    /// The saved sessions, read without the lock: the UI thread reads them,
    /// and a writer may be waiting for the keyring.
    pub fn list(&self) -> Vec<T> {
        List::read_from(&(self.file)()).sessions
    }

    /// The keyring entry of the session `id`. Not per test Arakun: the
    /// sessions file it goes with is shared too.
    pub fn account(&self, id: &str) -> String {
        format!("{}:{id}", self.service)
    }

    /// The secret of the session `id`. Not on the UI thread: the keyring may
    /// wait for the person to unlock it.
    pub fn secret(&self, id: &str) -> Result<Option<String>, String> {
        crate::secret_store::get(&self.account(id))
    }

    pub fn keep_secret(&self, id: &str, secret: &str) -> Result<(), String> {
        crate::secret_store::set(&self.account(id), self.label, secret)
    }

    pub fn forget_secret(&self, id: &str) {
        crate::secret_store::forget(&self.account(id))
    }

    /// Forgets the secret of `id` on a thread of its own, as the keyring may
    /// wait to be unlocked, unless `id` signed in again meanwhile: that
    /// secret is the new one.
    pub fn forget_when_gone(&'static self, id: &str) {
        let id = id.to_string();
        std::thread::spawn(move || {
            let held = self.lock();
            if !held.read().has(&id) {
                self.forget_secret(&id);
            }
        });
    }
}

/// The sessions file while one writer holds it.
pub struct Held<'a, T> {
    file: PathBuf,
    _guard: MutexGuard<'a, ()>,
    entry: PhantomData<fn() -> T>,
}

impl<T: Entry> Held<'_, T> {
    pub fn read(&self) -> List<T> {
        List::read_from(&self.file)
    }

    pub fn write(&self, list: &List<T>) -> Result<(), String> {
        list.write_to(&self.file)
    }
}

/// Moves a secret a file still holds to the keyring: `keep` puts it there,
/// then `strip` takes it out of the file. When the keyring refuses, `strip`
/// is not called, so the file keeps the secret and it is still used. `what`
/// names the secret in the log.
pub fn move_to_keyring<R>(
    what: &str,
    keep: impl FnOnce() -> Result<(), String>,
    strip: impl FnOnce() -> R,
) -> Result<R, String> {
    if let Err(e) = keep() {
        eprintln!("arakun: could not move {what} to the keyring: {e}");
        return Err(e);
    }
    Ok(strip())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Sign {
        id: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        key: String,
    }

    impl Entry for Sign {
        fn id(&self) -> &str {
            &self.id
        }

        fn not_saved(error: String) -> String {
            format!("not saved: {error}")
        }
    }

    fn sign(id: &str, key: &str) -> Sign {
        Sign {
            id: id.into(),
            key: key.into(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arakun-credentials-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("sessions.json")
    }

    fn file() -> PathBuf {
        std::env::temp_dir()
            .join(format!("arakun-credentials-held-{}", std::process::id()))
            .join("sessions.json")
    }

    static SESSIONS: Sessions<Sign> = Sessions::new("demo", "arakun: Demo key", file);

    #[test]
    fn a_session_signing_in_again_replaces_only_its_own() {
        let mut list = List::default();
        list.upsert(sign("a", "1"));
        list.upsert(sign("b", "2"));
        list.upsert(sign("a", "3"));
        assert_eq!(list.sessions, vec![sign("a", "3"), sign("b", "2")]);
        assert!(list.has("b"));
        assert!(list.remove("b"));
        assert!(!list.remove("b"));
        assert!(!list.has("b"));
    }

    #[test]
    fn the_file_round_trips_and_is_private() {
        let file = scratch("round");
        let mut list = List::default();
        list.upsert(sign("a", ""));
        list.upsert(sign("b", "in-file"));
        list.write_to(&file).unwrap();
        assert_eq!(List::<Sign>::read_from(&file), list);
        let json: serde_json::Value = crate::durable::load_json(&file).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"sessions": [{"id": "a"}, {"id": "b", "key": "in-file"}]})
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn no_file_or_a_broken_one_is_no_sessions() {
        let file = scratch("broken");
        assert_eq!(List::<Sign>::read_from(&file), List::default());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{not json").unwrap();
        assert_eq!(List::<Sign>::read_from(&file), List::default());
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn a_held_file_reads_what_it_wrote() {
        let held = SESSIONS.lock();
        let mut list = held.read();
        list.upsert(sign("a", ""));
        held.write(&list).unwrap();
        assert_eq!(held.read(), list);
        drop(held);
        assert_eq!(SESSIONS.list(), vec![sign("a", "")]);
        let _ = std::fs::remove_dir_all(file().parent().unwrap());
    }

    #[test]
    fn the_keyring_entry_is_named_by_service_and_id() {
        assert_eq!(SESSIONS.account("w1#u1"), "demo:w1#u1");
    }

    /// A sessions file and a keyring in memory, and the one move every
    /// service makes: keep the key, then take it out of the file.
    struct Fake {
        file: RefCell<List<Sign>>,
        ring: RefCell<HashMap<String, String>>,
        refuse: bool,
        sets: Cell<usize>,
    }

    impl Fake {
        fn new(refuse: bool) -> Self {
            let mut file = List::default();
            file.upsert(sign("a", "plain"));
            Fake {
                file: RefCell::new(file),
                ring: RefCell::default(),
                refuse,
                sets: Cell::new(0),
            }
        }

        /// The key session `a` signs with, moved first when the file has it.
        fn key(&self) -> Option<String> {
            let in_file = self.file.borrow().sessions[0].key.clone();
            if in_file.is_empty() {
                return self.ring.borrow().get("demo:a").cloned();
            }
            let _ = move_to_keyring(
                "the demo key",
                || {
                    self.sets.set(self.sets.get() + 1);
                    if self.refuse {
                        return Err("locked".into());
                    }
                    self.ring
                        .borrow_mut()
                        .insert("demo:a".into(), in_file.clone());
                    Ok(())
                },
                || self.file.borrow_mut().sessions[0].key.clear(),
            );
            Some(in_file)
        }
    }

    #[test]
    fn a_plaintext_secret_moves_to_the_keyring_once() {
        let fake = Fake::new(false);
        assert_eq!(fake.key().as_deref(), Some("plain"));
        assert_eq!(fake.key().as_deref(), Some("plain"));
        assert_eq!(fake.key().as_deref(), Some("plain"));
        assert_eq!(fake.sets.get(), 1, "moved once");
        assert_eq!(fake.file.borrow().sessions[0], sign("a", ""));
        assert_eq!(fake.ring.borrow()["demo:a"], "plain");
    }

    #[test]
    fn a_refused_secret_stays_in_the_file_and_is_still_used() {
        let fake = Fake::new(true);
        assert_eq!(fake.key().as_deref(), Some("plain"));
        assert_eq!(fake.file.borrow().sessions[0], sign("a", "plain"));
        assert!(fake.ring.borrow().is_empty());
        let moved = move_to_keyring("x", || Err("locked".into()), || "stripped");
        assert_eq!(moved, Err("locked".into()));
        assert_eq!(
            move_to_keyring("x", || Ok(()), || "stripped"),
            Ok("stripped")
        );
    }
}
