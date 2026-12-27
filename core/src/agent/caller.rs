//! Which session a sandboxed agent's `arakun agent` comes from.
//!
//! Every sandboxed agent reaches the same socket, and what a request says of
//! its sender (`ARAKUN_SESSION`, the folder it ran in) is the sender's word.
//! So a sandboxed session's agent starts with a random token in its
//! environment, the `arakun` command sends it with each `agent` request, and
//! the window takes the caller from it. `secret::Route` names a session for
//! the secrets card the same way.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

/// Holds the token in the agent's environment.
pub const VAR: &str = "ARAKUN_CALLER";
/// Marks the token where it travels: the last argument of an `agent` request.
/// Not a field of `Request`, which private modules build too.
const ARG: &str = "caller=";

static TOKENS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

fn tokens() -> MutexGuard<'static, HashMap<String, String>> {
    TOKENS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A session's token while its agent runs. Dropping it ends it: a request
/// that still carries it names nobody.
#[derive(Debug)]
pub struct Token(String);

impl Token {
    /// A new token for session `id`. `None` when the OS has no random bytes.
    pub fn open(id: &str) -> Option<Self> {
        let token = super::secret::random_hex(16)?;
        tokens().insert(token.clone(), id.to_string());
        Some(Self(token))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        tokens().remove(&self.0);
    }
}

/// The session `token` was made for. `None` for one that ended or never was.
pub fn session_of(token: &str) -> Option<String> {
    tokens().get(token).cloned()
}

/// An `agent` request's arguments with `token` at their end: the one Arakun
/// put in this process's environment ([`VAR`]), when it did.
pub fn signed(mut args: Vec<String>, token: Option<String>) -> Vec<String> {
    if let Some(token) = token.filter(|t| !t.trim().is_empty()) {
        args.push(format!("{ARG}{}", token.trim()));
    }
    args
}

/// Takes the token off the end of an `agent` request's arguments. `None`,
/// and the arguments as they were, when the request carries none.
pub fn take(args: &mut Vec<String>) -> Option<String> {
    let token = args.last()?.strip_prefix(ARG)?.to_string();
    args.pop();
    Some(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn a_token_names_its_session_until_its_agent_is_gone() {
        let token = Token::open("s-captain").expect("random bytes");
        let text = token.as_str().to_string();
        assert_eq!(text.len(), 32, "16 random bytes, in hex");
        assert_eq!(session_of(&text).as_deref(), Some("s-captain"));
        drop(token);
        assert_eq!(session_of(&text), None);
    }

    #[test]
    fn two_sessions_never_share_a_token() {
        let (a, b) = (Token::open("s-a").unwrap(), Token::open("s-b").unwrap());
        assert_ne!(a.as_str(), b.as_str());
        assert_eq!(session_of(a.as_str()).as_deref(), Some("s-a"));
        assert_eq!(session_of(b.as_str()).as_deref(), Some("s-b"));
    }

    #[test]
    fn a_made_up_token_names_nobody() {
        let _real = Token::open("s-captain").unwrap();
        assert_eq!(session_of("s-captain"), None, "a session's id is no token");
        assert_eq!(session_of(""), None);
        assert_eq!(session_of(&"0".repeat(32)), None);
    }

    #[test]
    fn the_token_travels_as_the_requests_last_argument() {
        let sent = signed(args(&["send", "s-1", "go on"]), Some(" abc123\n".into()));
        assert_eq!(sent, args(&["send", "s-1", "go on", "caller=abc123"]));
        let mut got = sent;
        assert_eq!(take(&mut got).as_deref(), Some("abc123"));
        assert_eq!(got, args(&["send", "s-1", "go on"]));
    }

    #[test]
    fn a_request_without_a_token_stays_as_it_is() {
        // Outside the sandbox Arakun gives no token, and the command sends none.
        let plain = args(&["status", "s-1"]);
        assert_eq!(signed(plain.clone(), None), plain);
        assert_eq!(signed(plain.clone(), Some("  ".into())), plain);
        let mut got = plain.clone();
        assert_eq!(take(&mut got), None);
        assert_eq!(got, plain);
        // Only the last argument is read: a prompt may say anything.
        let mut text = args(&["send", "s-1", "caller=abc", "more"]);
        assert_eq!(take(&mut text), None);
        assert_eq!(text.len(), 4);
    }
}
