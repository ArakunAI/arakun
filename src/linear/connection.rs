//! Linear as a connection: signed in when a saved personal API key still
//! works. The row names the workspaces; the Linear tab keeps its own list of
//! sign-ins.

use gpui::SharedString;
use serde_json::json;

use super::{ApiError, Session};
use crate::connection::{Connection, Field, Form, Group, Problem, SignIn, Status};
use crate::connections::sessions::{self, Probe};
use crate::t;

pub const ID: &str = "linear";

/// The smallest call a key must be good for.
const WHO: &str = "query { viewer { id } }";

pub struct Linear;

impl Connection for Linear {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Services
    }

    fn label(&self) -> SharedString {
        t!("connection-linear")
    }

    fn check(&self) -> Status {
        sessions::status(&super::sessions(), probe)
    }

    fn sign_in(&self) -> Option<SignIn> {
        Some(SignIn::Form(Form {
            fields: vec![Field {
                key: "key",
                label: t!("connection-linear-key"),
                secret: true,
                value: String::new(),
            }],
        }))
    }

    /// Checks the key with Linear and saves it, as the tab does. Not on the
    /// UI thread: it reaches Linear and the keyring.
    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString> {
        let s = super::sign_in_with_key(sessions::field(values, "key"))
            .map_err(|e| SharedString::from(e.message()))?;
        super::save_session(s).map_err(SharedString::from)
    }
}

/// The problem a failed Linear call is, when it is one the row can fix.
#[allow(dead_code)] // Settings › Connections, stacked on this, shows the fix.
pub fn problem(e: &ApiError) -> Option<Problem> {
    (*e == ApiError::SignedOut).then(|| Problem {
        connection: ID.into(),
        status: Status::Expired,
        fix: Linear.sign_in(),
    })
}

/// Asks Linear who `s` is. The workspace's name is the one saved with it.
fn probe(s: &Session) -> Probe {
    if let Some((status, text)) = super::fixture::reply(WHO) {
        return probe_with(s, Ok(String::new()), |_| Ok((status, None, text)));
    }
    probe_with(s, super::key_for(s), |key| {
        arakun_core::linear::send(key, WHO, json!({}))
    })
}

/// [`probe`] with the key found and how the query is sent: Err from `send`
/// means Linear was not reached.
fn probe_with(
    s: &Session,
    key: Result<String, ApiError>,
    send: impl FnOnce(&str) -> Result<(u16, Option<String>, String), ApiError>,
) -> Probe {
    let answer = key.and_then(|key| {
        let Ok((status, retry, text)) = send(&key) else {
            return Ok(None);
        };
        super::answer(status, retry.as_deref(), &text, crate::model::unix_now()).map(Some)
    });
    match answer {
        Ok(None) => Probe::Unreachable,
        // Limited: the key works, Linear only asks to wait.
        Ok(Some(_)) | Err(ApiError::Limited { .. }) => {
            Probe::Works(Some(s.workspace.clone()).filter(|w| !w.is_empty()))
        }
        Err(ApiError::SignedOut) => Probe::Refused,
        Err(ApiError::Failed(why)) => Probe::Failed(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(workspace: &str) -> Session {
        Session {
            id: format!("{workspace}#u1"),
            user_id: "u1".into(),
            name: "Rik".into(),
            email: "r@x.dev".into(),
            workspace_id: workspace.into(),
            workspace: workspace.into(),
            url_key: workspace.to_lowercase(),
            credential: super::super::Credential::ApiKey {
                key: crate::secret::Secret::default(),
            },
            added_at: 1,
        }
    }

    /// The row with one saved sign-in whose query Linear answers so.
    fn row(key: Result<String, ApiError>, reply: Result<(u16, serde_json::Value), ()>) -> Status {
        let s = [session("Arakun")];
        let reply = reply
            .map(|(status, body)| (status, None, body.to_string()))
            .map_err(|()| ApiError::Failed("connection refused".into()));
        sessions::status(&s, |s| probe_with(s, key.clone(), |_| reply.clone()))
    }

    fn key() -> Result<String, ApiError> {
        Ok("lin_api_1".into())
    }

    #[test]
    fn a_key_linear_takes_is_ready_with_its_workspace() {
        let ready = Status::Ready {
            who: Some("Arakun".into()),
        };
        let ok = json!({"data": {"viewer": {"id": "u1"}}});
        assert_eq!(row(key(), Ok((200, ok))), ready);
        // Asked to wait is still a key that works.
        assert_eq!(row(key(), Ok((429, json!({})))), ready);
    }

    #[test]
    fn a_refused_or_missing_key_is_signed_out() {
        assert_eq!(row(key(), Ok((401, json!({})))), Status::Expired);
        let gone = row(Err(ApiError::SignedOut), Err(()));
        assert_eq!(gone, Status::Expired);
        assert_eq!(sessions::status::<Session>(&[], probe), Status::NeedsSignIn);
    }

    #[test]
    fn linear_out_of_reach_is_offline() {
        assert_eq!(row(key(), Err(())), Status::Offline);
        let odd = row(key(), Ok((500, json!({}))));
        assert!(matches!(odd, Status::Unknown { .. }), "{odd:?}");
    }

    #[test]
    fn a_signed_out_error_is_the_rows_problem() {
        let p = problem(&ApiError::SignedOut).unwrap();
        assert_eq!((p.connection.as_str(), &p.status), (ID, &Status::Expired));
        assert!(matches!(p.fix, Some(SignIn::Form(f)) if f.fields[0].secret));
        assert_eq!(problem(&ApiError::Failed("x".into())), None);
    }

    #[test]
    fn an_empty_key_is_refused_before_linear_is_asked() {
        assert!(Linear.submit(&[("key", "  ")]).is_err());
    }
}
