//! PostHog as a connection: signed in when a saved personal API key still
//! works. The row names the accounts; the PostHog tab keeps its own list of
//! sign-ins.

use gpui::SharedString;

use super::{ApiError, Region, Session};
use crate::connection::{Connection, Field, Form, Group, Problem, SignIn, Status};
use crate::connections::sessions::{self, Probe};
use crate::t;

pub const ID: &str = "posthog";

/// Who the key belongs to: every key that signs in can read it.
const WHO: &str = "/api/users/@me/";

pub struct PostHog;

impl Connection for PostHog {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Services
    }

    fn label(&self) -> SharedString {
        t!("connection-posthog")
    }

    fn check(&self) -> Status {
        sessions::status(&super::sessions(), probe)
    }

    fn sign_in(&self) -> Option<SignIn> {
        Some(SignIn::Form(Form {
            fields: vec![
                Field {
                    key: "key",
                    label: t!("connection-posthog-key"),
                    secret: true,
                    value: String::new(),
                },
                Field {
                    key: "region",
                    label: t!("connection-posthog-region"),
                    secret: false,
                    value: String::new(),
                },
            ],
        }))
    }

    /// Checks the key with PostHog and saves it, as the tab does. Not on the
    /// UI thread: it reaches PostHog and the keyring.
    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString> {
        let region = region(sessions::field(values, "region"))?;
        let s = super::sign_in_with_key(sessions::field(values, "key"), region)
            .map_err(|e| SharedString::from(e.message()))?;
        super::save_session(s).map_err(SharedString::from)
    }
}

/// The region typed: US or EU in any case, or none to try both.
fn region(typed: &str) -> Result<Option<Region>, SharedString> {
    if typed.is_empty() {
        return Ok(None);
    }
    Region::ALL
        .into_iter()
        .find(|r| r.label().eq_ignore_ascii_case(typed))
        .map(Some)
        .ok_or_else(|| t!("connection-posthog-region-unknown"))
}

/// The problem a failed PostHog call is, when it is one the row can fix.
#[allow(dead_code)] // Settings › Connections, stacked on this, shows the fix.
pub fn problem(e: &ApiError) -> Option<Problem> {
    matches!(e, ApiError::SignedOut(_)).then(|| Problem {
        connection: ID.into(),
        status: Status::Expired,
        fix: PostHog.sign_in(),
    })
}

fn probe(s: &Session) -> Probe {
    probe_with(s, super::key_for(s), |key| {
        super::fetch(&s.host, key, "GET", WHO, None).map(|r| (r.status, r.retry_after, r.text))
    })
}

/// [`probe`] with the key found and how the call is sent: Err from `send`
/// means PostHog was not reached.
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
        // Asked to wait, or a scope missing: the key itself works.
        Ok(Some(_)) | Err(ApiError::RateLimited(_) | ApiError::MissingScope(_)) => {
            Probe::Works(Some(s.email.clone()).filter(|e| !e.is_empty()))
        }
        Err(ApiError::SignedOut(_)) => Probe::Refused,
        Err(ApiError::Failed(why)) => Probe::Failed(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session {
            id: "https://eu.posthog.com#u1".into(),
            host: "https://eu.posthog.com".into(),
            email: "rik@x.dev".into(),
            name: "Rik".into(),
            credential: super::super::Credential::ApiKey {
                key: crate::secret::Secret::default(),
            },
            added_at: 1,
        }
    }

    fn row(key: Result<String, ApiError>, reply: Result<(u16, &str), ()>) -> Status {
        let reply = reply
            .map(|(status, body)| (status, None, body.to_string()))
            .map_err(|()| ApiError::Failed("connection refused".into()));
        sessions::status(&[session()], |s| {
            probe_with(s, key.clone(), |_| reply.clone())
        })
    }

    fn key() -> Result<String, ApiError> {
        Ok("phx_1".into())
    }

    #[test]
    fn a_key_posthog_takes_is_ready_with_its_account() {
        let ready = Status::Ready {
            who: Some("rik@x.dev".into()),
        };
        assert_eq!(row(key(), Ok((200, r#"{"uuid": "u1"}"#))), ready);
        assert_eq!(row(key(), Ok((429, "{}"))), ready);
    }

    #[test]
    fn a_refused_or_missing_key_is_signed_out() {
        assert_eq!(row(key(), Ok((401, "{}"))), Status::Expired);
        assert_eq!(row(key(), Ok((403, "{}"))), Status::Expired);
        let gone = row(Err(ApiError::SignedOut("no key".into())), Err(()));
        assert_eq!(gone, Status::Expired);
        assert_eq!(sessions::status::<Session>(&[], probe), Status::NeedsSignIn);
    }

    #[test]
    fn posthog_out_of_reach_is_offline() {
        assert_eq!(row(key(), Err(())), Status::Offline);
        let odd = row(key(), Ok((502, "{}")));
        assert!(matches!(odd, Status::Unknown { .. }), "{odd:?}");
    }

    #[test]
    fn the_region_is_us_eu_or_both() {
        assert_eq!(region(""), Ok(None));
        assert_eq!(region("eu"), Ok(Some(Region::Eu)));
        assert_eq!(region("US"), Ok(Some(Region::Us)));
        assert!(region("mars").is_err());
    }

    #[test]
    fn a_signed_out_error_is_the_rows_problem() {
        let p = problem(&ApiError::SignedOut("revoked".into())).unwrap();
        assert_eq!((p.connection.as_str(), &p.status), (ID, &Status::Expired));
        assert!(matches!(p.fix, Some(SignIn::Form(f)) if f.fields.len() == 2));
        assert_eq!(problem(&ApiError::Failed("x".into())), None);
    }
}
