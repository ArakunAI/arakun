//! What a stored file holds that this build can't read: a field or a value of
//! a newer Arakun, or a slip in a hand edit. Reading goes on without it, and
//! it is remembered with its place, so the next save writes it back. Going
//! back one release then costs nothing: the newer one finds its data again.
//!
//! A place in a list is the item's `id`, `path` or `name`, since saving may
//! reorder the list. An item with none of them is kept or read as a whole: a
//! bad value in it keeps the whole item aside, and a field in it that this
//! build does not know is lost on the next save. So is an unknown field inside
//! an internally tagged enum, which serde does not report. A new field in
//! either place needs a new [`FORMAT`](super::FORMAT).

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// One thing that was not read.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Unread {
    /// The object it is a field of, or the list it is an item of.
    parent: Vec<Step>,
    what: What,
}

#[derive(Clone, Debug, PartialEq)]
enum What {
    Field {
        // Not a secret: the name of a field.
        key: String,
        value: Value,
        /// What this build writes in its place; `None` when it writes
        /// nothing. Something else there is a change the user made.
        instead: Option<Value>,
    },
    Item(Value),
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Key(String),
    /// The item of a list whose field of that name holds the value.
    Item(&'static str, Value),
}

/// A step as serde reports it.
#[derive(Clone, Debug, PartialEq)]
enum At {
    Key(String),
    Index(usize),
}

/// What tells the items of a list apart, the first that is there.
const NAMES: [&str; 3] = ["id", "path", "name"];

fn name(item: &Value) -> Option<Step> {
    NAMES
        .into_iter()
        .find_map(|key| Some(Step::Item(key, item.get(key)?.clone())))
}

/// `file` as a `T`, and what of it was not read. An error when nothing in it
/// can be left out to make it one.
pub(super) fn read<T: DeserializeOwned + Serialize>(
    mut file: Value,
) -> Result<(T, Vec<Unread>), String> {
    let mut unread = Vec::new();
    // Each round takes at least one value out, so this ends.
    loop {
        let mut skipped = Vec::new();
        let mut track = serde_path_to_error::Track::new();
        let tracked = serde_path_to_error::Deserializer::new(&file, &mut track);
        match serde_ignored::deserialize(tracked, |path| skipped.push(skipped_at(&path))) {
            Ok(value) => {
                unread.extend(skipped.iter().filter_map(|at| skipped_field(&file, at)));
                note_instead(&value, &mut unread)?;
                return Ok((value, unread));
            }
            Err(e) => {
                if !take_out(&mut file, &failed_at(&track.path()), &mut unread) {
                    return Err(e.to_string());
                }
            }
        }
    }
}

fn failed_at(path: &serde_path_to_error::Path) -> Vec<At> {
    use serde_path_to_error::Segment;
    path.iter()
        .map_while(|s| match s {
            Segment::Seq { index } => Some(At::Index(*index)),
            Segment::Map { key } => Some(At::Key(key.clone())),
            Segment::Enum { variant } => Some(At::Key(variant.clone())),
            Segment::Unknown => None,
        })
        .collect()
}

fn skipped_at(path: &serde_ignored::Path) -> Vec<At> {
    use serde_ignored::Path;
    let (parent, at) = match path {
        Path::Root => return Vec::new(),
        Path::Seq { parent, index } => (parent, Some(At::Index(*index))),
        Path::Map { parent, key } => (parent, Some(At::Key(key.clone()))),
        Path::Some { parent }
        | Path::NewtypeStruct { parent }
        | Path::NewtypeVariant { parent } => (parent, None),
    };
    let mut steps = skipped_at(parent);
    steps.extend(at);
    steps
}

fn get<'a>(value: &'a Value, at: &At) -> Option<&'a Value> {
    match at {
        At::Key(key) => value.get(key),
        At::Index(i) => value.get(i),
    }
}

/// The field at `at` that serde skipped, if its place can be found again.
fn skipped_field(file: &Value, at: &[At]) -> Option<Unread> {
    let (At::Key(key), parent) = at.split_last()? else {
        return None;
    };
    // The version is the file's own: each save writes this build's.
    if parent.is_empty() && key == super::VERSION {
        return None;
    }
    let mut value = file;
    let mut steps = Vec::new();
    for step in parent {
        value = get(value, step)?;
        steps.push(match step {
            At::Key(key) => Step::Key(key.clone()),
            At::Index(_) => name(value)?,
        });
    }
    Some(Unread {
        parent: steps,
        what: What::Field {
            key: key.clone(),
            value: value.get(key)?.clone(),
            instead: None,
        },
    })
}

/// Takes the value at `at` out of `file`, or the closest thing around it that
/// can be put back later. False when that is the whole file.
fn take_out(file: &mut Value, at: &[At], unread: &mut Vec<Unread>) -> bool {
    let mut at = at.to_vec();
    let mut steps = Vec::new();
    let mut value = &*file;
    for i in 0..at.len() {
        let Some(next) = get(value, &at[i]) else {
            // A field that is missing: what lacks it goes.
            at.truncate(i);
            break;
        };
        value = next;
        steps.push(match &at[i] {
            At::Key(key) => Step::Key(key.clone()),
            At::Index(_) => match name(value) {
                // The name itself can't be read: the item goes.
                Some(name) if !names_it(&name, at.get(i + 1), at.len() == i + 2) => name,
                _ => {
                    at.truncate(i + 1);
                    break;
                }
            },
        });
    }
    let Some((last, parent)) = at.split_last() else {
        return false;
    };
    steps.truncate(parent.len());
    let bad = match last {
        At::Key(key) => {
            let mut here = steps.clone();
            here.push(Step::Key(key.clone()));
            restore_inside(file, &here, unread);
            follow(file, parent).and_then(|v| v.get(key)).cloned()
        }
        At::Index(i) => {
            let item = follow(file, &at).and_then(name);
            if let Some(item) = item {
                let mut here = steps.clone();
                here.push(item);
                restore_inside(file, &here, unread);
            }
            let item = follow_mut(file, parent)
                .and_then(Value::as_array_mut)
                .filter(|list| *i < list.len())
                .map(|list| list.remove(*i));
            let Some(item) = item else { return false };
            unread.push(Unread {
                parent: steps,
                what: What::Item(item),
            });
            return true;
        }
    };
    let (At::Key(key), Some(bad)) = (last, bad) else {
        return false;
    };
    // The same value is likely in many items (each session of a new kind):
    // all go at once, not one per round.
    take_same(file, parent, key, &bad, &mut Vec::new(), unread);
    true
}

/// Whether `next`, the last step, is the field that names the item.
fn names_it(name: &Step, next: Option<&At>, last: bool) -> bool {
    matches!((name, next), (Step::Item(key, _), Some(At::Key(next))) if last && next == key)
}

/// Takes `key` out of every object at `parent`, in any item of the lists on
/// the way, where it holds `bad`.
fn take_same(
    value: &mut Value,
    parent: &[At],
    key: &str,
    bad: &Value,
    steps: &mut Vec<Step>,
    unread: &mut Vec<Unread>,
) {
    let Some((at, rest)) = parent.split_first() else {
        let Some(fields) = value.as_object_mut().filter(|f| f.get(key) == Some(bad)) else {
            return;
        };
        remove(fields, key);
        unread.push(Unread {
            parent: steps.clone(),
            what: What::Field {
                key: key.to_string(),
                value: bad.clone(),
                instead: None,
            },
        });
        return;
    };
    match at {
        At::Key(k) => {
            if let Some(next) = value.get_mut(k) {
                steps.push(Step::Key(k.clone()));
                take_same(next, rest, key, bad, steps, unread);
                steps.pop();
            }
        }
        At::Index(_) => {
            for item in value.as_array_mut().into_iter().flatten() {
                if let Some(name) = name(item) {
                    steps.push(name);
                    take_same(item, rest, key, bad, steps, unread);
                    steps.pop();
                }
            }
        }
    }
}

/// Without reordering the rest, whichever map serde_json was built with.
fn remove(fields: &mut Map<String, Value>, key: &str) {
    fields.retain(|k, _| k != key);
}

fn follow<'a>(value: &'a Value, at: &[At]) -> Option<&'a Value> {
    at.iter().try_fold(value, get)
}

fn follow_mut<'a>(value: &'a mut Value, at: &[At]) -> Option<&'a mut Value> {
    at.iter().try_fold(value, |v, at| match at {
        At::Key(key) => v.get_mut(key),
        At::Index(i) => v.get_mut(i),
    })
}

/// Puts back what was taken out below `here`, which goes as a whole.
fn restore_inside(file: &mut Value, here: &[Step], unread: &mut Vec<Unread>) {
    let inside: Vec<Unread> = unread
        .extract_if(.., |u| u.parent.starts_with(here))
        .collect();
    // The last taken out first: it may hold the place of an earlier one.
    for u in inside.iter().rev() {
        put_back_one(file, u);
    }
}

/// Fills in what this build writes in place of each field.
fn note_instead<T: Serialize>(value: &T, unread: &mut [Unread]) -> Result<(), String> {
    if unread.is_empty() {
        return Ok(());
    }
    // Through text, as a save goes: a short float reads back the same.
    let written = serde_json::to_vec(value)
        .and_then(|b| serde_json::from_slice::<Value>(&b))
        .map_err(|e| e.to_string())?;
    for u in unread {
        let parent = find(&written, &u.parent);
        match &mut u.what {
            What::Field { key, instead, .. } => {
                *instead = parent.and_then(|v| v.get(&*key)).cloned();
            }
            // serde reads a list as a struct too, its fields in order. Such an
            // item would have no list to go back to.
            What::Item(_) if parent.is_some_and(Value::is_object) => {
                // l10n: for the log, beside serde's own errors.
                return Err("a list where an object belongs".into());
            }
            What::Item(_) => {}
        }
    }
    Ok(())
}

fn is_item(item: &Value, key: &str, value: &Value) -> bool {
    item.get(key) == Some(value)
}

fn find<'a>(value: &'a Value, steps: &[Step]) -> Option<&'a Value> {
    steps.iter().try_fold(value, |v, step| match step {
        Step::Key(key) => v.get(key),
        Step::Item(key, value) => v.as_array()?.iter().find(|i| is_item(i, key, value)),
    })
}

fn find_mut<'a>(value: &'a mut Value, steps: &[Step]) -> Option<&'a mut Value> {
    steps.iter().try_fold(value, |v, step| match step {
        Step::Key(key) => v.get_mut(key),
        Step::Item(key, value) => v
            .as_array_mut()?
            .iter_mut()
            .find(|i| is_item(i, key, value)),
    })
}

/// A value of `key` at the top of the file that reads as text but that this
/// build has no choice for, and writes `instead` for.
pub(super) fn no_choice(key: &str, value: &str, instead: &str) -> Unread {
    Unread {
        parent: Vec::new(),
        what: What::Field {
            key: key.to_string(),
            value: value.into(),
            instead: (!instead.is_empty()).then(|| instead.into()),
        },
    }
}

/// Puts what was not read back into `file`, about to be saved. What is in a
/// part the user removed goes with it, and a value they changed is theirs:
/// that one is forgotten.
pub(super) fn put_back(file: &mut Value, unread: &mut Vec<Unread>) {
    unread.retain(|u| put_back_one(file, u));
}

/// False when the user set the field to something else.
fn put_back_one(file: &mut Value, unread: &Unread) -> bool {
    match &unread.what {
        What::Field {
            key,
            value,
            instead,
        } => {
            let Some(fields) = find_mut(file, &unread.parent).and_then(Value::as_object_mut) else {
                return true;
            };
            if fields.get(key) != instead.as_ref() {
                return fields.get(key) == Some(value);
            }
            fields.insert(key.clone(), value.clone());
        }
        What::Item(item) => {
            // An empty list may be left out of the file.
            if let Some((Step::Key(key), around)) = unread.parent.split_last()
                && let Some(fields) = find_mut(file, around).and_then(Value::as_object_mut)
                && !fields.contains_key(key)
            {
                fields.insert(key.clone(), Value::Array(Vec::new()));
            }
            if let Some(list) = find_mut(file, &unread.parent).and_then(Value::as_array_mut)
                && !list.contains(item)
            {
                list.push(item.clone());
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct File {
        #[serde(default)]
        color: Color,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Color>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rooms: Vec<Room>,
        #[serde(default)]
        pairs: Vec<Pair>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Room {
        id: u32,
        title: String,
        #[serde(default)]
        color: Color,
        #[serde(default)]
        width: f32,
    }

    /// Nothing tells one from another.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Pair {
        a: u32,
        #[serde(default)]
        color: Color,
    }

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Color {
        #[default]
        Red,
        Blue,
    }

    fn read_file(file: &Value) -> (File, Vec<Unread>) {
        read(file.clone()).unwrap()
    }

    fn saved(file: &File, unread: &mut Vec<Unread>) -> Value {
        let mut out = serde_json::from_slice(&serde_json::to_vec(file).unwrap()).unwrap();
        put_back(&mut out, unread);
        out
    }

    #[test]
    fn a_file_this_build_knows_has_nothing_unread() {
        let file = json!({"version": 1, "color": "blue", "rooms": [{"id": 1, "title": "a"}]});
        let (_, unread) = read_file(&file);
        assert_eq!(unread, []);
    }

    #[test]
    fn what_is_not_known_is_written_back_where_it_was() {
        let file = json!({
            "color": "teal",
            "size": "teal",
            "later": {"a": [1]},
            "rooms": [
                {"id": 1, "title": "a", "color": "teal", "width": 0.3, "later": true},
                {"id": 2, "title": "b", "color": "blue", "width": 0.3},
            ],
            "pairs": [],
        });
        let (mut read, mut unread) = read_file(&file);
        assert_eq!(read.color, Color::Red);
        assert_eq!(read.rooms[1].color, Color::Blue);
        assert_eq!(saved(&read, &mut unread), file);
        // Found again after the list was reordered.
        read.rooms.reverse();
        let out = saved(&read, &mut unread);
        assert_eq!(out["rooms"][0], file["rooms"][1]);
        assert_eq!(out["rooms"][1], file["rooms"][0]);
    }

    #[test]
    fn a_change_wins_and_a_removed_part_stays_removed() {
        let file = json!({
            "color": "teal",
            "rooms": [{"id": 1, "title": "a", "later": true}, {"id": 2, "title": "b"}],
        });
        let (mut read, mut unread) = read_file(&file);
        read.color = Color::Blue;
        read.rooms.remove(0);
        let out = saved(&read, &mut unread);
        assert_eq!(out["color"], "blue");
        assert_eq!(out["rooms"].as_array().unwrap().len(), 1);
        // Set back to what stood in for the old value: that is a choice too.
        read.color = Color::Red;
        assert_eq!(saved(&read, &mut unread)["color"], "red");
    }

    #[test]
    fn an_item_that_cannot_be_read_costs_only_itself() {
        let bad = json!({"id": 2, "title": 7, "color": "teal", "later": 1});
        let file = json!({
            "rooms": [{"id": 1, "title": "a"}, bad, {"title": "no id"}, {"id": "x", "title": "c"}],
            "pairs": [{"a": 1, "color": "teal"}, {"a": 2}],
        });
        let (mut read, mut unread) = read_file(&file);
        assert_eq!(read.rooms.len(), 1);
        assert_eq!(read.pairs.len(), 1);
        // Also when the list is empty, and so left out.
        read.rooms.clear();
        let out = saved(&read, &mut unread);
        let rooms = out["rooms"].as_array().unwrap();
        assert_eq!(rooms.len(), 3);
        for item in &file["rooms"].as_array().unwrap()[1..] {
            assert!(rooms.contains(item), "{item} is gone from {rooms:?}");
        }
        assert!(out["pairs"].as_array().unwrap().contains(&file["pairs"][0]));
        // Saved twice, it is there once.
        let mut again = out.clone();
        put_back(&mut again, &mut unread);
        assert_eq!(again, out);
    }

    #[test]
    fn many_items_of_a_new_kind_are_read_in_few_rounds() {
        let rooms: Vec<Value> = (0..5000)
            .map(|id| json!({"id": id, "title": "t", "color": "teal"}))
            .collect();
        let start = std::time::Instant::now();
        let (read, unread) = read_file(&json!({"rooms": rooms}));
        assert_eq!((read.rooms.len(), unread.len()), (5000, 5000));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn a_file_of_another_shape_is_an_error() {
        assert!(read::<File>(json!([1, 2])).is_err());
        assert!(read::<Vec<u32>>(json!({"a": 1})).is_err());
    }
}
