//! What a bot wrote in its `MEMORY.md` during each turn, so the chat can say
//! what it remembered and the person can take it back. The bot edits the file
//! by itself; a turn's change is the file before it against the file after.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::store;

/// The changes kept for each bot; older ones can no longer be undone.
const KEPT: usize = 30;

/// One turn's change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Learned {
    pub id: u32,
    /// The agent's session it was in, and when its prompt was sent.
    pub session: String,
    pub turn: u64,
    /// The lines it wrote and those it took out.
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// The whole file before and after, to put it back as it was.
    pub before: String,
    pub after: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub next: u32,
    pub list: Vec<Learned>,
}

/// The file with one kind of line end, as every system reads it.
pub fn read(root: &Path, bot: &str) -> String {
    std::fs::read_to_string(store::dir(root, bot).join(store::MEMORY))
        .unwrap_or_default()
        .replace("\r\n", "\n")
}

/// The lines of `a` that are not in `b`, headings and blanks aside.
fn only_in(a: &str, b: &str) -> Vec<String> {
    let mut there: Vec<&str> = b.lines().map(str::trim).collect();
    a.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| match there.iter().position(|t| t == l) {
            Some(i) => {
                there.swap_remove(i);
                false
            }
            None => true,
        })
        .map(str::to_string)
        .collect()
}

/// A line without its list mark.
fn bare(line: &str) -> &str {
    line.trim_start_matches(['-', '*', '•', ' ']).trim()
}

impl Learned {
    /// What it remembers now, or else what it forgot, in a line. The flag
    /// says which.
    pub fn says(&self) -> (bool, String) {
        let (new, lines) = match self.added.as_slice() {
            [] => (false, &self.removed),
            _ => (true, &self.added),
        };
        let lines: Vec<&str> = lines.iter().map(|l| bare(l)).collect();
        (new, lines.join(" · "))
    }

    /// `now` without this change, whatever was written since.
    fn taken_from(&self, now: &str) -> String {
        if now == self.after {
            return self.before.clone();
        }
        let mut out = self.added.clone();
        let kept = now.lines().filter(|l| {
            let gone = out.iter().position(|a| a == l.trim());
            gone.map(|i| out.swap_remove(i)).is_none()
        });
        let mut lines: Vec<&str> = kept.collect();
        lines.extend(self.removed.iter().map(String::as_str));
        let text = lines.join("\n");
        if text.is_empty() {
            text
        } else {
            format!("{}\n", text.trim_end())
        }
    }
}

/// The changes of `bot` that can still be told.
pub fn list(root: &Path, bot: &str) -> Vec<Learned> {
    if !store::dir(root, bot).join(store::HISTORY).is_file() {
        return Vec::new();
    }
    store::history(root, bot).load().list
}

/// Writes down what the turn that found the file as `before` changed in it;
/// nothing when it changed no line, or another chat's turn told it already.
pub fn note(root: &Path, bot: &str, before: &str, session: &str, turn: u64) -> Option<Learned> {
    let after = read(root, bot);
    let (added, removed) = (only_in(&after, before), only_in(before, &after));
    if added.is_empty() && removed.is_empty() {
        return None;
    }
    let done = store::history(root, bot).edit(|h| {
        if h.list.iter().any(|l| l.after == after && l.turn >= turn) {
            return (false, None);
        }
        h.next += 1;
        let new = Learned {
            id: h.next,
            session: session.to_string(),
            turn,
            added,
            removed,
            before: before.to_string(),
            after,
            undone: false,
        };
        h.list.push(new.clone());
        let over = h.list.len().saturating_sub(KEPT);
        h.list.drain(..over);
        (true, Some(new))
    });
    done.unwrap_or_else(|e| {
        eprintln!("arakun: could not keep what {bot} remembered: {e}");
        None
    })
}

/// Takes change `id` out of the bot's memory.
pub fn undo(root: &Path, bot: &str, id: u32) -> Result<Learned, String> {
    store::history(root, bot)
        .edit(|h| {
            let done = (|| {
                let l = h
                    .list
                    .iter_mut()
                    .find(|l| l.id == id)
                    .ok_or_else(|| format!("there is no change {id}"))?;
                if l.undone {
                    return Err(format!("{id} was undone already"));
                }
                let text = l.taken_from(&read(root, bot));
                let file = store::dir(root, bot).join(store::MEMORY);
                crate::durable::write(&file, text.as_bytes()).map_err(|e| e.to_string())?;
                l.undone = true;
                Ok(l.clone())
            })();
            (done.is_ok(), done)
        })
        .map_err(|e| e.to_string())?
}

/// What the bot is told with its next message once the person took `l` back.
pub fn undone_note(l: &Learned) -> String {
    let (new, says) = l.says();
    let what = if new {
        "took this out of your MEMORY.md; don't write it again unless they ask"
    } else {
        "put this back in your MEMORY.md"
    };
    format!("(From Arakun: the person {what}: {says})")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, text: &str) {
        std::fs::write(root.join("pip").join(store::MEMORY), text).unwrap();
    }

    #[test]
    fn what_a_turn_wrote_is_told_once_and_taken_back() {
        let t = crate::stored::tests::scratch("bots-memory");
        let root = t.as_path();
        store::create(root, "Pip", "", 1).unwrap();
        assert!(note(root, "pip", "", "s", 5).is_none());
        assert!(list(root, "pip").is_empty());
        write(root, "# Notes\r\n- One commit per fix\r\n");
        let l = note(root, "pip", "", "s", 5).unwrap();
        assert_eq!(l.says(), (true, "One commit per fix".into()));
        assert!(note(root, "pip", "", "s", 5).is_none(), "told already");

        // Something else written since stays.
        let before = read(root, "pip");
        write(root, "# Notes\n- One commit per fix\n- Uses pnpm\n");
        let two = note(root, "pip", &before, "s", 9).unwrap();
        assert_eq!(two.says().1, "Uses pnpm");
        undo(root, "pip", l.id).unwrap();
        assert_eq!(read(root, "pip"), "# Notes\n- Uses pnpm\n");
        assert!(undo(root, "pip", l.id).is_err());
        assert!(list(root, "pip")[0].undone);
    }

    #[test]
    fn a_changed_line_goes_back_as_it_was() {
        let t = crate::stored::tests::scratch("bots-memory-change");
        let root = t.as_path();
        store::create(root, "Pip", "", 1).unwrap();
        let was = "- Uses npm\n- Speaks Spanish\n";
        write(root, "- Uses pnpm\n- Speaks Spanish\n");
        let l = note(root, "pip", was, "s", 5).unwrap();
        assert_eq!(l.removed, ["- Uses npm"]);
        undo(root, "pip", l.id).unwrap();
        assert_eq!(read(root, "pip"), was);
        // Only taken out: it forgot it.
        write(root, "- Speaks Spanish\n");
        let l = note(root, "pip", was, "s", 6).unwrap();
        assert_eq!(l.says(), (false, "Uses npm".into()));
        assert!(undone_note(&l).contains("put this back"));
    }
}
