//! Signing in to a Doop instance in the browser, with the flow its MCP server
//! asks of every client (`arakun_core::oauth`), and what the tab says of it.

use crate::t;
use arakun_core::oauth::{self, Meta, Pages};

pub use arakun_core::oauth::Tokens;

use super::{Credential, Error, Session, host_label, mcp_url};

/// What the tab asks for: who the user is, and a token that can be renewed.
const SCOPES: [&str; 4] = ["openid", "profile", "email", "offline_access"];

/// Why it failed, as the tab says it.
fn worded(host: &str, e: oauth::Error) -> Error {
    let host = host_label(host);
    let said = match e {
        oauth::Error::Expired => return Error::SignedOut(t!("doop-oauth-expired").to_string()),
        oauth::Error::NoSignIn => t!("doop-oauth-no-browser-sign-in", host = host),
        oauth::Error::NoRegister => t!("doop-oauth-no-register", host = host),
        oauth::Error::Register(why) => t!("doop-oauth-register-failed", host = host, why = why),
        oauth::Error::Listen(error) => t!("doop-oauth-listen-failed", error = error),
        oauth::Error::Random(error) => t!("doop-oauth-no-random", error = error),
        oauth::Error::Canceled => t!("doop-sign-in-canceled"),
        oauth::Error::TimedOut => t!("doop-oauth-timed-out"),
        oauth::Error::Refused(why) => t!("doop-oauth-not-approved", why = why),
        oauth::Error::Unfinished(why) => t!("doop-oauth-unfinished", host = host, why = why),
        oauth::Error::Renew(why) => t!("doop-oauth-renew-failed", why = why),
        oauth::Error::Unreachable(error) => t!("doop-unreachable", error = error),
    };
    Error::Failed(said.to_string())
}

/// Trades the refresh token for a new access token.
pub(super) fn refresh(host: &str, t: &Tokens) -> Result<Tokens, Error> {
    oauth::refresh(t).map_err(|e| worded(host, e))
}

/// Who the token belongs to: (subject, email, name), empty where unknown.
fn who(meta: &Meta, access: &str) -> (String, String, String) {
    let Some(url) = &meta.userinfo else {
        return Default::default();
    };
    let Ok((200..=299, v)) = oauth::get_json(url, Some(access)) else {
        return Default::default();
    };
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    (s("sub"), s("email"), s("name"))
}

/// Signs in to `host` in the browser: `open` gets the address to show, and
/// the call returns once the user approved or refused, or `canceled` says so.
pub fn sign_in(
    host: &str,
    canceled: &dyn Fn() -> bool,
    open: impl FnOnce(&str),
) -> Result<Session, Error> {
    let failed = |e| worded(host, e);
    let server = oauth::safe_address(&mcp_url(host)).ok_or(oauth::Error::NoSignIn);
    let meta = server
        .and_then(|server| oauth::discover(&server, None))
        .map_err(failed)?
        .asking(&SCOPES);
    let pages = Pages {
        done: t!("doop-oauth-page-signed-in"),
        refused: t!("doop-oauth-page-not-approved"),
    };
    let tokens = oauth::sign_in(&meta, pages, canceled, open).map_err(failed)?;
    let (sub, email, name) = who(&meta, tokens.access.expose());
    let mark = [sub.as_str(), email.as_str(), tokens.client_id.as_str()]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .to_string();
    Ok(Session {
        id: format!("{host}#{mark}"),
        host: host.to_string(),
        email,
        name,
        credential: Credential::OAuth { tokens },
        added_at: crate::model::unix_now(),
    })
}
