//! Asking for Teams, from each place an account without it ends up: the
//! Profile dialog, the sign-in dialog once signed in, and a Team tab left
//! open. One line on what Teams is and where the request stands, and a
//! "Request access" button while the account may ask.

use gpui::{App, Entity, prelude::*};

use super::{Teams, TeamsRequest};
use crate::ui::{self, ButtonKind};

/// What Teams is, for an account that has never seen it.
pub const WHAT: &str =
    "Teams gives your team end-to-end encrypted channels in Arakun, for people and their agents.";

/// What Teams is and where the account's request stands.
pub fn line(r: &TeamsRequest, now: u64) -> String {
    let Some(a) = &r.access else {
        return format!("{WHAT} We turn it on by hand for now.");
    };
    match a.status.as_str() {
        "pending" => "You asked for Teams. We look at each request by hand and send a notice when it is decided.".into(),
        "granted" => "Teams is on for your account.".into(),
        _ if !a.github => format!("{WHAT} Asking needs a GitHub account linked to your Arakun account. Link one in Settings › Account."),
        "declined" => match a.retry_at.filter(|t| *t > now) {
            Some(t) => {
                let days = (t - now).div_ceil(86_400);
                format!(
                    "You asked for Teams, and it was not turned on this time. You can ask again in {} {}.",
                    days,
                    if days == 1 { "day" } else { "days" }
                )
            }
            None => format!("{WHAT} It was not turned on last time, but you can ask again."),
        },
        _ => format!("{WHAT} We turn it on by hand for now."),
    }
}

/// The line to show: what went wrong with the last ask, or else `line`.
pub fn message(r: &TeamsRequest, now: u64) -> String {
    match &r.error {
        // The server's words, which may hold what redaction hides.
        Some(e) => crate::redact::text(e).into_owned(),
        None => line(r, now),
    }
}

/// Whether the account may ask now. Before the server said where the request
/// stands, asking is allowed: the server refuses what it must.
pub fn can_ask(r: &TeamsRequest, now: u64) -> bool {
    r.access
        .as_ref()
        .is_none_or(|a| a.github && crate::servers_view::can_ask(a, now))
}

/// The "Request access" button, while the account may ask.
pub fn button(
    id: &'static str,
    teams: &Entity<Teams>,
    cx: &App,
) -> Option<gpui::Stateful<gpui::Div>> {
    let r = teams.read(cx).request();
    if !can_ask(r, crate::model::unix_now()) {
        return None;
    }
    let busy = r.busy;
    let teams = teams.clone();
    Some(
        ui::button(
            id,
            if busy { "Asking…" } else { "Request access" },
            ButtonKind::Primary,
            !busy,
        )
        .on_click(move |_, _, cx| teams.update(cx, |t, cx| t.ask_for_teams(cx))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::CloudAccess;

    fn request(status: &str, retry_at: Option<u64>, github: bool) -> TeamsRequest {
        TeamsRequest {
            access: Some(CloudAccess {
                status: status.into(),
                requested_at: None,
                decided_at: None,
                retry_at,
                github,
            }),
            busy: false,
            error: None,
        }
    }

    #[test]
    fn says_what_teams_is_until_the_account_has_asked() {
        assert!(line(&TeamsRequest::default(), 0).starts_with(WHAT));
        assert!(line(&request("none", None, true), 0).starts_with(WHAT));
        assert!(!line(&request("pending", None, true), 0).contains(WHAT));
    }

    #[test]
    fn a_decline_counts_the_days_until_the_account_may_ask_again() {
        let r = request("declined", Some(100 + 2 * 86_400 - 5), true);
        assert!(
            line(&r, 100).ends_with("ask again in 2 days."),
            "{}",
            line(&r, 100)
        );
        assert!(!can_ask(&r, 100));
        assert!(can_ask(&r, 100 + 2 * 86_400));
        assert!(line(&request("declined", Some(50), true), 100).contains("you can ask again"));
    }

    #[test]
    fn asks_only_when_the_server_would_take_it() {
        assert!(can_ask(&TeamsRequest::default(), 0));
        assert!(can_ask(&request("none", None, true), 0));
        assert!(!can_ask(&request("pending", None, true), 0));
        assert!(!can_ask(&request("granted", None, true), 0));
        // Without GitHub the server answers 403: the line says to link it.
        assert!(!can_ask(&request("none", None, false), 0));
        assert!(line(&request("none", None, false), 0).contains("Link one in Settings › Account"));
    }
}
