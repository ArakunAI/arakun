//! The authorship note of a commit: which session wrote which of the lines
//! the commit added. It is a git note on `refs/notes/ai` in the Git AI
//! Standard 3.0.0 format, so `git-ai` and other readers of that format
//! understand what Arakun writes, and Arakun reads theirs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// Where the notes live.
pub const REF: &str = "refs/notes/ai";
/// The variable that makes git copy a note to the commit an amend or a
/// rebase puts in the place of the noted one.
pub const REWRITE_VAR: &str = "GIT_NOTES_REWRITE_REF";
const SCHEMA: &str = "authorship/3.0.0";

fn hex14(text: &str) -> String {
    let hash = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(14);
    for byte in &hash[..7] {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The key of an agent's session: the same for every line it wrote.
pub fn session_key(tool: &str, id: &str) -> String {
    format!("s_{}", hex14(&format!("{tool}:{id}")))
}

/// The second half of a session's key in a file: one per stretch of work.
/// The format asks for a random one; this one comes from `seed`, so writing
/// the note of a commit twice gives the same text.
pub fn trace_key(seed: &str) -> String {
    format!("t_{}", hex14(seed))
}

/// The key of a person, from their git identity (`Name <email>`).
pub fn human_key(identity: &str) -> String {
    format!("h_{}", hex14(identity))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentId {
    pub tool: String,
    pub id: String,
    pub model: String,
}

/// A session in a note. What another writer added to it is kept in `rest`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub agent_id: AgentId,
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Human {
    pub author: String,
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    schema_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    git_ai_version: Option<String>,
    #[serde(default)]
    base_commit_sha: String,
    #[serde(default)]
    prompts: BTreeMap<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    humans: BTreeMap<String, Human>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sessions: BTreeMap<String, Session>,
}

/// The lines of one file that one key wrote, as inclusive ranges in rising
/// order, numbered from 1 in the commit's version of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    // Not a secret: the hash that names a session or a person in the note.
    pub key: String,
    pub ranges: Vec<(u32, u32)>,
}

/// Who a key in a note stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Author {
    Agent(AgentId),
    Person(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Note {
    /// Files in the order they were added, each with its keys.
    pub files: Vec<(String, Vec<Lines>)>,
    /// The parent of the commit the note was worked out for.
    pub base: String,
    pub sessions: BTreeMap<String, Session>,
    pub humans: BTreeMap<String, Human>,
    /// Sessions in the format's older shape, kept as they were read.
    pub prompts: BTreeMap<String, serde_json::Value>,
}

/// Sorted line numbers as inclusive ranges.
pub fn ranges(lines: &[u32]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &line in lines {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == line => *end = line,
            Some((_, end)) if *end >= line => {}
            _ => out.push((line, line)),
        }
    }
    out
}

fn ranges_text(ranges: &[(u32, u32)]) -> String {
    ranges
        .iter()
        .map(|&(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_ranges(text: &str) -> Option<Vec<(u32, u32)>> {
    text.split(',')
        .map(|part| {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            let (a, b) = (a.parse().ok()?, b.parse().ok()?);
            (a >= 1 && a <= b).then_some((a, b))
        })
        .collect()
}

fn quoted(path: &str) -> String {
    if path.contains([' ', '\t', '\n']) {
        format!("\"{path}\"")
    } else {
        path.to_string()
    }
}

impl Note {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Gives `lines` (sorted) of `path` to `key`.
    pub fn add(&mut self, path: &str, key: &str, lines: &[u32]) {
        if lines.is_empty() {
            return;
        }
        let at = match self.files.iter().position(|(p, _)| p == path) {
            Some(at) => at,
            None => {
                self.files.push((path.to_string(), Vec::new()));
                self.files.len() - 1
            }
        };
        self.files[at].1.push(Lines {
            key: key.to_string(),
            ranges: ranges(lines),
        });
    }

    /// The key that wrote line `line` of `path`.
    pub fn key_at(&self, path: &str, line: u32) -> Option<&str> {
        let (_, keys) = self.files.iter().find(|(p, _)| p == path)?;
        keys.iter()
            .find(|l| l.ranges.iter().any(|&(a, b)| a <= line && line <= b))
            .map(|l| l.key.as_str())
    }

    /// Who `key` stands for, when the note says.
    pub fn author(&self, key: &str) -> Option<Author> {
        if key.starts_with("h_") {
            return Some(Author::Person(self.humans.get(key)?.author.clone()));
        }
        if let Some((session, _)) = key.split_once("::") {
            return Some(Author::Agent(self.sessions.get(session)?.agent_id.clone()));
        }
        // The older shape: the key is the session.
        let agent = self.prompts.get(key)?.get("agent_id")?.clone();
        serde_json::from_value(agent).ok().map(Author::Agent)
    }

    /// How many lines the note gives to each key.
    pub fn counts(&self) -> BTreeMap<&str, u32> {
        let mut out = BTreeMap::new();
        for (_, keys) in &self.files {
            for lines in keys {
                let n: u32 = lines.ranges.iter().map(|&(a, b)| b - a + 1).sum();
                *out.entry(lines.key.as_str()).or_insert(0) += n;
            }
        }
        out
    }

    /// Copies what the note knows about `key` from `other`.
    pub fn learn(&mut self, key: &str, other: &Note) {
        if let Some(human) = other.humans.get(key) {
            self.humans.insert(key.to_string(), human.clone());
        } else if let Some((session, _)) = key.split_once("::") {
            if let Some(found) = other.sessions.get(session) {
                self.sessions.insert(session.to_string(), found.clone());
            }
        } else if let Some(prompt) = other.prompts.get(key) {
            self.prompts.insert(key.to_string(), prompt.clone());
        }
    }

    pub fn parse(text: &str) -> Option<Note> {
        let (lines, metadata) = match text.strip_prefix("---\n") {
            Some(metadata) => ("", metadata),
            None => text.split_once("\n---\n")?,
        };
        let metadata: Metadata = serde_json::from_str(metadata).ok()?;
        if !metadata.schema_version.starts_with("authorship/") {
            return None;
        }
        let mut files: Vec<(String, Vec<Lines>)> = Vec::new();
        for line in lines.lines().filter(|l| !l.is_empty()) {
            match line.strip_prefix("  ") {
                Some(entry) => {
                    let (key, ranges) = entry.split_once(' ')?;
                    files.last_mut()?.1.push(Lines {
                        key: key.to_string(),
                        ranges: parse_ranges(ranges)?,
                    });
                }
                None => {
                    let path = line
                        .strip_prefix('"')
                        .and_then(|l| l.strip_suffix('"'))
                        .unwrap_or(line);
                    files.push((path.to_string(), Vec::new()));
                }
            }
        }
        Some(Note {
            files,
            base: metadata.base_commit_sha,
            sessions: metadata.sessions,
            humans: metadata.humans,
            prompts: metadata.prompts,
        })
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for (path, keys) in &self.files {
            if keys.is_empty() {
                continue;
            }
            out.push_str(&quoted(path));
            out.push('\n');
            for lines in keys {
                out.push_str(&format!("  {} {}\n", lines.key, ranges_text(&lines.ranges)));
            }
        }
        let metadata = Metadata {
            schema_version: SCHEMA.to_string(),
            git_ai_version: None,
            base_commit_sha: self.base.clone(),
            prompts: self.prompts.clone(),
            humans: self.humans.clone(),
            sessions: self.sessions.clone(),
        };
        out.push_str("---\n");
        out.push_str(&serde_json::to_string_pretty(&metadata).unwrap_or_default());
        out.push('\n');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of the format's specification, section 1.2.5.
    const EXAMPLE: &str = r#"src/main.rs
  s_c9883b05a2487d::t_9f8e7d6c5b4a32 1-10,15-20
  s_c9883b05a2487d::t_a1b2c3d4e5f678 25,30-35
  h_31dce776f88375 42-50
"src/my lib.rs"
  s_e7f2a90b31cc48::t_deadbeef012345 1-50
  866dabf162e96bcb 60
---
{
  "schema_version": "authorship/3.0.0",
  "git_ai_version": "1.4.5",
  "base_commit_sha": "7734793b756b3921c88db5375a8c156e9532447b",
  "prompts": {
    "866dabf162e96bcb": {
      "agent_id": {"tool": "cursor", "id": "6ef2299e", "model": "gpt-4"},
      "total_additions": 1, "total_deletions": 0,
      "accepted_lines": 1, "overriden_lines": 0
    }
  },
  "humans": {
    "h_31dce776f88375": {
      "author": "Developer <dev@example.com>"
    }
  },
  "sessions": {
    "s_c9883b05a2487d": {
      "agent_id": {
        "tool": "cursor",
        "id": "6ef2299e-a67f-432b-aa80-3d2fb4d28999",
        "model": "claude-sonnet-4-5-20250514"
      },
      "human_author": "dev@example.com"
    },
    "s_e7f2a90b31cc48": {
      "agent_id": {
        "tool": "claude",
        "id": "conv_abc123def456",
        "model": "claude-sonnet-4-5-20250514"
      },
      "human_author": "dev@example.com",
      "custom_attributes": {
        "team": "backend"
      }
    }
  }
}
"#;

    #[test]
    fn keys_are_the_formats() {
        // The specification's older example key is the first 16 digits of
        // the same hash.
        assert_eq!(
            session_key("cursor", "6ef2299e-a67f-432b-aa80-3d2fb4d28999"),
            "s_866dabf162e96b"
        );
        assert_eq!(human_key("Developer <dev@example.com>"), "h_2bbd04770044e8");
        let trace = trace_key("a");
        assert_eq!(trace.len(), 16);
        assert_eq!(trace, trace_key("a"));
        assert_ne!(trace, trace_key("b"));
    }

    #[test]
    fn ranges_join_neighbours() {
        assert_eq!(ranges(&[1, 2, 3, 7, 9, 10]), [(1, 3), (7, 7), (9, 10)]);
        assert_eq!(ranges_text(&[(1, 3), (7, 7), (9, 10)]), "1-3,7,9-10");
        assert_eq!(
            parse_ranges("1-3,7,9-10").unwrap(),
            [(1, 3), (7, 7), (9, 10)]
        );
        assert!(parse_ranges("0").is_none());
        assert!(parse_ranges("5-2").is_none());
        assert!(parse_ranges("1, 2").is_none());
    }

    #[test]
    fn reads_the_specifications_example() {
        let note = Note::parse(EXAMPLE).unwrap();
        assert_eq!(note.base, "7734793b756b3921c88db5375a8c156e9532447b");
        assert_eq!(note.files.len(), 2);
        assert_eq!(note.files[1].0, "src/my lib.rs");
        assert_eq!(
            note.key_at("src/main.rs", 17),
            Some("s_c9883b05a2487d::t_9f8e7d6c5b4a32")
        );
        assert_eq!(note.key_at("src/main.rs", 12), None);
        assert_eq!(
            note.author("h_31dce776f88375"),
            Some(Author::Person("Developer <dev@example.com>".into()))
        );
        let Some(Author::Agent(agent)) = note.author("s_e7f2a90b31cc48::t_deadbeef012345") else {
            panic!("no agent");
        };
        assert_eq!(agent.tool, "claude");
        let Some(Author::Agent(old)) = note.author("866dabf162e96bcb") else {
            panic!("no agent for the older key");
        };
        assert_eq!(old.model, "gpt-4");
        assert_eq!(note.counts()["h_31dce776f88375"], 9);
    }

    #[test]
    fn writes_what_it_read() {
        let note = Note::parse(EXAMPLE).unwrap();
        let text = note.text();
        assert_eq!(Note::parse(&text).unwrap(), note);
        assert!(text.starts_with("src/main.rs\n  s_c9883b05a2487d::t_9f8e7d6c5b4a32 1-10,15-20\n"));
        assert!(text.contains("\n\"src/my lib.rs\"\n"));
        assert!(text.contains("\n---\n{\n  \"schema_version\": \"authorship/3.0.0\",\n"));
        // What another writer put in a session stays.
        assert!(text.contains("\"team\": \"backend\""));
    }

    #[test]
    fn a_note_with_no_lines_or_another_schema() {
        let none = Note::parse("---\n{\"schema_version\":\"authorship/3.0.0\",\"base_commit_sha\":\"a\",\"prompts\":{}}").unwrap();
        assert!(none.is_empty());
        assert!(Note::parse("a.rs\n  x 1\n---\n{\"schema_version\":\"other/1\"}").is_none());
        assert!(Note::parse("just a note").is_none());
    }
}
