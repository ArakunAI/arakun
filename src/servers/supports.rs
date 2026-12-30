//! What a server says it does not understand. It may be older than this app,
//! and then refuses a request it has never heard of.

use std::collections::HashSet;

use serde_json::Value;

/// The requests a server understands, as far as this app knows.
#[derive(Default)]
pub struct Supports {
    /// Every one it reads, as it said on connecting. `None` from a server
    /// from before it said.
    kinds: Option<HashSet<String>>,
    /// Those it refused on this connection.
    refused: HashSet<String>,
}

impl Supports {
    /// Read from a server's `supports` message.
    pub fn from(msg: &Value) -> Supports {
        let kinds = msg["kinds"].as_array().map(|kinds| {
            let names = kinds.iter().filter_map(Value::as_str);
            names.map(str::to_string).collect()
        });
        Supports {
            kinds,
            refused: HashSet::new(),
        }
    }

    /// Whether to send the server a `kind`. A server that does not say what it
    /// knows is asked, until it refuses.
    pub fn can(&self, kind: &str) -> bool {
        match &self.kinds {
            // What it refuses then is a git call, which may share a name.
            Some(kinds) => kinds.contains(kind),
            None => !self.refused.contains(kind),
        }
    }

    /// The server just refused `kind`.
    pub fn refuse(&mut self, kind: &str) {
        self.refused.insert(kind.to_string());
    }
}

/// The request `msg` refuses because the server is too old to know it: a
/// message's `type`, or the `op` of a git call.
pub fn refused(msg: &Value) -> Option<&str> {
    if msg["type"] != "error" {
        return None;
    }
    msg["unknown"].as_str().or_else(|| {
        // A server from before `unknown` has the name in the words only, and
        // after it the ones it expected, which this is not about.
        let words = msg["message"].as_str()?;
        let rest = words.strip_prefix("bad message: unknown variant `")?;
        rest.split_once('`').map(|(name, _)| name)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_server_that_says_what_it_knows_is_known_before_the_first_request() {
        let msg = json!({ "type": "supports", "kinds": ["open", "idle"] });
        let supports = Supports::from(&msg);
        assert!(supports.can("idle"));
        assert!(!supports.can("teleport"));
    }

    #[test]
    fn a_server_that_does_not_say_is_asked_until_it_refuses() {
        let mut supports = Supports::default();
        assert!(supports.can("idle"));
        supports.refuse("idle");
        assert!(!supports.can("idle"));
        assert!(supports.can("image"));
    }

    #[test]
    fn a_refused_git_call_does_not_hide_the_request_of_the_same_name() {
        let msg = json!({ "type": "supports", "kinds": ["git", "stage"] });
        let mut supports = Supports::from(&msg);
        supports.refuse("stage");
        assert!(supports.can("stage"));
    }

    /// The samples core's refusal is checked against too (`phone::kinds`).
    const VECTORS: &str = include_str!("../../mobile/test/vectors/refusal.json");

    #[test]
    fn a_refusal_names_the_request_from_a_new_server_and_an_old_one() {
        let v: Value = serde_json::from_str(VECTORS).unwrap();
        assert_eq!(refused(&v["named"]), Some("teleport"));
        assert_eq!(refused(&v["words"]), Some("teleport"));
    }

    #[test]
    fn other_messages_refuse_nothing() {
        let v: Value = serde_json::from_str(VECTORS).unwrap();
        for other in v["others"].as_array().unwrap() {
            assert_eq!(refused(other), None, "{other}");
        }
    }
}
