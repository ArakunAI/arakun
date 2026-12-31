//! The folders the person keeps bots in, and the order of the list. A folder
//! only tidies the list: nothing in it works another way.

use serde::{Deserialize, Serialize};

use super::group::Groups;
use super::look::Badge;

pub const NAME_MAX: usize = 40;

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    /// A bot in no group, by id.
    Bot(String),
    Group(u32),
    Folder(u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    pub badge: Badge,
    /// As the person left it.
    pub open: bool,
    /// Its bots and groups.
    pub entries: Vec<Entry>,
}

impl Default for Folder {
    fn default() -> Self {
        Folder {
            id: 0,
            name: String::new(),
            badge: Badge::default(),
            open: true,
            entries: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub next: u32,
    pub list: Vec<Folder>,
    /// The rows outside any folder, folders too, as the person ordered them.
    /// What is not here comes after: the bots, the oldest first, and then the
    /// folders.
    pub order: Vec<Entry>,
}

/// Where a row goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    /// To the end of a folder.
    Into(u32),
    /// Right above another row, in the folder that one is in.
    Before(Entry),
    /// To the end of the list, out of any folder.
    End,
}

/// A row with those in it: only a folder has some.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub entry: Entry,
    pub inside: Vec<Entry>,
}

/// Checks the name of a folder the person typed.
pub fn check_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a folder needs a name".into());
    }
    if name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(format!("one line of at most {NAME_MAX} characters"));
    }
    Ok(name)
}

impl Folders {
    pub fn get(&self, id: u32) -> Option<&Folder> {
        self.list.iter().find(|f| f.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Folder> {
        self.list.iter_mut().find(|f| f.id == id)
    }

    /// The folder `entry` is in.
    pub fn of(&self, entry: &Entry) -> Option<&Folder> {
        self.list.iter().find(|f| f.entries.contains(entry))
    }

    /// Makes a folder at the end of the list and gives its number.
    pub fn add(&mut self, name: &str, badge: Badge) -> Result<u32, String> {
        let name = check_name(name)?.to_string();
        let highest = self.list.iter().map(|f| f.id).max().unwrap_or(0);
        let id = self.next.max(highest + 1);
        self.next = id + 1;
        self.list.push(Folder {
            id,
            name,
            badge,
            ..Folder::default()
        });
        Ok(id)
    }

    /// Puts what is in folder `id` where the folder was, and takes it out.
    pub fn remove(&mut self, id: u32) {
        let Some(at) = self.list.iter().position(|f| f.id == id) else {
            return;
        };
        let inside = self.list.remove(at).entries;
        self.swap(&Entry::Folder(id), &inside);
    }

    /// Puts `new` where `old` was: a group that takes its leader's place, or
    /// the bots of one that is no more.
    pub fn swap(&mut self, old: &Entry, new: &[Entry]) {
        let lists = self.list.iter_mut().map(|f| &mut f.entries);
        for list in lists.chain([&mut self.order]) {
            if let Some(at) = list.iter().position(|e| e == old) {
                list.splice(at..=at, new.iter().cloned());
                return;
            }
        }
    }

    /// The list as it shows: the rows of `bots`, by id and the oldest first,
    /// and of `groups`. What is gone, or in a group, is left out.
    pub fn placed(&self, bots: &[&str], groups: &Groups) -> Vec<Placed> {
        let mut left: Vec<Entry> = Vec::new();
        for id in bots {
            match groups.of(id) {
                None => left.push(Entry::Bot((*id).to_string())),
                // A group is where its leader's row would be.
                Some(g) if g.leader == *id => left.push(Entry::Group(g.id)),
                Some(_) => {}
            }
        }
        let mut take = |e: &Entry| {
            let at = left.iter().position(|l| l == e)?;
            Some(left.remove(at))
        };
        // The folders' own first: a row named twice is in its folder.
        let mut folders: Vec<Placed> = self
            .list
            .iter()
            .map(|f| Placed {
                entry: Entry::Folder(f.id),
                inside: f.entries.iter().filter_map(&mut take).collect(),
            })
            .collect();
        let mut out = Vec::new();
        for e in &self.order {
            let folder = folders.iter().position(|p| p.entry == *e);
            let row = folder.map(|i| folders.remove(i)).or_else(|| {
                Some(Placed {
                    entry: take(e)?,
                    inside: Vec::new(),
                })
            });
            out.extend(row);
        }
        out.extend(left.into_iter().map(|entry| Placed {
            entry,
            inside: Vec::new(),
        }));
        out.extend(folders);
        out
    }

    /// Moves `entry`, as the list shows it for `bots` and `groups`. A folder
    /// goes in no other.
    pub fn move_to(&mut self, entry: &Entry, to: &To, bots: &[&str], groups: &Groups) {
        let folder = matches!(entry, Entry::Folder(_));
        if *to == To::Before(entry.clone()) || (folder && matches!(to, To::Into(_))) {
            return;
        }
        // Written down as it shows, so a row nobody ever moved has its place.
        let now = self.placed(bots, groups);
        for p in &now {
            if let Entry::Folder(id) = p.entry
                && let Some(f) = self.get_mut(id)
            {
                f.entries.clone_from(&p.inside);
            }
        }
        self.order = now.into_iter().map(|p| p.entry).collect();
        self.order.retain(|e| e != entry);
        for f in &mut self.list {
            f.entries.retain(|e| e != entry);
        }
        let put = |list: &mut Vec<Entry>, before: &Entry| {
            let at = list.iter().position(|e| e == before);
            at.map(|i| list.insert(i, entry.clone())).is_some()
        };
        let done = match to {
            To::Into(id) => self
                .get_mut(*id)
                .map(|f| f.entries.push(entry.clone()))
                .is_some(),
            To::Before(row) => {
                // Next to a row in a folder, a folder goes next to that one.
                let row = match self.of(row) {
                    Some(f) if folder => &Entry::Folder(f.id),
                    _ => row,
                };
                put(&mut self.order, row) || self.list.iter_mut().any(|f| put(&mut f.entries, row))
            }
            To::End => false,
        };
        if !done {
            self.order.push(entry.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::Group;

    fn bot(id: &str) -> Entry {
        Entry::Bot(id.into())
    }

    fn groups() -> Groups {
        Groups {
            next: 2,
            list: vec![Group {
                id: 1,
                leader: "b".into(),
                members: vec!["c".into()],
                ..Group::default()
            }],
        }
    }

    const BOTS: [&str; 5] = ["a", "b", "c", "d", "e"];

    fn shown(f: &Folders) -> String {
        let one = |e: &Entry| match e {
            Entry::Bot(id) => id.clone(),
            Entry::Group(id) => format!("g{id}"),
            Entry::Folder(id) => format!("f{id}"),
        };
        let rows = f.placed(&BOTS, &groups()).into_iter().map(|p| {
            let inside: Vec<String> = p.inside.iter().map(one).collect();
            match p.entry {
                Entry::Folder(_) => format!("{}({})", one(&p.entry), inside.join(" ")),
                _ => one(&p.entry),
            }
        });
        rows.collect::<Vec<_>>().join(" ")
    }

    fn moved(f: &mut Folders, e: &Entry, to: &To) -> String {
        f.move_to(e, to, &BOTS, &groups());
        shown(f)
    }

    #[test]
    fn without_folders_the_list_is_as_it_was() {
        assert_eq!(shown(&Folders::default()), "a g1 d e");
    }

    #[test]
    fn bots_and_groups_go_in_and_out_of_folders() {
        let mut f = Folders::default();
        let id = f.add(" Clients ", Badge::default()).unwrap();
        assert_eq!((id, f.list[0].name.as_str()), (1, "Clients"));
        assert_eq!(moved(&mut f, &bot("d"), &To::Into(1)), "a g1 e f1(d)");
        assert_eq!(
            moved(&mut f, &Entry::Group(1), &To::Into(1)),
            "a e f1(d g1)"
        );
        assert_eq!(f.of(&Entry::Group(1)).unwrap().id, 1);
        // Above a row of the folder is in the folder.
        assert_eq!(
            moved(&mut f, &bot("a"), &To::Before(bot("d"))),
            "e f1(a d g1)"
        );
        assert_eq!(moved(&mut f, &bot("d"), &To::End), "e f1(a g1) d");
        assert_eq!(
            moved(&mut f, &Entry::Folder(1), &To::Before(bot("e"))),
            "f1(a g1) e d"
        );
        f.remove(1);
        assert_eq!(shown(&f), "a g1 e d", "what was in it stays there");
    }

    #[test]
    fn a_folder_goes_in_no_other() {
        let mut f = Folders::default();
        f.add("One", Badge::default()).unwrap();
        f.add("Two", Badge::default()).unwrap();
        moved(&mut f, &bot("a"), &To::Into(1));
        assert_eq!(
            moved(&mut f, &Entry::Folder(2), &To::Into(1)),
            "g1 d e f1(a) f2()"
        );
        assert_eq!(
            moved(&mut f, &Entry::Folder(2), &To::Before(bot("a"))),
            "g1 d e f2() f1(a)"
        );
        f.remove(2);
        assert_eq!(f.add("Three", Badge::default()).unwrap(), 3, "never reused");
    }

    #[test]
    fn what_is_gone_or_joined_a_group_is_left_out() {
        let mut f = Folders::default();
        f.add("One", Badge::default()).unwrap();
        for e in [bot("c"), bot("gone"), Entry::Group(9), bot("d")] {
            f.list[0].entries.push(e);
        }
        f.order.push(bot("d"));
        assert_eq!(shown(&f), "a g1 e f1(d)");
        assert!(f.add(" ", Badge::default()).is_err());
        assert!(f.add(&"x".repeat(NAME_MAX + 1), Badge::default()).is_err());
    }

    #[test]
    fn a_group_takes_its_leaders_place_and_leaves_it_to_its_bots() {
        let mut f = Folders::default();
        f.add("One", Badge::default()).unwrap();
        f.list[0].entries = vec![bot("b"), bot("d")];
        f.swap(&bot("b"), &[Entry::Group(1)]);
        assert_eq!(shown(&f), "a e f1(g1 d)");
        f.swap(&Entry::Group(1), &[bot("b"), bot("c")]);
        assert_eq!(f.list[0].entries, [bot("b"), bot("c"), bot("d")]);
    }

    #[test]
    fn the_file_reads_back() {
        let mut f = Folders::default();
        f.add("One", Badge::default()).unwrap();
        moved(&mut f, &bot("a"), &To::Into(1));
        let text = serde_json::to_string(&f).unwrap();
        assert_eq!(serde_json::from_str::<Folders>(&text).unwrap(), f);
    }
}
