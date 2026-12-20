//! The account session for `arakun canvas`, read once for many runs.
//!
//! Every run used to open its own Secret Service session. Eight at once (`xargs -P 8
//! arakun canvas shot`) made gnome-keyring-daemon abort, and it came back locked, so
//! every later run hung on the keyring with no word. Now the runs take turns on a file
//! lock, the first one reads the keyring and leaves the session in a private file for a
//! few minutes, and a read that does not answer in time fails with a plain message.
//!
//! The cache is a file with mode 0600 in a folder with mode 0700 under
//! `$XDG_RUNTIME_DIR`: per user, in memory (tmpfs) and gone at logout. Where there is no
//! such folder (macOS, Windows) there is no cache and no lock, and only the timeout
//! applies.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use super::client::Error;

/// How long a cached session is used before the keyring is asked again.
const CACHE_TTL: Duration = Duration::from_secs(600);
/// How long the keyring gets to answer. A locked one waits for a prompt nobody sees.
const KEYRING_TIMEOUT: Duration = Duration::from_secs(8);
/// After a read failed, runs fail at once for this long instead of each waiting.
const FAILURE_MEMORY: Duration = Duration::from_secs(2);

/// The file of ids runs learned, and how long it lasts unused. Ids don't change, so this
/// only bounds what a forgotten folder keeps.
const KNOWN: &str = "known";
const KNOWN_TTL: Duration = Duration::from_secs(24 * 3600);

const LOCKED: &str = "the keyring is locked; unlock it and try again"; // l10n: terminal output, English like the CLI's other errors

/// Where the cache lives and how long things wait. Tests use their own.
pub struct Store {
    dir: Option<PathBuf>,
    ttl: Duration,
    timeout: Duration,
    memory: Duration,
}

impl Store {
    pub fn user() -> Store {
        Store {
            dir: runtime_dir(),
            ttl: CACHE_TTL,
            timeout: KEYRING_TIMEOUT,
            memory: FAILURE_MEMORY,
        }
    }

    /// The session: the cache's, or what `read` finds in the keyring. `read` runs on its
    /// own thread, alone among the runs that share the folder.
    pub fn get<F>(&self, read: F) -> Result<Option<String>, Error>
    where
        F: FnOnce() -> Result<Option<String>, String> + Send + 'static,
    {
        let Some(dir) = &self.dir else {
            return self.read_in_time(read);
        };
        if let Some(s) = fresh(&dir.join("session"), self.ttl) {
            return Ok(Some(s));
        }
        // The one that holds the lock reads; the rest wait, then find its answer.
        let _lock = self.lock(dir)?;
        if let Some(s) = fresh(&dir.join("session"), self.ttl) {
            return Ok(Some(s));
        }
        if age(&dir.join("failed")).is_some_and(|a| a < self.memory) {
            return Err(Error::KeyringLocked(LOCKED.into()));
        }
        match self.read_in_time(read) {
            Ok(Some(s)) => {
                let _ = remove(&dir.join("failed"));
                // Not being able to cache is not an error: the next run asks again.
                let _ = write_private(&dir.join("session"), &s);
                Ok(Some(s))
            }
            other => {
                if matches!(other, Err(Error::KeyringLocked(_))) {
                    let _ = write_private(&dir.join("failed"), "");
                }
                other
            }
        }
    }

    /// Drops the cached session, after the server refused it or the app signed out, and
    /// what runs learned with it.
    pub fn forget(&self) {
        if let Some(dir) = &self.dir {
            let _ = remove(&dir.join("session"));
            let _ = remove(&dir.join(KNOWN));
        }
    }

    /// What runs learned about the server's ids (`cli::known`), unless nothing was
    /// learned for a day (the age is the last write's).
    pub fn known(&self) -> Option<String> {
        fresh(&self.dir.as_ref()?.join(KNOWN), KNOWN_TTL)
    }

    /// Rewrites what runs learned from what is there now, holding the lock, so runs side
    /// by side don't undo each other's changes. `change` gets the current text and
    /// returns the new one.
    pub fn update_known(&self, change: impl FnOnce(Option<String>) -> String) {
        let Some(dir) = &self.dir else {
            return;
        };
        // Like the session: a run that can't write it asks the server again next time.
        let Ok(_lock) = self.lock(dir) else {
            return;
        };
        let text = change(fresh(&dir.join(KNOWN), KNOWN_TTL));
        let _ = write_private(&dir.join(KNOWN), &text);
    }

    fn read_in_time<F>(&self, read: F) -> Result<Option<String>, Error>
    where
        F: FnOnce() -> Result<Option<String>, String> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read());
        });
        match rx.recv_timeout(self.timeout) {
            Ok(found) => found.map_err(Error::Keyring),
            Err(_) => Err(Error::KeyringLocked(LOCKED.into())),
        }
    }

    /// Takes the lock, waiting no longer than a read may take and a little more, so a
    /// run behind a stuck one fails with the same message instead of hanging.
    fn lock(&self, dir: &Path) -> Result<File, Error> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))
            .map_err(|e| Error::Keyring(format!("{} ({e})", dir.display())))?;
        let until = Instant::now() + self.timeout + Duration::from_secs(2);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(fs::TryLockError::WouldBlock) => {
                    return Err(Error::KeyringLocked(LOCKED.into()));
                }
                Err(fs::TryLockError::Error(e)) => {
                    return Err(Error::Keyring(format!("{} ({e})", dir.display())));
                }
            }
        }
    }
}

#[cfg(unix)]
fn runtime_dir() -> Option<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let base = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty())?);
    let dir = base.join("arakun-canvas");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .ok()?;
    Some(dir)
}

#[cfg(not(unix))]
fn runtime_dir() -> Option<PathBuf> {
    None
}

fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    // A clock that went back counts as new, not as a year old.
    Some(
        SystemTime::now()
            .duration_since(modified)
            .unwrap_or_default(),
    )
}

fn fresh(path: &Path, ttl: Duration) -> Option<String> {
    if age(path)? >= ttl {
        return None;
    }
    let s = fs::read_to_string(path).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Writes through a temp file and a rename, so a reader never sees half a session.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn store(name: &str) -> (Store, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("arakun-session-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let s = Store {
            dir: Some(dir.clone()),
            ttl: Duration::from_secs(60),
            timeout: Duration::from_millis(300),
            memory: Duration::from_secs(60),
        };
        (s, dir)
    }

    #[test]
    fn the_second_run_reads_the_cache_not_the_keyring() {
        let (s, dir) = store("cache");
        let calls = Arc::new(AtomicUsize::new(0));
        for _ in 0..3 {
            let c = calls.clone();
            let got = s.get(move || {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(Some("tok".into()))
            });
            assert_eq!(got, Ok(Some("tok".into())));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn parallel_runs_ask_the_keyring_once() {
        let (s, dir) = store("parallel");
        let s = Arc::new(s);
        let calls = Arc::new(AtomicUsize::new(0));
        let runs: Vec<_> = (0..8)
            .map(|_| {
                let (s, c) = (s.clone(), calls.clone());
                std::thread::spawn(move || {
                    s.get(move || {
                        c.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(60));
                        Ok(Some("tok".into()))
                    })
                })
            })
            .collect();
        for r in runs {
            assert_eq!(r.join().unwrap(), Ok(Some("tok".into())));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_old_cache_is_read_again_and_forget_drops_it() {
        let (mut s, dir) = store("expiry");
        assert_eq!(s.get(|| Ok(Some("old".into()))), Ok(Some("old".into())));
        s.ttl = Duration::ZERO;
        assert_eq!(s.get(|| Ok(Some("new".into()))), Ok(Some("new".into())));
        s.ttl = Duration::from_secs(60);
        s.update_known(|old| {
            assert_eq!(old, None);
            "{}".into()
        });
        assert_eq!(s.known().as_deref(), Some("{}"));
        s.forget();
        assert!(!dir.join("session").exists());
        assert_eq!(s.known(), None);
        assert_eq!(s.get(|| Ok(Some("again".into()))), Ok(Some("again".into())));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_signed_out_keyring_is_not_cached() {
        let (s, dir) = store("signed-out");
        assert_eq!(s.get(|| Ok(None)), Ok(None));
        assert!(!dir.join("session").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_keyring_that_does_not_answer_fails_fast_with_a_clear_error() {
        let (s, dir) = store("timeout");
        let started = Instant::now();
        let got = s.get(|| {
            std::thread::sleep(Duration::from_secs(5));
            Ok(Some("late".into()))
        });
        assert!(started.elapsed() < Duration::from_secs(2));
        let Err(e) = got else { panic!("no error") };
        assert_eq!(
            e.to_string(),
            "the keyring is locked; unlock it and try again"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn after_a_timeout_the_next_runs_fail_at_once_without_asking_again() {
        let (s, dir) = store("memory");
        let _ = s.get(|| {
            std::thread::sleep(Duration::from_secs(5));
            Ok(None)
        });
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let started = Instant::now();
        let got = s.get(move || {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(Some("x".into()))
        });
        assert!(matches!(got, Err(Error::KeyringLocked(_))));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(started.elapsed() < Duration::from_millis(200));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_run_behind_a_stuck_one_gives_up_instead_of_hanging() {
        let (mut s, dir) = store("lock");
        s.timeout = Duration::from_millis(50);
        let held = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))
            .unwrap();
        held.lock().unwrap();
        let got = s.get(|| Ok(Some("x".into())));
        assert!(matches!(got, Err(Error::KeyringLocked(_))));
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_cache_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let (s, dir) = store("mode");
        s.get(|| Ok(Some("tok".into()))).unwrap();
        let mode = fs::metadata(dir.join("session"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_keyring_error_passes_through() {
        let (s, dir) = store("error");
        assert_eq!(
            s.get(|| Err("no bus".into())),
            Err(Error::Keyring("no bus".into()))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn without_a_folder_it_still_has_the_timeout() {
        let s = Store {
            dir: None,
            ttl: Duration::from_secs(60),
            timeout: Duration::from_millis(50),
            memory: Duration::ZERO,
        };
        assert_eq!(s.get(|| Ok(Some("t".into()))), Ok(Some("t".into())));
        let got = s.get(|| {
            std::thread::sleep(Duration::from_secs(2));
            Ok(None)
        });
        assert!(matches!(got, Err(Error::KeyringLocked(_))));
    }
}
