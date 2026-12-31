//! Loading the files Arakun keeps its state in without losing one it can't
//! read. A missing file means a fresh start. A file that can't be read or
//! parsed (edited by hand, torn by a crash) is renamed to
//! `<name>.corrupt-<unix time>` before anything can save over it, and the
//! window says so once.
//!
//! A file of a newer Arakun loads without what this build does not know, and
//! the next save writes that back (see [`unread`]). Only one of a newer
//! [`FORMAT`] does not load: it is left as it is, nothing saves over it, and
//! the window says so.
//!
//! [`File`] is the handle a store declares once: where the file is, whether
//! to keep it when it can't be read, and whether it is private. Its `load`,
//! `save`, `save_soon` and `edit` pick the right loader, writer and lock.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

mod unread;

use unread::Unread;

/// The format of the files this build writes, as `version` at the top of
/// each. A file without one (from before versions, or a plain list, which has
/// no room for it) is of format 1.
///
/// Raise it only for a change an older build would read wrong: a field that
/// goes, or gets another meaning. It locks every release before it out of the
/// file, so it takes a new major version (docs/compatibility.md), and then
/// each kind of file needs a number of its own. A new field, a new value and
/// a new kind of item need nothing: older builds keep what they can't read.
/// But they go on without it, so one they must not ignore, such as a stricter
/// sandbox, needs a new format too.
pub const FORMAT: u32 = 1;

const VERSION: &str = "version";

/// What [`File::load`] does with a file it can't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Sets it aside and tells the user: state that must not be lost.
    Yes,
    /// Drops it, and the next save replaces it: a cache, made again.
    Cache,
}

/// A JSON file holding a `T`.
pub struct File<T> {
    where_: Where,
    keep: Keep,
    private: bool,
    kind: PhantomData<fn() -> T>,
}

enum Where {
    Fixed(fn() -> PathBuf),
    At(PathBuf),
}

impl<T> File<T> {
    /// The file at `where_()`, asked again on each use, since the data folder
    /// can change (tests, `arakun dev`). `private` files are written as
    /// `durable::write_private` writes them.
    pub const fn new(where_: fn() -> PathBuf, keep: Keep, private: bool) -> Self {
        File {
            where_: Where::Fixed(where_),
            keep,
            private,
            kind: PhantomData,
        }
    }

    /// The file at `path`: for a file whose name is known only at run time
    /// (one per project), and for tests.
    pub fn at(path: impl Into<PathBuf>, keep: Keep, private: bool) -> Self {
        File {
            where_: Where::At(path.into()),
            keep,
            private,
            kind: PhantomData,
        }
    }

    pub fn path(&self) -> PathBuf {
        match &self.where_ {
            Where::Fixed(where_) => where_(),
            Where::At(path) => path.clone(),
        }
    }
}

impl<T: Serialize + DeserializeOwned + Default> File<T> {
    /// What the file holds; the default when there is none yet or it can't
    /// be read. Never waits for the lock, so the UI thread may call it.
    pub fn load(&self) -> T {
        let path = self.path();
        if self.keep == Keep::Cache {
            return crate::durable::load_json(&path).unwrap_or_default();
        }
        match read(&path) {
            Ok(value) => return value.unwrap_or_default(),
            Err(Problem::Newer) => {
                hold(&path, Held::Newer);
                return T::default();
            }
            Err(Problem::Unreadable(_)) => {}
        }
        // Only under the lock may a read set an unreadable file aside: it
        // must not move the file an `edit` in another process just wrote in
        // its place. A busy lock is not waited for; the one holding it deals
        // with the file.
        match try_lock(&path) {
            Ok(Some(_lock)) => load(&path).unwrap_or_default(),
            Ok(None) => T::default(),
            Err(e) => {
                eprintln!("arakun: reading {} without its lock: {e}", path.display());
                hold(&path, Held::Unreadable);
                T::default()
            }
        }
    }

    /// Writes `value` on the spot.
    pub fn save(&self, value: &T) -> std::io::Result<()> {
        let path = self.path();
        let bytes = to_bytes(value).map_err(std::io::Error::other)?;
        write_checked(&path, &bytes, self.private)
    }

    /// `save` on the background writer, for a save made on the UI thread. A
    /// `load` right after sees it, and a later `save` or `edit` lands after
    /// it, so an older value never replaces a newer one.
    pub fn save_soon(&self, value: &T) -> Saving {
        let path = self.path();
        let bytes = match to_bytes(value) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("arakun: not saving {}: {e}", path.display());
                return Saving::failed();
            }
        };
        // l10n: for the log.
        let what = format!("could not save {}", path.display());
        soon(&path, bytes, what.into(), self.private)
    }

    /// Runs `f` on what the file holds and writes it back when `f` says it
    /// changed, all under the file's lock: another process, or another
    /// handle, editing it at the same time waits, so neither change is lost.
    /// Saves outside `edit` don't take the lock, so a file that more than one
    /// process changes is only changed through `edit`.
    ///
    /// Blocks while the lock is held elsewhere: a caller on the UI thread
    /// runs it on the background executor.
    pub fn edit<R>(&self, f: impl FnOnce(&mut T) -> (bool, R)) -> std::io::Result<R> {
        let path = self.path();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            if self.private {
                crate::durable::create_private_dir(dir)?;
            } else {
                std::fs::create_dir_all(dir)?;
            }
        }
        let lock = open_lock(&path)?;
        lock.lock()?;
        let mut value = match self.keep {
            Keep::Yes => load(&path).unwrap_or_default(),
            Keep::Cache => crate::durable::load_json(&path).unwrap_or_default(),
        };
        let (changed, out) = f(&mut value);
        if changed {
            self.save(&value)?;
        }
        drop(lock);
        Ok(out)
    }
}

/// The file `path`'s edits lock: `<stem>.lock` next to it, the name the
/// memory store's lock had before the handle, so an older Arakun and this one
/// lock the same file.
fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

fn open_lock(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).truncate(false).write(true);
    // Empty, but it may sit with private files.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(lock_path(path))
}

/// `path`'s lock, waited for: for work that is more than an [`File::edit`] of
/// it. Let go of when dropped. Blocking.
pub fn lock(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let lock = open_lock(path)?;
    lock.lock()?;
    Ok(lock)
}

/// `path`'s lock when it is free; `None` while another holds it.
fn try_lock(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let lock = open_lock(path)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// `value` as a stored file: JSON with the [`FORMAT`] at the top. For a
/// struct; a list has no room for the format and goes without.
pub fn to_bytes<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Versioned<'a, T: ?Sized> {
        version: u32,
        #[serde(flatten)]
        value: &'a T,
    }
    serde_json::to_vec_pretty(&Versioned {
        version: FORMAT,
        value,
    })
    .or_else(|_| serde_json::to_vec_pretty(value))
}

/// Whether the file in `bytes` has a format newer than this build knows.
pub fn is_newer(bytes: &[u8]) -> bool {
    serde_json::from_slice(bytes).is_ok_and(|file| has_newer_format(&file))
}

fn has_newer_format(file: &Value) -> bool {
    file.get(VERSION)
        .and_then(Value::as_u64)
        .is_some_and(|version| version > u64::from(FORMAT))
}

/// A file that could not be read, for the window to tell the user about.
#[derive(Clone, Debug, PartialEq)]
pub struct Unreadable {
    pub path: PathBuf,
    pub now: Now,
}

/// What became of a file that could not be read.
#[derive(Clone, Debug, PartialEq)]
pub enum Now {
    /// The old bytes are here now.
    Kept(PathBuf),
    /// They could not be moved: the file is left alone, and nothing saves
    /// over it.
    Stuck,
    /// It is fine, but of a newer [`FORMAT`]: left alone in the same way.
    Newer,
}

/// Why saves skip a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    /// It could not be read and is still in the way.
    Unreadable,
    /// A newer Arakun wrote it.
    Newer,
}

/// The files saves skip.
static BLOCKED: Mutex<Option<HashMap<PathBuf, Held>>> = Mutex::new(None);
/// Set aside since the window last asked.
static REPORTS: Mutex<Vec<Unreadable>> = Mutex::new(Vec::new());
/// What this run could not read of the files it loaded, for the next save.
static UNREAD: Mutex<Option<HashMap<PathBuf, Vec<Unread>>>> = Mutex::new(None);

/// Why [`read`] gave nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// It has a newer [`FORMAT`].
    Newer,
    Unreadable(String),
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // l10n: an error for the log and the server's terminal.
            Problem::Newer => f.write_str("a newer Arakun wrote it; update Arakun to use it"),
            Problem::Unreadable(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Problem {}

/// The JSON in `path`; `None` when there is none yet. What this build does
/// not know in it is left out, and goes back in when `path` is saved. Leaves
/// the file as it is, also when it can't be read: a caller that may save
/// after that uses [`load`].
pub fn read<T: DeserializeOwned + Serialize>(path: &Path) -> Result<Option<T>, Problem> {
    let read = read_known(path);
    if !matches!(read, Ok(Some(_))) {
        // What an earlier read left out went with that file.
        let mut all = UNREAD.lock().unwrap_or_else(|e| e.into_inner());
        all.as_mut().and_then(|all| all.remove(path));
    }
    read
}

fn read_known<T: DeserializeOwned + Serialize>(path: &Path) -> Result<Option<T>, Problem> {
    let bad = |e: &dyn std::fmt::Display| Problem::Unreadable(e.to_string());
    let bytes = match crate::durable::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(bad(&e)),
    };
    let file: Value = serde_json::from_slice(&bytes).map_err(|e| bad(&e))?;
    if has_newer_format(&file) {
        return Err(Problem::Newer);
    }
    let (value, unread) = unread::read(file).map_err(|e| bad(&e))?;
    let mut all = UNREAD.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(HashMap::new);
    if unread.is_empty() {
        all.remove(path);
    } else {
        let count = unread.len();
        if all.insert(path.to_path_buf(), unread).is_none() {
            eprintln!(
                "arakun: {count} values in {} are not known to this version; they stay in it",
                path.display()
            );
        }
    }
    Ok(Some(value))
}

/// [`read`], where a file that could not be read is set aside.
pub fn load<T: DeserializeOwned + Serialize>(path: &Path) -> Option<T> {
    read(path).unwrap_or_else(|problem| {
        turn_away(path, &problem);
        None
    })
}

/// `load` with a parser of its own, for files that skip what they don't know.
pub fn load_with<T>(path: &Path, parse: impl FnOnce(&[u8]) -> Result<T, String>) -> Option<T> {
    let read = match crate::durable::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => Err(Problem::Unreadable(e.to_string())),
        Ok(bytes) if is_newer(&bytes) => Err(Problem::Newer),
        Ok(bytes) => parse(&bytes).map_err(Problem::Unreadable),
    };
    read.map_err(|problem| turn_away(path, &problem)).ok()
}

/// Keeps a file that could not be read from being saved over: one of a newer
/// format where it is, any other set aside.
pub fn turn_away(path: &Path, problem: &Problem) {
    match problem {
        Problem::Newer => hold(path, Held::Newer),
        Problem::Unreadable(why) => reject(path, why, crate::model::unix_now()),
    }
}

/// The text `value` of `key`, at the top of the file in `path`, names a
/// choice this build does not have, so it will write `instead`. The file keeps
/// `value` until that changes.
pub fn keep_choice(path: &Path, key: &str, value: &str, instead: &str) {
    if value == instead {
        return;
    }
    UNREAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(path.to_path_buf())
        .or_default()
        .push(unread::no_choice(key, value, instead));
}

/// Whether [`read`] left out something of `path`, which the file keeps.
pub fn has_unread(path: &Path) -> bool {
    UNREAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|all| all.contains_key(path))
}

/// `bytes`, about to be saved to `path`, with what [`read`] could not read.
fn with_unread<'a>(path: &Path, bytes: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
    let mut all = UNREAD.lock().unwrap_or_else(|e| e.into_inner());
    let Some(unread) = all.as_mut().and_then(|all| all.get_mut(path)) else {
        return bytes.into();
    };
    let Ok(mut file) = serde_json::from_slice(bytes) else {
        return bytes.into();
    };
    unread::put_back(&mut file, unread);
    match serde_json::to_vec_pretty(&file) {
        Ok(mut out) => {
            if bytes.ends_with(b"\n") {
                out.push(b'\n');
            }
            out.into()
        }
        Err(_) => bytes.into(),
    }
}

/// Saves `bytes` to `path` with `durable::write_private`, and in them what
/// [`read`] could not read there. Unless `path` still holds a file that could
/// not be read at all: that one is moved first, or kept and the save fails.
/// Private, since what these files keep (prompts, drafts,
/// session titles, memory) is the user's own text.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_checked(path, bytes, true)
}

fn write_checked(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    if !clear(path, crate::model::unix_now()) {
        return Err(std::io::Error::other(format!(
            // l10n: an I/O error, for the log.
            "not saving {}: it holds data that could not be read",
            path.display()
        )));
    }
    let bytes = with_unread(path, bytes);
    if private {
        crate::durable::write_private(path, &bytes)
    } else {
        crate::durable::write(path, &bytes)
    }
}

/// `write` on the background writer, for saves made in a click handler, where
/// the disk flushes would stall the window. A load right after still sees it.
/// A failure is logged after `what`. Private like `write`.
pub fn write_soon(path: &Path, bytes: Vec<u8>, what: &'static str) {
    // Nobody waits for it: a failure is logged.
    drop(write_soon_saving(path, bytes, what));
}

/// `write_soon` that tells, when it is done, whether it reached the disk, so
/// a control can say a change did not last.
pub fn write_soon_saving(path: &Path, bytes: Vec<u8>, what: &'static str) -> Saving {
    soon(path, bytes, what.into(), true)
}

fn soon(
    path: &Path,
    bytes: Vec<u8>,
    what: std::borrow::Cow<'static, str>,
    private: bool,
) -> Saving {
    if !clear(path, crate::model::unix_now()) {
        eprintln!(
            "arakun: not saving {}: it holds data that could not be read",
            path.display()
        );
        return Saving::failed();
    }
    let bytes = with_unread(path, &bytes).into_owned();
    Saving(Some(crate::durable::write_soon_saving(
        path.to_path_buf(),
        bytes,
        what,
        private,
    )))
}

/// A save on the background writer. Wait on it with [`Saving::saved`], or drop
/// it: the save goes on, and a failure is logged either way.
pub struct Saving(Option<futures::channel::oneshot::Receiver<bool>>);

impl Saving {
    /// Nothing to write, so nothing can fail.
    pub fn done() -> Saving {
        Saving(None)
    }

    /// A save that failed before it was queued.
    pub fn failed() -> Saving {
        // The sender is dropped here, so the wait ends with `false`.
        let (_, saved) = futures::channel::oneshot::channel();
        Saving(Some(saved))
    }

    /// Whether the change reached the disk.
    pub async fn saved(self) -> bool {
        match self.0 {
            None => true,
            Some(saved) => saved.await.unwrap_or(false),
        }
    }
}

/// The files set aside since the last call.
pub fn take_reports() -> Vec<Unreadable> {
    std::mem::take(&mut *REPORTS.lock().unwrap_or_else(|e| e.into_inner()))
}

fn reject(path: &Path, why: &str, now: u64) {
    eprintln!("arakun: could not read {}: {why}", path.display());
    match set_aside(path, now) {
        Some(kept) => report(path, Now::Kept(kept)),
        None => hold(path, Held::Unreadable),
    }
}

/// Leaves a file where it is, and keeps saves off it: an unreadable one until
/// it can be moved, a newer one until it is gone.
fn hold(path: &Path, why: Held) {
    // A file that stays stuck is read again on every refresh (the memory
    // list): say so once, not each time.
    let new = BLOCKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(path.to_path_buf(), why)
        != Some(why);
    if new {
        let now = match why {
            Held::Unreadable => Now::Stuck,
            Held::Newer => {
                eprintln!(
                    "arakun: leaving {} alone: {}",
                    path.display(),
                    Problem::Newer
                );
                Now::Newer
            }
        };
        report(path, now);
    }
}

fn report(path: &Path, now: Now) {
    REPORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Unreadable {
            path: path.to_path_buf(),
            now,
        });
}

/// Whether `path` may be written: true unless a file that could not be read
/// is still there and can't be moved yet, or one of a newer format is.
fn clear(path: &Path, now: u64) -> bool {
    let mut blocked = BLOCKED.lock().unwrap_or_else(|e| e.into_inner());
    let Some((held, why)) = blocked
        .as_mut()
        .and_then(|held| held.get(path).copied().map(|why| (held, why)))
    else {
        return true;
    };
    let free = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        // Someone may have put an older copy back meanwhile.
        _ if why == Held::Newer => std::fs::read(path).is_ok_and(|b| !is_newer(&b)),
        _ => match set_aside(path, now) {
            Some(kept) => {
                report(path, Now::Kept(kept));
                true
            }
            None => false,
        },
    };
    if free {
        held.remove(path);
    }
    free
}

/// How many `.corrupt-<time>-<n>` names `set_aside` tries in one second.
pub const ASIDE_NAMES: usize = 100;

/// Renames the file out of the way so the next save can't overwrite it, and
/// says where it went. `None` when it is still there.
pub fn set_aside(path: &Path, now: u64) -> Option<PathBuf> {
    // A rename replaces a file already at the new name: take a free one, so
    // a file set aside earlier in the same second is not lost either.
    let kept = (0..ASIDE_NAMES)
        .map(|n| {
            let mut name = path.as_os_str().to_owned();
            name.push(format!(".corrupt-{now}"));
            if n > 0 {
                name.push(format!("-{n}"));
            }
            PathBuf::from(name)
        })
        .find(|p| std::fs::symlink_metadata(p).is_err());
    let Some(kept) = kept else {
        eprintln!(
            "arakun: could not set {} aside: no free name",
            path.display()
        );
        return None;
    };
    match std::fs::rename(path, &kept) {
        Ok(()) => {
            eprintln!("arakun: kept the old file as {}", kept.display());
            Some(kept)
        }
        Err(e) => {
            eprintln!("arakun: could not set {} aside: {e}", path.display());
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An empty directory of its own, also for the stores' tests.
    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-stored-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What the one copy of `path` set aside holds; `None` without one.
    pub(crate) fn kept(path: &Path) -> Option<String> {
        let name = format!("{}.corrupt-", path.file_name()?.to_string_lossy());
        let copies: Vec<PathBuf> = std::fs::read_dir(path.parent()?)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(&name))
            })
            .collect();
        match copies.as_slice() {
            [one] => std::fs::read_to_string(one).ok(),
            _ => None,
        }
    }

    /// Loads the file called `name` of each release kept in
    /// `core/fixtures/stored`, saves it with `save`, and checks that nothing
    /// of it was lost on the way.
    pub(crate) fn every_release(name: &str, save: impl Fn(&Path)) {
        let releases = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/stored");
        let mut found = 0;
        for release in std::fs::read_dir(releases).unwrap().flatten() {
            let Ok(old) = std::fs::read(release.path().join(name)) else {
                continue;
            };
            found += 1;
            let dir = scratch(&format!("release-{name}"));
            let path = dir.join(name);
            std::fs::write(&path, &old).unwrap();
            save(&path);
            crate::durable::flush();
            let now = std::fs::read(&path).unwrap();
            let json = |bytes: &[u8]| serde_json::from_slice(bytes).unwrap();
            assert_holds(
                &json(&now),
                &json(&old),
                &format!("{:?} {name}", release.file_name()),
            );
            assert_eq!(kept(&path), None, "{name} was set aside");
            let _ = std::fs::remove_dir_all(dir);
        }
        assert!(found > 0, "no release has a {name}");
    }

    /// [`every_release`], for a file that is read and written as a `T`.
    pub(crate) fn every_release_as<T>(name: &str)
    where
        T: serde::de::DeserializeOwned + serde::Serialize,
    {
        every_release(name, |path| {
            let file: T = super::read(path).unwrap().unwrap();
            assert!(
                !super::has_unread(path),
                "{name} holds what this build does not know"
            );
            super::write(path, &super::to_bytes(&file).unwrap()).unwrap();
        });
    }

    /// Every value in `old` is in `now`, which may hold more fields.
    fn assert_holds(now: &serde_json::Value, old: &serde_json::Value, at: &str) {
        use serde_json::Value;
        match (now, old) {
            (Value::Object(now), Value::Object(old)) => {
                for (key, value) in old {
                    let at = format!("{at}.{key}");
                    let Some(now) = now.get(key) else {
                        panic!("{at} is gone");
                    };
                    assert_holds(now, value, &at);
                }
            }
            (Value::Array(now), Value::Array(old)) => {
                assert_eq!(now.len(), old.len(), "{at}");
                for (i, (now, old)) in now.iter().zip(old).enumerate() {
                    assert_holds(now, old, &format!("{at}[{i}]"));
                }
            }
            _ => assert_eq!(now, old, "{at}"),
        }
    }

    fn reports_for(path: &Path) -> Vec<Unreadable> {
        // Other tests report their own files in parallel: keep this one's.
        let mut all = REPORTS.lock().unwrap_or_else(|e| e.into_inner());
        let (mine, rest) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|r| r.path == path);
        *all = rest;
        mine
    }

    #[test]
    fn a_missing_file_starts_fresh_and_is_not_reported() {
        let dir = scratch("missing");
        let path = dir.join("state.json");
        assert_eq!(load::<Vec<u32>>(&path), None);
        assert!(reports_for(&path).is_empty());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_parses_is_read() {
        let dir = scratch("good");
        let path = dir.join("state.json");
        std::fs::write(&path, "[1,2]").unwrap();
        assert_eq!(load::<Vec<u32>>(&path), Some(vec![1, 2]));
        assert!(reports_for(&path).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_file_is_set_aside_and_survives_the_next_save() {
        let dir = scratch("bad");
        let path = dir.join("state.json");
        std::fs::write(&path, "[1,").unwrap();
        assert_eq!(load::<Vec<u32>>(&path), None);
        write(&path, b"[]").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
        let reports = reports_for(&path);
        assert_eq!(reports.len(), 1);
        let Now::Kept(kept) = reports[0].now.clone() else {
            panic!("not kept: {reports:?}");
        };
        assert!(kept.to_string_lossy().contains("state.json.corrupt-"));
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "[1,");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn saves_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = scratch("private");
        let (now, soon) = (dir.join("history.json"), dir.join("pins.json"));
        write(&now, b"[]").unwrap();
        write_soon(&soon, b"[]".to_vec(), "test");
        crate::durable::flush();
        assert_eq!(mode(&now), 0o600);
        assert_eq!(mode(&soon), 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn setting_aside_keeps_an_earlier_copy() {
        let dir = scratch("twice");
        let path = dir.join("state.json");
        std::fs::write(dir.join("state.json.corrupt-42"), "first").unwrap();
        std::fs::write(&path, "second").unwrap();
        assert_eq!(
            set_aside(&path, 42),
            Some(dir.join("state.json.corrupt-42-1"))
        );
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(read("state.json.corrupt-42"), "first");
        assert_eq!(read("state.json.corrupt-42-1"), "second");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_could_not_be_moved_is_not_overwritten() {
        let dir = scratch("stuck");
        let path = dir.join("state.json");
        std::fs::write(&path, "torn").unwrap();
        // Every name it could be moved to is taken.
        let aside = |n: usize| match n {
            0 => dir.join("state.json.corrupt-42"),
            n => dir.join(format!("state.json.corrupt-42-{n}")),
        };
        for n in 0..ASIDE_NAMES {
            std::fs::write(aside(n), "older").unwrap();
        }
        reject(&path, "test", 42);
        // Read again while still stuck: told once.
        reject(&path, "test", 42);
        assert!(!clear(&path, 42));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "torn");
        assert_eq!(
            reports_for(&path),
            vec![Unreadable {
                path: path.clone(),
                now: Now::Stuck
            }]
        );
        // Once a name is free, the next save moves it and then writes.
        std::fs::remove_file(aside(7)).unwrap();
        assert!(clear(&path, 42));
        assert_eq!(std::fs::read_to_string(aside(7)).unwrap(), "torn");
        assert_eq!(reports_for(&path)[0].now, Now::Kept(aside(7)));
        assert!(clear(&path, 42));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_kept_file_that_cannot_be_read_is_set_aside_and_reported() {
        let dir = scratch("handle-kept");
        let path = dir.join("state.json");
        std::fs::write(&path, "[1,").unwrap();
        let file = File::<Vec<u32>>::at(&path, Keep::Yes, true);
        assert_eq!(file.load(), Vec::<u32>::new());
        file.save(&vec![3]).unwrap();
        assert_eq!(file.load(), vec![3]);
        assert_eq!(kept(&path).as_deref(), Some("[1,"));
        let reports = reports_for(&path);
        assert_eq!(reports.len(), 1);
        assert!(matches!(reports[0].now, Now::Kept(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_a_newer_arakun_wrote_survives_a_save() {
        let dir = scratch("unread");
        let path = dir.join("list.json");
        std::fs::write(&path, "[1,\"two\"]").unwrap();
        let file = File::<Vec<u32>>::at(&path, Keep::Yes, true);
        assert_eq!(file.load(), vec![1]);
        file.edit(|list| {
            list.push(3);
            (true, ())
        })
        .unwrap();
        let on_disk = || serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(on_disk(), serde_json::json!([1, 3, "two"]));
        // Read again, it is still there after a save in the background.
        assert_eq!(file.load(), vec![1, 3]);
        drop(file.save_soon(&vec![4]));
        crate::durable::flush();
        assert_eq!(on_disk(), serde_json::json!([4, "two"]));
        assert!(reports_for(&path).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[derive(Debug, Default, PartialEq, Serialize, serde::Deserialize)]
    struct Note {
        #[serde(default)]
        text: String,
        #[serde(default)]
        size: f32,
    }

    #[test]
    fn a_save_writes_the_format() {
        let dir = scratch("format");
        let path = dir.join("note.json");
        let file = File::<Note>::at(&path, Keep::Yes, true);
        let note = Note {
            text: "a".into(),
            size: 0.3,
        };
        file.save(&note).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\n  \"version\": 1,\n  \"text\": \"a\",\n  \"size\": 0.3\n}"
        );
        assert_eq!(file.load(), note);
        assert_eq!(to_bytes(&[1]).unwrap(), b"[\n  1\n]");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_deleted_file_starts_over() {
        let dir = scratch("deleted");
        let path = dir.join("note.json");
        std::fs::write(&path, r#"{"text": "a", "mood": "calm"}"#).unwrap();
        let file = File::<Note>::at(&path, Keep::Yes, true);
        file.load();
        assert!(has_unread(&path));
        std::fs::remove_file(&path).unwrap();
        file.save(&file.load()).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("mood"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_of_a_newer_format_is_left_alone() {
        let dir = scratch("newer-format");
        let path = dir.join("note.json");
        let newer = r#"{"version": 2, "text": {"moved": true}}"#;
        std::fs::write(&path, newer).unwrap();
        let file = File::<Note>::at(&path, Keep::Yes, true);
        // Read by its handle, by path and with a parser of its own.
        assert_eq!(file.load(), Note::default());
        assert_eq!(load::<Note>(&path), None);
        assert_eq!(load_with(&path, |_| Ok(())), None);
        assert!(file.save(&Note::default()).is_err());
        assert!(!futures::executor::block_on(
            file.save_soon(&Note::default()).saved()
        ));
        assert!(file.edit(|_| (true, ())).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert_eq!(kept(&path), None);
        // Told once.
        let reports = reports_for(&path);
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].now, Now::Newer);
        // An older copy put back is used again.
        std::fs::write(&path, r#"{"text": "old"}"#).unwrap();
        file.save(&Note::default()).unwrap();
        assert_eq!(file.load(), Note::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cache_that_cannot_be_read_is_dropped() {
        let dir = scratch("handle-cache");
        let path = dir.join("cache.json");
        std::fs::write(&path, "{torn").unwrap();
        let file = File::<Vec<u32>>::at(&path, Keep::Cache, false);
        assert_eq!(file.load(), Vec::<u32>::new());
        file.save(&vec![1]).unwrap();
        assert_eq!(file.load(), vec![1]);
        assert_eq!(kept(&path), None);
        assert!(reports_for(&path).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_newer_save_is_never_overwritten_by_an_older_one() {
        let dir = scratch("handle-newest");
        let file = File::<u32>::at(dir.join("n.json"), Keep::Yes, true);
        // Queued, then on the spot: the queued one must not land after.
        drop(file.save_soon(&1));
        file.save(&2).unwrap();
        crate::durable::flush();
        assert_eq!(file.load(), 2);
        // Queued twice: the last one is what stays, and is seen at once.
        drop(file.save_soon(&3));
        drop(file.save_soon(&4));
        assert_eq!(file.load(), 4);
        // An edit starts from the queued value and lands after it.
        file.edit(|n| {
            *n += 1;
            (true, ())
        })
        .unwrap();
        crate::durable::flush();
        assert_eq!(file.load(), 5);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn two_handles_editing_at_once_lose_nothing() {
        let dir = scratch("handle-edits");
        let path = dir.join("count.json");
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || {
                    // Each thread its own handle, so its own lock file handle.
                    let file = File::<u32>::at(path, Keep::Yes, true);
                    for _ in 0..25 {
                        file.edit(|n| {
                            let seen = *n;
                            // Widen the window between the read and the write.
                            std::thread::yield_now();
                            *n = seen + 1;
                            (true, ())
                        })
                        .unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(File::<u32>::at(&path, Keep::Yes, true).load(), 100);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_edit_that_changes_nothing_writes_nothing() {
        let dir = scratch("handle-unchanged");
        let path = dir.join("n.json");
        let file = File::<u32>::at(&path, Keep::Yes, true);
        assert_eq!(file.edit(|n| (false, *n)).unwrap(), 0);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_read_while_the_file_is_locked_neither_waits_nor_moves_it() {
        let dir = scratch("handle-locked");
        let path = dir.join("p.json");
        std::fs::write(&path, "{torn").unwrap();
        let held = open_lock(&path).unwrap();
        held.lock().unwrap();
        assert_eq!(
            File::<Vec<u32>>::at(&path, Keep::Yes, true).load(),
            Vec::<u32>::new()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{torn");
        drop(held);
        let _ = std::fs::remove_dir_all(dir);
    }
}
