//! The requests this Arakun knows by name, and how it refuses one it does not.
//!
//! A client may be newer than the computer it talks to. The refusal names the
//! request in `unknown`, so the client can say which side to update.

use std::fmt;

use serde::Deserialize;
use serde::de::{self, value::MapDeserializer};
use serde_json::Value;

use super::{ClientMsg, wire};
use crate::git_call::Call;

impl ClientMsg {
    /// The `type` of every message this Arakun reads.
    pub fn kinds() -> &'static [&'static str] {
        names::<ClientMsg>("type")
    }

    /// A client's message, or the `error` to answer it with.
    pub fn read(msg: Value) -> Result<ClientMsg, String> {
        if let Some(name) = unknown(&msg) {
            return Err(wire::unknown_request(name, wire::seq(&msg)));
        }
        // l10n: an error for the phone page.
        serde_json::from_value(msg).map_err(|e| wire::error(&format!("bad message: {e}")))
    }
}

/// What this Arakun does not know in `msg`: its `type`, or the `op` of a git
/// call.
fn unknown(msg: &Value) -> Option<&str> {
    let kind = msg["type"].as_str()?;
    if !ClientMsg::kinds().contains(&kind) {
        return Some(kind);
    }
    let op = msg["call"]["op"].as_str().filter(|_| kind == "git")?;
    (!names::<Call>("op").contains(&op)).then_some(op)
}

/// The names `T`, an enum tagged with `tag`, goes by in JSON. They come from
/// the enum itself, so a list beside it cannot fall behind: serde hands them
/// to the error for a name that is none of them.
fn names<T: Deserialize<'static>>(tag: &'static str) -> &'static [&'static str] {
    let none = MapDeserializer::new(std::iter::once((tag, "")));
    T::deserialize(none).err().map_or(&[], |Names(names)| names)
}

/// The error [`names`] reads serde's list from.
#[derive(Debug)]
struct Names(&'static [&'static str]);

impl de::Error for Names {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Names(&[])
    }

    fn unknown_variant(_: &str, expected: &'static [&'static str]) -> Self {
        Names(expected)
    }
}

impl std::error::Error for Names {}

impl fmt::Display for Names {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// What a client gets for a request the computer does not know. Every
    /// client reads the same file: see `mobile/src/lib/supports.test.ts` and
    /// `src/servers/supports.rs`.
    const VECTORS: &str = include_str!("../../../mobile/test/vectors/refusal.json");

    fn refusal(msg: Value) -> Value {
        serde_json::from_str(&ClientMsg::read(msg).unwrap_err()).unwrap()
    }

    #[test]
    fn a_request_it_does_not_know_is_refused_by_name_and_number() {
        let vectors: Value = serde_json::from_str(VECTORS).unwrap();
        let asked = json!({ "type": "teleport", "seq": 7, "to": "mars" });
        assert_eq!(refusal(asked), vectors["named"]);
        // Older clients find the name in the words, right after these.
        let words = vectors["named"]["message"].as_str().unwrap();
        assert!(words.starts_with("bad message: unknown variant `teleport`"));
        // One that does not number what it sends.
        let plain = refusal(json!({ "type": "teleport" }));
        assert_eq!(plain["unknown"], "teleport");
        assert!(plain.get("seq").is_none());
    }

    #[test]
    fn a_git_call_it_does_not_know_is_refused_by_its_own_name() {
        let asked = json!({
            "type": "git", "ref": 1, "place": "/w", "seq": 8, "call": { "op": "teleport" }
        });
        let vectors: Value = serde_json::from_str(VECTORS).unwrap();
        let mut named = vectors["named"].clone();
        named["seq"] = json!(8);
        assert_eq!(refusal(asked), named);
    }

    #[test]
    fn a_request_it_knows_but_cannot_read_names_nothing() {
        let broken = refusal(json!({ "type": "open" }));
        assert_eq!(broken["type"], "error");
        assert!(broken.get("unknown").is_none());
        assert!(refusal(json!({ "session": "a" })).get("unknown").is_none());
        let git = json!({ "type": "git", "ref": 1, "place": "/w", "call": { "op": "diff" } });
        assert!(refusal(git).get("unknown").is_none());
    }

    #[test]
    fn the_kinds_are_the_names_on_the_wire() {
        let kinds = ClientMsg::kinds();
        for kind in ["open", "term_open", "automation_call", "ping"] {
            assert!(kinds.contains(&kind), "{kind}");
        }
        assert!(!kinds.contains(&"teleport"));
        // Every one is read as itself, not refused as unknown.
        for kind in kinds {
            if let Err(e) = ClientMsg::read(json!({ "type": kind })) {
                let e: Value = serde_json::from_str(&e).unwrap();
                assert!(e.get("unknown").is_none(), "{kind}: {e}");
            }
        }
    }
}
