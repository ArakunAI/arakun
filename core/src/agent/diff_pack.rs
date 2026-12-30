//! How big diffs are written to a saved transcript.
//!
//! ACP agents send the whole old and new file with every edit, so a 1-line
//! edit of a 230 KB file stored 460 KB, and diffs were over 90% of some 70 MB
//! transcripts. In memory (and so in rewind and in the line numbers of the
//! diff card) a diff is always complete. Only the file on disk is packed:
//!
//! - `new_text` is written as the changed middle, with the lengths of the
//!   head and tail it shares with the old text;
//! - `old_text` is left out when it is the `new_text` of the last diff of the
//!   same file in this list, which is the usual case for a run of edits.
//!
//! Reading rebuilds both, so `rewind_files` and the diff cards see complete
//! files, as before. Only the writers of transcript files pack (see
//! [`to_file_bytes`]); the `Serialize` of a transcript or a subagent, which
//! the phone wire uses too, stays plain, so an older peer reads it live.
//! Reading accepts both forms. A packed diff has its own type, `diff_packed`:
//! a build that does not know it never rewinds a file to a slice. Transcripts
//! saved before this have plain `diff` entries and read as they always did.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::de::Error as _;
use serde::ser::{Error as _, SerializeSeq};
use serde::{Deserialize, Deserializer, Serializer};
use serde_json::{Value, json};
use std::cell::Cell;

use super::{Entry, ToolContent, Transcript};

/// Diffs with less text than this (old and new together) are written as they are.
const MIN: usize = 16 * 1024;

const TAG: &str = "diff_packed";

/// Bytes `a` and `b` share at the start, and at the end beyond that, both cut
/// on character boundaries.
fn shared_ends(a: &str, b: &str) -> (usize, usize) {
    let max = a.len().min(b.len());
    let mut head = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    while !(a.is_char_boundary(head) && b.is_char_boundary(head)) {
        head -= 1;
    }
    let mut tail = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take(max - head)
        .take_while(|(x, y)| x == y)
        .count();
    while !(a.is_char_boundary(a.len() - tail) && b.is_char_boundary(b.len() - tail)) {
        tail -= 1;
    }
    (head, tail)
}

/// Keeps the `new_text` of the last diff of each file, which a later diff of
/// it may take as its `old_text`. The writer and the reader keep it by the
/// same rule, or a diff packed against one would not unpack against the other.
fn remember<'a, T: From<&'a str>>(last: &mut HashMap<PathBuf, T>, path: &PathBuf, new: &'a str) {
    if new.len() >= MIN {
        last.insert(path.clone(), T::from(new));
    } else {
        last.remove(path);
    }
}

thread_local! {
    static FOR_FILE: Cell<bool> = const { Cell::new(false) };
}

/// Runs `save`, which serializes `t`, with big diffs packed.
pub fn for_file<R>(t: &Transcript, save: impl FnOnce(&Transcript) -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            FOR_FILE.with(|f| f.set(false));
        }
    }
    FOR_FILE.with(|f| f.set(true));
    let _reset = Reset;
    save(t)
}

/// A transcript as its file keeps it.
pub fn to_file_bytes(t: &Transcript) -> serde_json::Result<Vec<u8>> {
    for_file(t, serde_json::to_vec)
}

pub fn serialize<S: Serializer>(entries: &[Arc<Entry>], s: S) -> Result<S::Ok, S::Error> {
    if !FOR_FILE.with(Cell::get) {
        return s.collect_seq(entries.iter().map(|e| &**e));
    }
    let mut seq = s.serialize_seq(Some(entries.len()))?;
    let mut last: HashMap<PathBuf, &str> = HashMap::new();
    for e in entries {
        // It may hold diffs, which only a build that knows it counts.
        if let Entry::Unknown(_) = &**e {
            last.clear();
        }
        let Entry::Tool(t) = &**e else {
            seq.serialize_element(&**e)?;
            continue;
        };
        let packable = t.content.iter().any(|c| {
            matches!(c, ToolContent::Diff { old_text: Some(old), new_text, .. }
                if old.len() + new_text.len() >= MIN)
        });
        if !packable {
            seq.serialize_element(&**e)?;
            for c in &t.content {
                if let ToolContent::Diff { path, new_text, .. } = c {
                    remember(&mut last, path, new_text);
                }
            }
            continue;
        }
        let mut content = Vec::with_capacity(t.content.len());
        for c in &t.content {
            match c {
                ToolContent::Diff {
                    path,
                    old_text: Some(old),
                    new_text,
                } if old.len() + new_text.len() >= MIN => {
                    let (head, tail) = shared_ends(old, new_text);
                    let mut o = json!({
                        "type": TAG,
                        "path": serde_json::to_value(path).map_err(S::Error::custom)?,
                        "new_text": &new_text[head..new_text.len() - tail],
                        "head": head,
                        "tail": tail,
                    });
                    if last.get(path).is_some_and(|p| *p == old.as_str()) {
                        o["from_prev"] = true.into();
                    } else {
                        o["old_text"] = old.as_str().into();
                    }
                    content.push(o);
                }
                _ => content.push(serde_json::to_value(c).map_err(S::Error::custom)?),
            }
            if let ToolContent::Diff { path, new_text, .. } = c {
                remember(&mut last, path, new_text);
            }
        }
        let mut v = serde_json::to_value(&**e).map_err(S::Error::custom)?;
        v["content"] = Value::Array(content);
        seq.serialize_element(&v)?;
    }
    seq.end()
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Arc<Entry>>, D::Error> {
    let raw: Vec<Value> = Vec::deserialize(d)?;
    let mut out = Vec::with_capacity(raw.len());
    let mut last: HashMap<PathBuf, String> = HashMap::new();
    let mut unsure = false;
    for r in raw {
        let packed = r["content"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c["type"] == TAG));
        let entry: Entry = if packed {
            let mut v = r;
            let mut whole = true;
            if let Some(content) = v.get_mut("content").and_then(Value::as_array_mut) {
                for c in content {
                    if c["type"] == TAG {
                        match unpack(c, &last) {
                            Ok(diff) => *c = diff,
                            // It builds on an entry this build does not know.
                            Err(_) if unsure => {
                                whole = false;
                                break;
                            }
                            Err(e) => return Err(D::Error::custom(e)),
                        }
                    }
                    if c["type"] == "diff"
                        && let (Some(p), Some(n)) = (c["path"].as_str(), c["new_text"].as_str())
                    {
                        remember(&mut last, &PathBuf::from(p), n);
                    }
                }
            }
            if whole {
                serde_json::from_value(v).map_err(D::Error::custom)?
            } else {
                Entry::Unknown(v)
            }
        } else {
            let entry: Entry = serde_json::from_value(r).map_err(D::Error::custom)?;
            if let Entry::Tool(t) = &entry {
                for c in &t.content {
                    if let ToolContent::Diff { path, new_text, .. } = c {
                        remember(&mut last, path, new_text);
                    }
                }
            }
            entry
        };
        if let Entry::Unknown(_) = &entry {
            // It may hold diffs that a later one builds on.
            last.clear();
            unsure = true;
        }
        out.push(Arc::new(entry));
    }
    Ok(out)
}

fn unpack(c: &Value, last: &HashMap<PathBuf, String>) -> Result<Value, String> {
    let path = c["path"].as_str().ok_or("packed diff without a path")?; // l10n: a read error for the log.
    let (Some(head), Some(tail)) = (c["head"].as_u64(), c["tail"].as_u64()) else {
        return Err("packed diff without its head and tail".into()); // l10n: a read error for the log.
    };
    let (head, tail) = (head as usize, tail as usize);
    let old: &str = if c["from_prev"] == true {
        last.get(&PathBuf::from(path))
            .ok_or("packed diff has no earlier diff of its file")? // l10n: a read error for the log.
    } else {
        c["old_text"]
            .as_str()
            .ok_or("packed diff without its old text")? // l10n: a read error for the log.
    };
    let middle = c["new_text"].as_str().unwrap_or_default();
    if head.checked_add(tail).is_none_or(|n| n > old.len()) {
        return Err("packed diff does not fit its old text".into()); // l10n: a read error for the log.
    }
    let (Some(start), Some(end)) = (old.get(..head), old.get(old.len() - tail..)) else {
        return Err("packed diff does not fit its old text".into()); // l10n: a read error for the log.
    };
    Ok(json!({
        "type": "diff",
        "path": path,
        "old_text": old,
        "new_text": format!("{start}{middle}{end}"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(id: &str, path: &str, old: Option<&str>, new: &str) -> Arc<Entry> {
        Arc::new(Entry::Tool(
            serde_json::from_value(json!({
                "id": id, "title": "Edit", "kind": "edit", "status": "completed",
                "content": [{"type": "diff", "path": path, "old_text": old, "new_text": new}],
            }))
            .unwrap(),
        ))
    }

    fn file(lines: usize) -> String {
        (0..lines).map(|i| format!("line {i} é\n")).collect()
    }

    fn transcript(entries: &[Arc<Entry>]) -> Transcript {
        let mut t: Transcript = serde_json::from_value(json!({
            "version": 1,
            "meta": {"agent": "claude", "title": "", "cwd": "/p", "created": 1, "updated": 1},
            "entries": [],
        }))
        .unwrap();
        t.entries = entries.to_vec();
        t
    }

    /// The `entries` of the file a transcript is saved to.
    fn write(entries: &[Arc<Entry>]) -> String {
        let file = to_file_bytes(&transcript(entries)).unwrap();
        let v: Value = serde_json::from_slice(&file).unwrap();
        v["entries"].to_string()
    }

    fn read(json: &str) -> Vec<Arc<Entry>> {
        deserialize(&mut serde_json::Deserializer::from_str(json)).unwrap()
    }

    /// `text` with a line put in before line `at`.
    fn change(text: &str, at: usize, with: &str) -> String {
        let mut s = text.to_string();
        let start = s.lines().take(at).map(|l| l.len() + 1).sum::<usize>();
        s.insert_str(start, with);
        s
    }

    #[test]
    fn a_run_of_big_edits_is_small_and_reads_back_whole() {
        let v0 = file(20_000);
        let v1 = change(&v0, 15_000, "added one\n");
        let v2 = change(&v1, 3, "added two\n");
        let entries = vec![
            tool("1", "/p/a.rs", Some(&v0), &v1),
            tool("2", "/p/a.rs", Some(&v1), &v2),
        ];
        let json = write(&entries);
        // One whole file at the start, then only the changed lines.
        assert!(json.len() < v0.len() * 2 + 1000, "{}", json.len());
        assert_eq!(json.matches("from_prev").count(), 1);
        assert_eq!(read(&json), entries);
    }

    #[test]
    fn rewind_gets_the_exact_original_and_line_numbers_stay() {
        let v0 = file(20_000);
        let v1 = change(&v0, 15_000, "added\n");
        let v2 = change(&v1, 15_005, "again\n");
        let entries = vec![
            Arc::new(Entry::User {
                text: "p".into(),
                at: 0,
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            }),
            tool("1", "/p/a.rs", Some(&v0), &v1),
            tool("2", "/p/a.rs", Some(&v1), &v2),
        ];
        let back = read(&write(&entries));
        // The diff card numbers lines from the start of the stored text.
        let Entry::Tool(t) = &*back[2] else { panic!() };
        let ToolContent::Diff {
            old_text, new_text, ..
        } = &t.content[0]
        else {
            panic!()
        };
        let changes = crate::agent::diff::line_diff(old_text.as_deref().unwrap(), new_text);
        let (added, removed) = crate::agent::diff::stats(&changes);
        assert_eq!((added, removed), (1, 0));
        assert_eq!(new_text.lines().nth(15_005), Some("again"));
        assert_eq!(new_text.lines().count(), 20_002);
        // Rewinding the whole prompt writes the first old text back, byte for byte.
        let (restore, delete) = super::super::acp::rewind_files(&back, std::path::Path::new("/p"));
        assert!(delete.is_empty());
        assert_eq!(restore.len(), 1);
        assert_eq!(restore[0]["content"].as_str(), Some(v0.as_str()));
    }

    #[test]
    fn small_diffs_and_new_files_are_written_as_they_were() {
        let entries = vec![
            tool("1", "/p/a.rs", Some("one\n"), "two\n"),
            tool("2", "/p/b.rs", None, &file(5_000)),
        ];
        let json = write(&entries);
        assert!(!json.contains(TAG));
        assert_eq!(json, serde_json::to_string(&entries).unwrap());
        assert_eq!(read(&json), entries);
    }

    #[test]
    fn an_edit_after_a_change_the_session_did_not_see_keeps_its_old_text() {
        let v0 = file(20_000);
        let v1 = change(&v0, 10, "x\n");
        let other = change(&v0, 99, "outside\n");
        let v2 = change(&other, 5, "y\n");
        let entries = vec![
            tool("1", "/p/a.rs", Some(&v0), &v1),
            tool("2", "/p/a.rs", Some(&other), &v2),
        ];
        let json = write(&entries);
        assert!(!json.contains("from_prev"));
        assert_eq!(read(&json), entries);
    }

    #[test]
    fn a_diff_saved_before_packing_still_reads() {
        // Written by an older build: whole files, plain `diff`.
        let old = r#"[{"type":"tool","id":"1","title":"Edit","kind":"edit","status":"completed",
            "content":[{"type":"diff","path":"/p/a.rs","old_text":"one\n","new_text":"two\n"}]}]"#;
        let back = read(old);
        let Entry::Tool(t) = &*back[0] else { panic!() };
        assert_eq!(
            t.content[0],
            ToolContent::Diff {
                path: "/p/a.rs".into(),
                old_text: Some("one\n".into()),
                new_text: "two\n".into(),
            }
        );
    }

    #[test]
    fn a_big_diff_saved_before_packing_still_rewinds_and_chains() {
        let v0 = file(20_000);
        let v1 = change(&v0, 7, "x\n");
        let v2 = change(&v1, 9, "y\n");
        // As an older build wrote them: whole files in plain `diff`.
        let old = serde_json::to_string(&vec![
            tool("1", "/p/a.rs", Some(&v0), &v1),
            tool("2", "/p/a.rs", Some(&v1), &v2),
        ])
        .unwrap();
        let back = read(&old);
        let (restore, _) = super::super::acp::rewind_files(&back, std::path::Path::new("/p"));
        assert_eq!(restore[0]["content"].as_str(), Some(v0.as_str()));
        // Saving it again packs it, and it reads back the same.
        let packed = write(&back);
        assert!(packed.contains(TAG) && packed.len() < old.len() / 2);
        assert_eq!(read(&packed), back);
    }

    #[test]
    fn multibyte_text_around_the_change_is_cut_on_characters() {
        let v0 = "é".repeat(20_000);
        let v1 = format!("{}ü{}", "é".repeat(10_000), "é".repeat(9_999));
        let entries = vec![tool("1", "/p/a.rs", Some(&v0), &v1)];
        assert_eq!(read(&write(&entries)), entries);
    }

    #[test]
    fn only_files_are_packed_and_values_read_both_forms() {
        let v0 = file(20_000);
        let v1 = change(&v0, 7, "x\n");
        let entries = vec![tool("1", "/p/a.rs", Some(&v0), &v1)];
        let t = transcript(&entries);
        // The plain Serialize (the phone wire's) never packs.
        let plain = serde_json::to_value(&t).unwrap();
        assert!(!plain.to_string().contains(TAG));
        let back: Transcript = serde_json::from_value(plain).unwrap();
        assert_eq!(back.entries, entries);
        // A packed file read through a `Value`, as the wire reads subagents.
        let packed: Value = serde_json::from_slice(&to_file_bytes(&t).unwrap()).unwrap();
        assert!(packed.to_string().contains(TAG));
        let back: Transcript = serde_json::from_value(packed).unwrap();
        assert_eq!(back.entries, entries);
    }

    #[test]
    fn a_packed_diff_that_does_not_fit_is_an_error() {
        let bad = r#"[{"type":"tool","id":"1","title":"Edit","kind":"edit","status":"completed",
            "content":[{"type":"diff_packed","path":"/p/a.rs","old_text":"ab","new_text":"","head":5,"tail":5}]}]"#;
        assert!(deserialize(&mut serde_json::Deserializer::from_str(bad)).is_err());
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release("transcript.json", |path| {
            let t = super::super::Thread::read_transcript(path).unwrap();
            crate::stored::write(path, &to_file_bytes(&t).unwrap()).unwrap();
        });
    }

    #[test]
    fn an_entry_of_a_newer_arakun_stays_as_it_is() {
        let (v0, v1) = (file(20_000), change(&file(20_000), 7, "x\n"));
        let v2 = change(&v1, 9, "y\n");
        let newer = json!({"type": "hologram", "of": "/p/a.rs", "size": [1, 2]});
        let entries = vec![
            tool("1", "/p/a.rs", Some(&v0), &v1),
            Arc::new(Entry::Unknown(newer.clone())),
            tool("2", "/p/a.rs", Some(&v1), &v2),
        ];
        let saved = write(&entries);
        // The new entry may hold a diff of the same file: the next diff does not
        // build on the one before it.
        assert!(!saved.contains("from_prev"));
        assert_eq!(read(&saved), entries);
        // A newer Arakun does build on its own entry: that diff can't be read
        // here, and is kept as it came too.
        let mut raw: Vec<Value> = serde_json::from_str(&saved).unwrap();
        let diff = &mut raw[2]["content"][0];
        diff.as_object_mut().unwrap().remove("old_text");
        diff["from_prev"] = true.into();
        let saved = serde_json::to_string(&raw).unwrap();
        let back = read(&saved);
        assert_eq!(*back[2], Entry::Unknown(raw[2].clone()));
        assert_eq!(
            serde_json::from_str::<Vec<Value>>(&write(&back)).unwrap(),
            raw
        );
    }
}
