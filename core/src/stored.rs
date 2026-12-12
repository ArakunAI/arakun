//! Loading the files Arakun keeps its state in without losing one it can't
//! read. A missing file means a fresh start. A file that can't be read or
//! parsed (from a newer Arakun, edited by hand, torn by a crash) is renamed to
//! `<name>.corrupt-<unix time>` before anything can save over it, and the
//! window says so once.
//!
//! [`File`] is the handle a store declares once: where the file is, whether
//! to keep it when it can't be read, and whether it is private. Its `load`,
//! `save`, `save_soon` and `edit` pick the right loader, writer and lock.

use std::collections::HashSet;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde::de::DeserializeOwned;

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
        match crate::durable::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
            Ok(bytes) => {
                if let Ok(value) = serde_json::from_slice(&bytes) {
                    return value;
                }
            }
            Err(_) => {}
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
                hold(&path);
                T::default()
            }
        }
    }

    /// Writes `value` on the spot.
    pub fn save(&self, value: &T) -> std::io::Result<()> {
        let path = self.path();
        let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
        write_checked(&path, &bytes, self.private)
    }

    /// `save` on the background writer, for a save made on the UI thread. A
    /// `load` right after sees it, and a later `save` or `edit` lands after
    /// it, so an older value never replaces a newer one.
    pub fn save_soon(&self, value: &T) -> Saving {
        let path = self.path();
        let bytes = match serde_json::to_vec_pretty(value) {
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

/// `path`'s lock when it is free; `None` while another holds it.
fn try_lock(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let lock = open_lock(path)?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// A file that could not be read, for the window to tell the user about.
#[derive(Clone, Debug, PartialEq)]
pub struct Unreadable {
    pub path: PathBuf,
    /// Where the old bytes are now; `None` when they could not be moved and
    /// the file is left alone (nothing saves over it).
    pub kept: Option<PathBuf>,
}

/// Files that could not be read and are still in the way: saves skip them.
static BLOCKED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);
/// Set aside since the window last asked.
static REPORTS: Mutex<Vec<Unreadable>> = Mutex::new(Vec::new());

/// The JSON in `path`; `None` when there is none yet or it could not be read
/// (then it is set aside).
pub fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    load_with(path, |bytes| {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    })
}

/// `load` with a parser of its own, for files that skip what they don't know.
pub fn load_with<T>(path: &Path, parse: impl FnOnce(&[u8]) -> Result<T, String>) -> Option<T> {
    let bytes = match crate::durable::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            reject(path, &e.to_string(), crate::model::unix_now());
            return None;
        }
    };
    match parse(&bytes) {
        Ok(value) => Some(value),
        Err(e) => {
            reject(path, &e, crate::model::unix_now());
            None
        }
    }
}

/// Saves `bytes` to `path` with `durable::write_private`, unless `path` still
/// holds a file that could not be read: that one is moved first, or kept and
/// the save fails. Private, since what these files keep (prompts, drafts,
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
    if private {
        crate::durable::write_private(path, bytes)
    } else {
        crate::durable::write(path, bytes)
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
        Some(kept) => report(path, Some(kept)),
        None => hold(path),
    }
}

/// Leaves an unreadable file where it is, and keeps saves off it until it
/// can be moved.
fn hold(path: &Path) {
    // A file that stays stuck is read again on every refresh (the memory
    // list): say so once, not each time.
    let new = BLOCKED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(path.to_path_buf());
    if new {
        report(path, None);
    }
}

fn report(path: &Path, kept: Option<PathBuf>) {
    REPORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Unreadable {
            path: path.to_path_buf(),
            kept,
        });
}

/// Whether `path` may be written: true unless a file that could not be read
/// is still there and can't be moved yet.
fn clear(path: &Path, now: u64) -> bool {
    let mut blocked = BLOCKED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(set) = blocked.as_mut().filter(|s| s.contains(path)) else {
        return true;
    };
    let moved = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        _ => match set_aside(path, now) {
            Some(kept) => {
                report(path, Some(kept));
                true
            }
            None => false,
        },
    };
    if moved {
        set.remove(path);
    }
    moved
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
        std::fs::write(&path, "[1,\"two\"]").unwrap();
        assert_eq!(load::<Vec<u32>>(&path), None);
        write(&path, b"[]").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
        let reports = reports_for(&path);
        assert_eq!(reports.len(), 1);
        let kept = reports[0].kept.clone().unwrap();
        assert!(kept.to_string_lossy().contains("state.json.corrupt-"));
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "[1,\"two\"]");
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
                kept: None
            }]
        );
        // Once a name is free, the next save moves it and then writes.
        std::fs::remove_file(aside(7)).unwrap();
        assert!(clear(&path, 42));
        assert_eq!(std::fs::read_to_string(aside(7)).unwrap(), "torn");
        assert_eq!(reports_for(&path)[0].kept, Some(aside(7)));
        assert!(clear(&path, 42));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_kept_file_that_cannot_be_read_is_set_aside_and_reported() {
        let dir = scratch("handle-kept");
        let path = dir.join("state.json");
        std::fs::write(&path, "[1,\"two\"]").unwrap();
        let file = File::<Vec<u32>>::at(&path, Keep::Yes, true);
        assert_eq!(file.load(), Vec::<u32>::new());
        file.save(&vec![3]).unwrap();
        assert_eq!(file.load(), vec![3]);
        assert_eq!(kept(&path).as_deref(), Some("[1,\"two\"]"));
        let reports = reports_for(&path);
        assert_eq!(reports.len(), 1);
        assert!(reports[0].kept.is_some());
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
