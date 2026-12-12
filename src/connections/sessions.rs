//! What the services that keep sign-ins of their own share: Linear, PostHog,
//! Doop and arakun-pilot each ask the service with every saved sign-in, and
//! the row stands as the best of the answers.

use crate::connection::Status;

/// What asking the service with one saved sign-in found.
#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    /// It works, as this workspace or account.
    Works(Option<String>),
    /// The service refused it: revoked, or ran out.
    Refused,
    /// The service could not be reached.
    Unreachable,
    Failed(String),
}

/// How a service stands from its saved sign-ins. One that works makes it
/// Ready, named by every one that works; the tab shows the rest. Without one
/// that works, a refused sign-in comes first: the person can fix it.
pub fn status<S>(sessions: &[S], probe: impl Fn(&S) -> Probe) -> Status {
    if sessions.is_empty() {
        return Status::NeedsSignIn;
    }
    let probes: Vec<Probe> = sessions.iter().map(probe).collect();
    let who: Vec<String> = probes
        .iter()
        .filter_map(|p| match p {
            Probe::Works(who) => Some(who.clone().unwrap_or_default()),
            _ => None,
        })
        .collect();
    if !who.is_empty() {
        let who: Vec<String> = who.into_iter().filter(|w| !w.is_empty()).collect();
        return Status::Ready {
            who: (!who.is_empty()).then(|| who.join(", ")),
        };
    }
    if probes.contains(&Probe::Refused) {
        return Status::Expired;
    }
    if probes.contains(&Probe::Unreachable) {
        return Status::Offline;
    }
    // Only failures are left.
    let why = probes.into_iter().find_map(|p| match p {
        Probe::Failed(why) => Some(why),
        _ => None,
    });
    Status::Unknown {
        why: why.unwrap_or_default().into(),
    }
}

/// The value typed into the form's field `key`, trimmed; empty when there is
/// none.
pub fn field<'a>(values: &[(&str, &'a str)], key: &str) -> &'a str {
    values
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("", |(_, v)| v.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(probes: &[Probe]) -> Status {
        status(probes, Probe::clone)
    }

    #[test]
    fn no_sign_in_needs_one() {
        assert_eq!(of(&[]), Status::NeedsSignIn);
    }

    #[test]
    fn one_that_works_is_ready_and_names_each_that_works() {
        let a = Probe::Works(Some("Arakun".into()));
        let b = Probe::Works(Some("Other".into()));
        assert_eq!(
            of(&[a.clone(), Probe::Refused, b]),
            Status::Ready {
                who: Some("Arakun, Other".into())
            }
        );
        assert_eq!(of(&[Probe::Works(None)]), Status::Ready { who: None });
    }

    #[test]
    fn a_refused_sign_in_has_expired_and_comes_before_offline() {
        assert_eq!(of(&[Probe::Refused]), Status::Expired);
        assert_eq!(of(&[Probe::Unreachable, Probe::Refused]), Status::Expired);
    }

    #[test]
    fn offline_is_never_signed_out() {
        assert_eq!(of(&[Probe::Unreachable]), Status::Offline);
        assert_eq!(
            of(&[Probe::Failed("odd".into()), Probe::Unreachable]),
            Status::Offline
        );
        assert_eq!(
            of(&[Probe::Failed("odd".into())]),
            Status::Unknown { why: "odd".into() }
        );
    }

    #[test]
    fn a_field_is_found_by_its_key() {
        let values = [("key", " lin_api_1 "), ("region", "")];
        assert_eq!(field(&values, "key"), "lin_api_1");
        assert_eq!(field(&values, "region"), "");
        assert_eq!(field(&values, "host"), "");
    }
}
