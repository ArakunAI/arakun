//! Where bots live: `bots/<id>/` in the data folder, one folder per bot with
//! plain files, so any process that runs a bot later reads the same ones.
//! Files more than one process writes (the record, the items, the automations) change through
//! [`stored::File::edit`], which locks them.

use std::io;
use std::path::{Path, PathBuf};

use super::automation::Automations;
use super::folder::Folders;
use super::group::Groups;
use super::item::Items;
use super::record::{self, Bot, Picture};
use crate::stored::{self, Keep};

pub const RECORD: &str = "bot.json";
pub const SOUL: &str = "SOUL.md";
pub const MEMORY: &str = "MEMORY.md";
/// What each turn changed in `MEMORY.md`.
pub const HISTORY: &str = "memory-history.json";
pub const ITEMS: &str = "items.json";
pub const AUTOMATIONS: &str = "automations.json";
/// What was last seen on GitHub, for every bot: next to their folders.
pub const GITHUB: &str = "github.json";
/// What was last seen in Linear: next to their folders too.
pub const LINEAR: &str = "linear.json";
/// What the person's services say of their tools: next to their folders too.
pub const SERVICES: &str = "services.json";
/// The services the person signed in to in Arakun (`remote.rs`): next to
/// their folders too.
pub const SITES: &str = "sites.json";
/// What each of those says its tools are for and take, by its id.
pub const TOOLS: &str = "tools";
/// The groups of bots: next to their folders too.
pub const GROUPS: &str = "groups.json";
/// The folders of the list and its order.
pub const FOLDERS: &str = "folders.json";
pub const SKILLS: &str = "skills";

/// The folder every bot is in.
pub fn root() -> PathBuf {
    crate::paths::store(crate::paths::BOTS)
}

pub fn dir(root: &Path, id: &str) -> PathBuf {
    root.join(id)
}

pub fn record(root: &Path, id: &str) -> stored::File<Bot> {
    stored::File::at(dir(root, id).join(RECORD), Keep::Yes, false)
}

pub fn items(root: &Path, id: &str) -> stored::File<Items> {
    stored::File::at(dir(root, id).join(ITEMS), Keep::Yes, false)
}

pub fn automations(root: &Path, id: &str) -> stored::File<Automations> {
    stored::File::at(dir(root, id).join(AUTOMATIONS), Keep::Yes, false)
}

pub fn github(root: &Path) -> stored::File<super::watch::Github> {
    stored::File::at(root.join(GITHUB), Keep::Yes, false)
}

pub fn linear(root: &Path) -> stored::File<super::linear::Linear> {
    stored::File::at(root.join(LINEAR), Keep::Yes, false)
}

pub fn services(root: &Path) -> stored::File<super::service::Services> {
    stored::File::at(root.join(SERVICES), Keep::Yes, false)
}

pub fn sites(root: &Path) -> stored::File<super::remote::Sites> {
    stored::File::at(root.join(SITES), Keep::Yes, true)
}

/// Asked for again when it can't be read.
pub fn tools(root: &Path, id: &str) -> stored::File<Vec<serde_json::Value>> {
    stored::File::at(
        root.join(TOOLS).join(format!("{id}.json")),
        Keep::Cache,
        false,
    )
}

pub fn history(root: &Path, id: &str) -> stored::File<super::memory::History> {
    stored::File::at(dir(root, id).join(HISTORY), Keep::Yes, false)
}

pub fn groups(root: &Path) -> stored::File<Groups> {
    stored::File::at(root.join(GROUPS), Keep::Yes, false)
}

pub fn folders(root: &Path) -> stored::File<Folders> {
    stored::File::at(root.join(FOLDERS), Keep::Yes, false)
}

/// Every bot, oldest first.
pub fn list(root: &Path) -> Vec<Bot> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut bots: Vec<Bot> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.path().join(RECORD).is_file())
        .filter_map(|e| {
            let id = e.file_name().to_str()?.to_string();
            let mut bot = record(root, &id).load();
            // The folder is the id; a record copied by hand keeps working.
            bot.id = id;
            Some(bot)
        })
        .collect();
    bots.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
    bots
}

/// Bots made before there was a switch stay in use: turns it on when nobody
/// picked and there is one. Blocking.
pub fn keep_in_use(root: &Path) {
    let picked = crate::settings::read(|s| s.general.bots.is_some());
    if !picked && !list(root).is_empty() {
        let _ = crate::settings::set_bots(true);
    }
}

/// The bot named or with the id `who`, case aside.
pub fn find(root: &Path, who: &str) -> Option<Bot> {
    let who = who.trim();
    let bots = list(root);
    let by_id = bots.iter().position(|b| b.id == who);
    let i = by_id.or_else(|| bots.iter().position(|b| b.name.eq_ignore_ascii_case(who)))?;
    bots.into_iter().nth(i)
}

/// Checks what a bot is for as the person typed it.
fn check_identity(identity: &str) -> Result<&str, String> {
    let identity = identity.trim();
    if identity.chars().count() > record::IDENTITY_MAX {
        return Err(format!(
            "what it's for has at most {} characters",
            record::IDENTITY_MAX
        ));
    }
    Ok(identity)
}

/// `name` checked, and no other bot than `id` has it.
fn free_name<'a>(root: &Path, id: &str, name: &'a str) -> Result<&'a str, String> {
    let name = record::check_name(name)?;
    match list(root)
        .iter()
        .any(|b| b.id != id && b.name.eq_ignore_ascii_case(name))
    {
        true => Err(format!("there is a bot named {name} already")),
        false => Ok(name),
    }
}

/// Changes bot `id`'s settings with `f`, its name and what it's for checked
/// as for a new one. The bot as it is now.
pub fn change(root: &Path, id: &str, f: impl FnOnce(&mut Bot)) -> Result<Bot, String> {
    record(root, id)
        .edit(|b| {
            let mut new = b.clone();
            f(&mut new);
            let checked = (|| {
                let name = free_name(root, id, &new.name)?.to_string();
                let identity = check_identity(&new.identity)?.to_string();
                Ok(Bot {
                    id: id.to_string(),
                    name,
                    identity,
                    ..new
                })
            })();
            if let Ok(new) = &checked {
                b.clone_from(new);
            }
            (checked.is_ok(), checked)
        })
        .map_err(|e| format!("could not save bot {id}: {e}"))?
}

/// Deletes bot `id` with its items, automations and memory. Its folder moves
/// aside first, so one still in use (Windows) fails whole, not half deleted.
pub fn delete(root: &Path, id: &str) -> Result<(), String> {
    let from = dir(root, id);
    if id.is_empty() || !from.join(RECORD).is_file() {
        return Err(format!("no bot {id}"));
    }
    let aside = root.join(format!(".deleted-{id}-{}", std::process::id()));
    std::fs::rename(&from, &aside)
        .map_err(|e| format!("could not delete {}: {e}", from.display()))?;
    if let Err(e) = std::fs::remove_dir_all(&aside) {
        eprintln!("arakun: could not remove {}: {e}", aside.display());
    }
    if root.join(GROUPS).is_file()
        && let Err(e) = groups(root).edit(|g| (g.forget(id), ()))
    {
        eprintln!("arakun: could not take {id} out of its group: {e}");
    }
    Ok(())
}

/// Makes a bot named `name` for `identity`: its folder, its record, and an
/// empty `SOUL.md` and `MEMORY.md`, which it writes.
pub fn create(root: &Path, name: &str, identity: &str, now: u64) -> Result<Bot, String> {
    let name = free_name(root, "", name)?;
    let identity = check_identity(identity)?;
    let id = free_id(root, name);
    let others: Vec<_> = list(root).into_iter().map(|b| b.picture).collect();
    let bot = Bot {
        picture: Picture::for_name(name, &others),
        ..Bot::new(&id, name, identity, now)
    };
    let dir = dir(root, &id);
    let made = (|| -> io::Result<()> {
        std::fs::create_dir_all(dir.join(SKILLS))?;
        crate::durable::write(&dir.join(SOUL), b"")?;
        crate::durable::write(&dir.join(MEMORY), b"")?;
        record(root, &id).save(&bot)
    })();
    made.map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    Ok(bot)
}

/// A folder name from `name`: lower case letters, digits and dashes, with
/// `-2`, `-3`… when it is taken.
fn free_id(root: &Path, name: &str) -> String {
    let mut base = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            base.push(c);
        } else if !base.ends_with('-') && !base.is_empty() {
            base.push('-');
        }
    }
    let base = base.trim_end_matches('-');
    let base = if base.is_empty() { "bot" } else { base };
    let base: String = base.chars().take(32).collect();
    let mut id = base.clone();
    let mut n = 2;
    while dir(root, &id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        crate::stored::tests::scratch(&format!("bots-{name}"))
    }

    #[test]
    fn a_new_bot_has_its_folder_and_files() {
        let t = tmp("a_new_bot_has_its_folder_and_files");
        let bot = create(t.as_path(), "Pip", "Looks after my pull requests", 5).unwrap();
        assert_eq!(bot.id, "pip");
        let d = dir(t.as_path(), "pip");
        assert!(d.join(SKILLS).is_dir());
        assert_eq!(std::fs::read_to_string(d.join(SOUL)).unwrap(), "");
        assert_eq!(bot.identity, "Looks after my pull requests");
        assert_eq!(std::fs::read_to_string(d.join(MEMORY)).unwrap(), "");
        assert_eq!(record(t.as_path(), "pip").load(), bot);
    }

    #[test]
    fn names_are_unique_and_ids_never_collide() {
        let t = tmp("names_are_unique_and_ids_never_collide");
        create(t.as_path(), "Pip", "", 1).unwrap();
        assert!(create(t.as_path(), "pip", "", 2).is_err());
        // Another name with the same folder name.
        let b = create(t.as_path(), "Pip!", "", 3).unwrap();
        assert_eq!(b.id, "pip-2");
        assert_eq!(create(t.as_path(), "¿?", "", 4).unwrap().id, "bot");
        assert_eq!(
            create(t.as_path(), "My PR bot", "", 5).unwrap().id,
            "my-pr-bot"
        );
    }

    #[test]
    fn a_bot_is_found_by_id_or_name_and_listed_oldest_first() {
        let t = tmp("a_bot_is_found_by_id_or_name_and_listed_oldest_first");
        create(t.as_path(), "Scout", "", 9).unwrap();
        create(t.as_path(), "Pip", "", 3).unwrap();
        let names: Vec<String> = list(t.as_path()).into_iter().map(|b| b.name).collect();
        assert_eq!(names, ["Pip", "Scout"]);
        assert_eq!(find(t.as_path(), "scout").unwrap().name, "Scout");
        assert_eq!(find(t.as_path(), "PIP").unwrap().id, "pip");
        assert!(find(t.as_path(), "Ledger").is_none());
    }

    #[test]
    fn a_bot_is_renamed_and_keeps_its_folder() {
        let t = tmp("a_bot_is_renamed_and_keeps_its_folder");
        create(t.as_path(), "Pip", "x", 1).unwrap();
        create(t.as_path(), "Scout", "x", 2).unwrap();
        let b = change(t.as_path(), "pip", |b| b.name = " Nora ".into()).unwrap();
        assert_eq!((b.id.as_str(), b.name.as_str()), ("pip", "Nora"));
        assert_eq!(find(t.as_path(), "nora").unwrap().id, "pip");
        // Only the case changes: its own name is no other bot's.
        assert!(change(t.as_path(), "pip", |b| b.name = "NORA".into()).is_ok());
        assert!(change(t.as_path(), "pip", |b| b.name = "scout".into()).is_err());
        assert_eq!(record(t.as_path(), "pip").load().name, "NORA");
    }

    #[test]
    fn a_deleted_bot_leaves_nothing_and_its_name_is_free() {
        let t = tmp("a_deleted_bot_leaves_nothing_and_its_name_is_free");
        create(t.as_path(), "Pip", "x", 1).unwrap();
        delete(t.as_path(), "pip").unwrap();
        assert!(list(t.as_path()).is_empty());
        assert_eq!(std::fs::read_dir(t.as_path()).unwrap().count(), 0);
        assert!(delete(t.as_path(), "pip").is_err());
        assert!(delete(t.as_path(), "").is_err());
        assert_eq!(create(t.as_path(), "Pip", "", 2).unwrap().id, "pip");
    }

    #[test]
    fn no_folder_is_no_bots() {
        let t = tmp("no_folder_is_no_bots");
        assert!(list(&t.as_path().join("missing")).is_empty());
    }
}
