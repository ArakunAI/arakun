//! A turn that a usage limit cut waits for the limit to reset, then continues
//! where it stopped (Claude Code's "Auto-continue when limits reset").

use std::time::Duration;

use serde_json::Value;

use super::rpc::RpcError;

/// ACP's Quota exceeded error, unstable in the v1 schema. Its data says when
/// the quota resets.
const QUOTA_EXCEEDED: i64 = -32003;
/// The furthest a reset may be for the turn to wait for it: a weekly limit can
/// be days out, and nobody expects a turn to come back then.
const MAX_WAIT: u64 = 24 * 3600;
/// Automatic continuations in a row before the turn stops waiting. A prompt
/// the user sends starts the count over.
pub const MAX_CONTINUES: u8 = 3;
/// Past the reset, so the first request lands in the new window.
const MARGIN: u64 = 30;
/// How often a wait looks at the clock. A timer alone stops while the
/// computer sleeps, and would continue late.
const POLL: u64 = 60;

/// What the agent is told when its turn continues, shown in the chat as sent.
// l10n: a prompt to the agent
pub const PROMPT: &str = "A usage limit stopped your last turn. \
                          Continue the task from where you stopped.";

/// When the limit that ended a turn resets, in unix seconds, from Claude's
/// AIR `sessionFailure`: a `limit` failure with its `resetsAt`, or else the
/// reset of the plan window the turn's `rate_limit_event` rejected
/// (`rejected`). A budget or context limit offers a new session instead, and
/// no reset ends it.
pub fn failure_reset(failure: &Value, rejected: Option<u64>) -> Option<u64> {
    if failure["category"].as_str() != Some("limit") {
        return None;
    }
    let new_session = failure["actions"]
        .as_array()
        .is_some_and(|a| a.iter().any(|a| a.as_str() == Some("new_session")));
    if new_session {
        return None;
    }
    time(&failure["resetsAt"]).or(rejected)
}

/// When the quota that failed a prompt with `-32003` resets, in unix seconds.
pub fn error_reset(e: &RpcError) -> Option<u64> {
    if e.code != QUOTA_EXCEEDED {
        return None;
    }
    time(&e.data.as_ref()?["resetsAt"])
}

/// RFC 3339, as ACP writes it, or unix seconds, as Claude Code's
/// `rate_limit_event` does.
fn time(v: &Value) -> Option<u64> {
    match v {
        Value::String(s) => crate::when::parse_iso(s),
        Value::Number(n) => n.as_f64().filter(|t| *t > 0.).map(|t| t as u64),
        _ => None,
    }
}

/// What a turn the limit ended does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Continue at `due`, unix seconds.
    Wait { due: u64 },
    /// It continued [`MAX_CONTINUES`] times already and hit the limit again.
    TooMany,
    /// The reset is more than a day out.
    TooFar,
}

/// `continued` is how many times the turn continued by itself since the user
/// last sent a prompt.
pub fn next(resets_at: u64, now: u64, continued: u8) -> Next {
    if continued >= MAX_CONTINUES {
        return Next::TooMany;
    }
    if resets_at > now + MAX_WAIT {
        return Next::TooFar;
    }
    Next::Wait {
        due: resets_at.max(now) + MARGIN,
    }
}

/// `failure` without the reset time Claude Code writes in its title ("You've
/// hit your session limit · resets 9:35pm"): the wait's notice says it, in
/// the app's clock format.
pub fn without_reset_time(failure: &str) -> String {
    let (title, details) = failure.split_once('\n').unwrap_or((failure, ""));
    let title = title.split_once(" · resets ").map_or(title, |(t, _)| t);
    if details.is_empty() {
        title.to_string()
    } else {
        format!("{title}\n{details}")
    }
}

/// How long to sleep before looking at the clock again; `None` once `due`.
pub fn sleep(due: u64, now: u64) -> Option<Duration> {
    (now < due).then(|| Duration::from_secs((due - now).min(POLL)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_usage_limit_failure_says_when_it_resets() {
        let failure = json!({
            "category": "limit",
            "severity": "error",
            "title": "You've hit your session limit · resets 3:45pm",
            "resetsAt": "2026-12-17T21:45:00.000Z",
            "actions": [],
        });
        assert_eq!(failure_reset(&failure, None), Some(1_797_543_900));
        // The adapter's rate limit kind offers a retry.
        let failure =
            json!({"category": "limit", "resetsAt": "2026-12-17T21:45:00Z", "actions": ["retry"]});
        assert_eq!(failure_reset(&failure, Some(5)), Some(1_797_543_900));
    }

    #[test]
    fn without_a_reset_time_the_rejected_window_says_it() {
        let failure = json!({"category": "limit", "title": "Usage limit reached", "actions": []});
        assert_eq!(failure_reset(&failure, Some(1_000)), Some(1_000));
        assert_eq!(failure_reset(&failure, None), None);
    }

    #[test]
    fn other_failures_do_not_wait() {
        // A budget or context limit: no reset ends it.
        let budget = json!({"category": "limit", "resetsAt": "2026-12-17T21:45:00Z", "actions": ["new_session"]});
        assert_eq!(failure_reset(&budget, Some(1_000)), None);
        let overloaded = json!({"category": "service", "resetsAt": "2026-12-17T21:45:00Z", "actions": ["retry"]});
        assert_eq!(failure_reset(&overloaded, Some(1_000)), None);
    }

    #[test]
    fn a_quota_exceeded_error_says_when_it_resets() {
        let err = |code, data| RpcError {
            code,
            message: "Quota exceeded".into(),
            data,
        };
        let data = json!({"poolId": "plan", "meterId": "five_hour", "resetsAt": "2026-12-17T21:45:00Z", "errorKind": "rate_limit"});
        assert_eq!(
            error_reset(&err(-32003, Some(data.clone()))),
            Some(1_797_543_900)
        );
        assert_eq!(
            error_reset(&err(-32003, Some(json!({"resetsAt": 1_797_543_900})))),
            Some(1_797_543_900)
        );
        assert_eq!(error_reset(&err(-32003, None)), None);
        assert_eq!(error_reset(&err(-32603, Some(data))), None);
    }

    #[test]
    fn the_turn_continues_just_after_the_reset() {
        assert_eq!(next(1_000, 400, 0), Next::Wait { due: 1_030 });
        // A reset already past: continue now, after the margin.
        assert_eq!(next(100, 400, 0), Next::Wait { due: 430 });
        assert_eq!(
            next(1_000, 400, MAX_CONTINUES - 1),
            Next::Wait { due: 1_030 }
        );
    }

    #[test]
    fn it_stops_after_three_continuations_or_a_reset_days_out() {
        assert_eq!(next(1_000, 400, MAX_CONTINUES), Next::TooMany);
        assert_eq!(next(400 + 24 * 3600 + 1, 400, 0), Next::TooFar);
        assert_eq!(
            next(400 + 24 * 3600, 400, 0),
            Next::Wait {
                due: 400 + 24 * 3600 + 30
            }
        );
    }

    #[test]
    fn the_failure_leaves_the_reset_time_to_the_wait() {
        assert_eq!(
            without_reset_time("You've hit your session limit · resets 9:35pm"),
            "You've hit your session limit"
        );
        assert_eq!(
            without_reset_time(
                "You've hit your limit · resets 9:35pm (Europe/Paris)\nUpgrade at claude.ai"
            ),
            "You've hit your limit\nUpgrade at claude.ai"
        );
        assert_eq!(
            without_reset_time("Usage limit reached"),
            "Usage limit reached"
        );
    }

    #[test]
    fn the_wait_looks_at_the_clock_every_minute() {
        assert_eq!(sleep(1_000, 400), Some(Duration::from_secs(60)));
        assert_eq!(sleep(1_000, 990), Some(Duration::from_secs(10)));
        assert_eq!(sleep(1_000, 1_000), None);
        assert_eq!(sleep(1_000, 5_000), None);
    }
}
