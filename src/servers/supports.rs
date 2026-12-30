//! What a server says it does not understand. It may be older than this app,
//! and then refuses a request it has never heard of.

use serde_json::Value;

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
    use super::*;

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
