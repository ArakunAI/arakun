//! The Arakun account as a connection: the sign-in Teams, the relay, cloud
//! environments and the phone use. It signs in with GitHub's device flow, apart
//! from the GitHub CLI's session; the row says when the two are different
//! GitHub users.

use std::sync::Arc;

use gpui::SharedString;

use super::api::{self, ApiError, Me};
use crate::connection::github::{self, GitHubCli, OtherUser};
use crate::connection::{Connection, Group, SignIn, Status};
use crate::t;

pub const ID: &str = "arakun-account";

pub struct ArakunAccount;

impl Connection for ArakunAccount {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Code
    }

    fn label(&self) -> SharedString {
        t!("connection-arakun-account")
    }

    fn check(&self) -> Status {
        status(stored(), me, || GitHubCli::new().user())
    }

    fn sign_in(&self) -> Option<SignIn> {
        Some(SignIn::DeviceCode)
    }
}

/// The account's GitHub user, for the GitHub CLI's row to compare with. An
/// account made by email has none.
pub fn github_user() -> OtherUser {
    Arc::new(|| match status(stored(), me, || None) {
        Status::Ready { who } => who,
        _ => None,
    })
}

/// The stored session: Err when the keyring could not say, so a locked
/// keyring is not "signed out".
fn stored() -> Result<Option<String>, String> {
    if let Some(path) = super::fixture() {
        return Ok(Some(path.to_string_lossy().into_owned()));
    }
    let found = crate::platform::keyring::read(&super::session_account()).map_err(String::from)?;
    Ok(found.filter(|s| super::session_ok(s)))
}

/// Who the session belongs to, asked of the server (or read from the fixture,
/// whose path stands in for the session).
fn me(session: &str) -> Result<Me, ApiError> {
    if super::fixture().is_some() {
        return super::read_fixture(std::path::Path::new(session));
    }
    let base = api::base_url().map_err(ApiError::Local)?;
    api::me(&base, session)
}

/// How the account stands, from its stored session, the server's answer and
/// the GitHub CLI's user.
fn status(
    stored: Result<Option<String>, String>,
    me: impl FnOnce(&str) -> Result<Me, ApiError>,
    gh_user: impl FnOnce() -> Option<String>,
) -> Status {
    let session = match stored {
        Ok(Some(s)) => s,
        Ok(None) => return Status::NeedsSignIn,
        Err(why) => return Status::Unknown { why: why.into() },
    };
    match me(&session) {
        Ok(me) => {
            let gh = (!me.login.contains('@')).then(gh_user).flatten();
            Status::Ready {
                who: Some(github::who(me.login, gh.as_deref(), true)),
            }
        }
        // The server ended the session.
        Err(ApiError::Unauthorized) => Status::Expired,
        Err(ApiError::Network(_)) => Status::Offline,
        Err(e) => Status::Unknown {
            why: e.to_string().into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(login: &str) -> Result<Me, ApiError> {
        Ok(Me {
            github_id: 1,
            login: login.into(),
            flags: Vec::new(),
            notices: Vec::new(),
        })
    }

    fn signed_in() -> Result<Option<String>, String> {
        Ok(Some("session".into()))
    }

    #[test]
    fn no_session_needs_a_sign_in_and_a_locked_keyring_is_unknown() {
        let never = |_: &str| -> Result<Me, ApiError> { panic!("asked the server") };
        assert_eq!(status(Ok(None), never, || None), Status::NeedsSignIn);
        assert!(matches!(
            status(Err("locked".into()), never, || None),
            Status::Unknown { .. }
        ));
    }

    #[test]
    fn the_server_decides_and_offline_is_not_signed_out() {
        let ended = |_: &str| Err(ApiError::Unauthorized);
        assert_eq!(status(signed_in(), ended, || None), Status::Expired);
        let offline = |_: &str| Err(ApiError::Network("timed out".into()));
        assert_eq!(status(signed_in(), offline, || None), Status::Offline);
        assert_eq!(
            status(signed_in(), |_| me("octocat"), || None),
            Status::Ready {
                who: Some("octocat".into())
            }
        );
    }

    #[test]
    fn a_different_gh_user_is_named() {
        let Status::Ready { who: Some(who) } =
            status(signed_in(), |_| me("octocat"), || Some("hubot".into()))
        else {
            panic!("not ready");
        };
        assert!(who.contains("octocat") && who.contains("hubot"), "{who}");
        assert_eq!(
            status(signed_in(), |_| me("octocat"), || Some("octocat".into())),
            Status::Ready {
                who: Some("octocat".into())
            }
        );
    }

    #[test]
    fn an_account_made_by_email_is_not_compared() {
        let asked = std::cell::Cell::new(false);
        let ready = status(
            signed_in(),
            |_| me("rik@example.com"),
            || {
                asked.set(true);
                Some("octocat".into())
            },
        );
        assert_eq!(
            ready,
            Status::Ready {
                who: Some("rik@example.com".into())
            }
        );
        assert!(!asked.get());
    }
}
