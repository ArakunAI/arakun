//! Doop as a connection: signed in when a saved sign-in can still list an
//! instance's tools. The row offers the pasted agent key: the browser
//! sign-in needs a listener on this machine for the whole sign-in, which the
//! Doop tab runs and a link alone can't.

use gpui::SharedString;
use serde_json::json;

use super::{Credential, Error, Session};
use crate::connection::{Connection, Field, Form, Group, Problem, SignIn, Status};
use crate::connections::sessions::{self, Probe};
use crate::t;

pub const ID: &str = "doop";

pub struct Doop;

impl Connection for Doop {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Services
    }

    fn label(&self) -> SharedString {
        t!("connection-doop")
    }

    fn check(&self) -> Status {
        sessions::status(&super::sessions(), probe)
    }

    fn sign_in(&self) -> Option<SignIn> {
        Some(SignIn::Form(Form {
            fields: vec![
                Field {
                    key: "host",
                    label: t!("connection-doop-host"),
                    secret: false,
                    value: super::DEFAULT_HOST.into(),
                },
                Field {
                    key: "key",
                    label: t!("doop-account-agent-key"),
                    secret: true,
                    value: String::new(),
                },
            ],
        }))
    }

    /// Checks the agent key with the instance and saves it, as the tab does.
    /// Not on the UI thread: it reaches the instance and the keyring.
    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString> {
        let host = match sessions::field(values, "host") {
            "" => super::DEFAULT_HOST.to_string(),
            typed => super::normalize_host(typed)?,
        };
        let key = sessions::field(values, "key");
        if key.is_empty() {
            return Err(t!("connection-doop-no-key"));
        }
        let s = super::sign_in_with_key(&host, key).map_err(|e| SharedString::from(e.message()))?;
        super::save_session(s).map_err(SharedString::from)
    }
}

/// The problem a failed Doop call is, when it is one the row can fix.
#[allow(dead_code)] // Settings › Connections, stacked on this, shows the fix.
pub fn problem(e: &Error) -> Option<Problem> {
    matches!(e, Error::SignedOut(_)).then(|| Problem {
        connection: ID.into(),
        status: Status::Expired,
        fix: Doop.sign_in(),
    })
}

fn probe(s: &Session) -> Probe {
    let message = super::request("tools/list", json!({}));
    if super::fixture::on() {
        return Probe::Works(Some(who(s)));
    }
    probe_with(
        s,
        |refused| super::token(s, refused),
        |token| super::post(&s.host, token, &message),
    )
}

/// [`probe`] with how a token is had and how the call is sent: Err from
/// `send` means the instance was not reached. A refused OAuth token is
/// traded once for a new one, as every call does.
fn probe_with(
    s: &Session,
    token: impl Fn(Option<&str>) -> Result<String, Error>,
    send: impl Fn(&str) -> Result<(u16, String), Error>,
) -> Probe {
    let asked = |refused: Option<&str>| -> Result<Option<(String, u16, String)>, Error> {
        let token = token(refused)?;
        Ok(send(&token)
            .ok()
            .map(|(status, text)| (token, status, text)))
    };
    let mut reply = asked(None);
    let refused = match &reply {
        Ok(Some((first, 401, _))) if matches!(s.credential, Credential::OAuth { .. }) => {
            Some(first.clone())
        }
        _ => None,
    };
    if let Some(first) = refused {
        reply = asked(Some(&first));
    }
    let answer = reply.and_then(|r| match r {
        Some((_, status, text)) => super::answer(&s.host, status, &text).map(Some),
        None => Ok(None),
    });
    match answer {
        Ok(Some(_)) => Probe::Works(Some(who(s))),
        Ok(None) => Probe::Unreachable,
        Err(Error::SignedOut(_)) => Probe::Refused,
        Err(Error::Failed(why)) => Probe::Failed(why),
    }
}

/// The email or name, else the instance: an agent key has neither.
fn who(s: &Session) -> String {
    [&s.email, &s.name]
        .into_iter()
        .find(|w| !w.is_empty())
        .cloned()
        .unwrap_or_else(|| super::host_label(&s.host).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(credential: Credential) -> Session {
        Session {
            id: "https://doop.design#key:1".into(),
            host: super::super::DEFAULT_HOST.into(),
            email: String::new(),
            name: String::new(),
            credential,
            added_at: 1,
        }
    }

    fn key() -> Credential {
        Credential::AgentKey {
            key: crate::secret::Secret::default(),
        }
    }

    const TOOLS: &str = r#"{"jsonrpc": "2.0", "id": 1, "result": {"tools": []}}"#;

    fn row(s: Session, replies: &[Result<(u16, &str), ()>]) -> Status {
        let sent = std::cell::Cell::new(0);
        let send = |_: &str| {
            let at = sent.get();
            sent.set(at + 1);
            replies[at]
                .map(|(status, text)| (status, text.to_string()))
                .map_err(|()| Error::Failed("connection refused".into()))
        };
        sessions::status(&[s], |s| probe_with(s, |_| Ok("t".into()), send))
    }

    #[test]
    fn a_sign_in_the_instance_takes_is_ready() {
        let ready = Status::Ready {
            who: Some("doop.design".into()),
        };
        assert_eq!(row(session(key()), &[Ok((200, TOOLS))]), ready);
        let mut named = session(key());
        named.email = "rik@x.dev".into();
        assert_eq!(
            row(named, &[Ok((200, TOOLS))]),
            Status::Ready {
                who: Some("rik@x.dev".into())
            }
        );
    }

    #[test]
    fn a_refused_sign_in_has_expired() {
        assert_eq!(row(session(key()), &[Ok((401, "{}"))]), Status::Expired);
        let removed = sessions::status(&[session(key())], |s| {
            probe_with(
                s,
                |_| Err(Error::SignedOut("removed".into())),
                |_: &str| -> Result<(u16, String), Error> { unreachable!() },
            )
        });
        assert_eq!(removed, Status::Expired);
    }

    #[test]
    fn a_refused_oauth_token_is_renewed_once() {
        let tokens: super::super::oauth::Tokens =
            serde_json::from_value(json!({"client_id": "c", "token_endpoint": "https://doop.design/token", "access": "a", "expires_at": 0}))
                .unwrap();
        let s = session(Credential::OAuth { tokens });
        let renewed = [Ok((401, "{}")), Ok((200, TOOLS))];
        assert!(row(s.clone(), &renewed).is_ready());
        assert_eq!(row(s, &[Ok((401, "{}")), Ok((401, "{}"))]), Status::Expired);
    }

    #[test]
    fn an_instance_out_of_reach_is_offline() {
        assert_eq!(row(session(key()), &[Err(())]), Status::Offline);
    }

    #[test]
    fn a_signed_out_error_is_the_rows_problem() {
        let p = problem(&Error::SignedOut("refused".into())).unwrap();
        assert_eq!((p.connection.as_str(), &p.status), (ID, &Status::Expired));
        assert!(matches!(p.fix, Some(SignIn::Form(f)) if f.fields[1].secret));
        assert_eq!(problem(&Error::Failed("x".into())), None);
    }

    #[test]
    fn a_form_without_a_key_is_refused_before_the_instance_is_asked() {
        assert!(Doop.submit(&[("host", ""), ("key", " ")]).is_err());
        assert!(Doop.submit(&[("host", "ftp://x"), ("key", "k")]).is_err());
    }
}
