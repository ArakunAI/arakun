//! What a message costs once a Claude Code session's prompt cache has
//! expired. The provider keeps the conversation cached for an hour after its
//! last use on a claude.ai plan; after that, the next message sends all of it
//! again as a cache write. On a long session that is a large part of the
//! 5-hour limit, so the composer says so before the message goes.
//!
//! The share of the limit is measured, not guessed: what the seat's turns in
//! the 5-hour window as last read cost at API prices (Claude Code reports it,
//! `ledger::Turn::cost`), against how full that window was. Claude Code's own
//! figure is internal to the CLI and its ACP adapter does not pass it on.

use crate::agent::ledger::Turn;
use crate::agent::plan::{PlanUsage, Seats};
use crate::agent::{AgentKind, seats};
use crate::usage_history;

/// How long the provider keeps a claude.ai plan session's cache after its
/// last use. Claude Code asks for the one-hour cache on a plan.
pub const CACHE_TTL: u64 = 60 * 60;
/// The 5-hour window, in seconds.
const WINDOW: u64 = 5 * 60 * 60;
/// From this share of the 5-hour limit a resume is worth a word first.
const NOTABLE_PERCENT: f64 = 5.;
/// Without a share to go by, a context this large is worth a word on its own.
const NOTABLE_TOKENS: u64 = 200_000;
/// Below this much of the window used, the cost per percent is too rough to
/// tell anyone.
const MIN_MEASURED_PERCENT: u64 = 3;
/// A cache write that lasts an hour costs twice the model's input price.
const HOUR_WRITE: f64 = 2.;
/// About half of what one percent of a Pro plan's 5-hour window holds at API
/// prices; Max 5x and 20x hold five and twenty times as much. The log has
/// only Arakun's turns, while claude.ai, the CLI and Claude Desktop fill the
/// same window: a measure below this says Arakun's turns explain less than
/// about half of the window, and a share worked out from them would read
/// far too high (a small resume as "100%"). Then the notice gives tokens only.
const LEAST_USD_PER_PERCENT: f64 = 0.03;

/// A resume worth a word before it goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Cold {
    /// Seconds since the model last answered.
    pub idle: u64,
    /// What goes out again: the context as last reported.
    pub tokens: u64,
    /// About how much of the 5-hour limit that takes, 0-100, when known.
    pub percent: Option<u64>,
}

/// What the session knows about itself.
#[derive(Clone, Copy, Debug)]
pub struct Session<'a> {
    pub replied_at: Option<u64>,
    pub context_tokens: Option<u64>,
    pub model: Option<&'a str>,
}

/// The resume to warn about, if the cache has expired and sending again
/// would take a notable share of the limit (or, without a share, a large
/// context). `usd_per_percent` is [`usd_per_percent`]'s measure.
pub fn check(now: u64, s: Session, usd_per_percent: Option<f64>) -> Option<Cold> {
    let idle = now.saturating_sub(s.replied_at?);
    if idle <= CACHE_TTL {
        return None;
    }
    let tokens = s.context_tokens.filter(|&t| t > 0)?;
    let percent = s
        .model
        .and_then(usage_history::price)
        .zip(usd_per_percent)
        .map(|(p, rate)| tokens as f64 / 1e6 * p.input * HOUR_WRITE / rate);
    let notable = match percent {
        Some(p) => p >= NOTABLE_PERCENT,
        None => tokens >= NOTABLE_TOKENS,
    };
    notable.then(|| Cold {
        idle,
        tokens,
        percent: percent.map(|p| (p.round() as u64).min(100)),
    })
}

/// What one percent of the seat's 5-hour limit costs at API prices: its
/// Claude turns in the window as last read, against how full it was then.
/// `on_seat` says which sessions ran on the seat.
pub fn usd_per_percent(
    usage: &PlanUsage,
    turns: &[Turn],
    on_seat: impl Fn(&str) -> bool,
) -> Option<f64> {
    let window = usage.five_hour_window()?;
    if window.percent < MIN_MEASURED_PERCENT {
        return None;
    }
    let start = window.resets_at?.checked_sub(WINDOW)?;
    let cost: f64 = turns
        .iter()
        .filter(|t| t.agent == AgentKind::Claude && t.cost_estimate)
        .filter(|t| (start..=usage.at).contains(&t.at) && on_seat(&t.session))
        .map(|t| t.cost)
        .sum();
    let rate = cost / window.percent as f64;
    (rate >= LEAST_USD_PER_PERCENT * plan_scale(&usage.tier)).then_some(rate)
}

/// How many times Pro's 5-hour window the plan's holds, from its tier
/// (`default_claude_max_5x`); 1 when the tier says nothing.
fn plan_scale(tier: &str) -> f64 {
    if tier.contains("max_20x") {
        20.
    } else if tier.contains("max_5x") {
        5.
    } else {
        1.
    }
}

/// The seat a session saved without one runs on: the one Claude Code runs on
/// now, so its turns count with that seat's.
pub fn seat_name(seat: Option<&str>, borrowed_active: bool) -> &str {
    match seat {
        Some(name) => name,
        None if borrowed_active => seats::BORROWED,
        None => seats::OWN,
    }
}

/// Where the 5-hour window starts, for reading only the turns in it.
pub fn window_start(usage: &PlanUsage) -> Option<u64> {
    usage.five_hour_window()?.resets_at?.checked_sub(WINDOW)
}

/// The windows of the seat a session runs on: `seat` as the session saved
/// it, or none saved, the one Claude Code runs on now.
pub fn seat_usage<'a>(all: &'a Seats, seat: Option<&str>) -> Option<&'a PlanUsage> {
    match seat {
        None => all.active(),
        Some(seats::OWN) => all.own.as_ref(),
        Some(seats::BORROWED) => all.borrowed.as_ref(),
        Some(name) => all
            .named
            .iter()
            .find(|s| s.name == name)
            .and_then(|s| s.usage.as_ref()),
    }
}

/// Whether sessions on other seats may be in the log: then only the
/// session's own seat's turns count.
pub fn several_seats(all: &Seats) -> bool {
    all.borrowed.is_some() || !all.named.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::plan::Window;

    const NOW: u64 = 1_800_000_000;

    fn usage(percent: u64, at: u64) -> PlanUsage {
        PlanUsage {
            at,
            windows: vec![Window {
                label: "5-hour limit".into(),
                percent,
                severity: "normal".into(),
                resets_at: Some(NOW + 3_600),
                active: true,
            }],
            ..PlanUsage::default()
        }
    }

    fn turn(at: u64, session: &str, cost: f64) -> Turn {
        serde_json::from_value(serde_json::json!({
            "at": at, "agent": "claude", "session": session, "cwd": "/p",
            "cost": cost, "cost_estimate": true,
        }))
        .unwrap()
    }

    fn session(replied_at: u64, tokens: u64) -> Session<'static> {
        Session {
            replied_at: Some(replied_at),
            context_tokens: Some(tokens),
            model: Some("claude-opus-4-7"),
        }
    }

    #[test]
    fn the_rate_comes_from_the_seats_turns_in_the_window() {
        // The window started at NOW - 4h; it was 20% full when read at NOW.
        let u = usage(20, NOW);
        let turns = [
            turn(NOW - 5 * 3_600, "a", 100.), // before the window
            turn(NOW - 3_600, "a", 6.),
            turn(NOW - 60, "b", 4.),
            turn(NOW + 60, "a", 50.), // after the read
            turn(NOW - 60, "other-seat", 30.),
        ];
        let rate = usd_per_percent(&u, &turns, |s| s != "other-seat").unwrap();
        assert!((rate - 0.5).abs() < 1e-9, "{rate}");
        // Too little of the window used, or nothing on the seat: no measure.
        assert_eq!(usd_per_percent(&usage(2, NOW), &turns, |_| true), None);
        assert_eq!(usd_per_percent(&u, &turns, |_| false), None);
        assert_eq!(window_start(&u), Some(NOW - 4 * 3_600));
    }

    #[test]
    fn use_outside_arakun_gives_tokens_only() {
        // 40% of a Max 5x window, $2 of it in Arakun: $0.05 a percent, under
        // the $0.15 floor, so most of the window was used elsewhere.
        let mut u = usage(40, NOW);
        u.tier = "default_claude_max_5x".into();
        let turns = [turn(NOW - 60, "a", 2.)];
        assert_eq!(usd_per_percent(&u, &turns, |_| true), None);
        // 150k tokens of Opus would have read as 30%; now nothing is said...
        assert_eq!(check(NOW, session(NOW - 2 * 3_600, 150_000), None), None);
        // ...and a large context gets the tokens-only notice.
        let cold = check(NOW, session(NOW - 2 * 3_600, 250_000), None).unwrap();
        assert_eq!(cold.percent, None);
        // With $12 of it in Arakun the measure stands.
        let turns = [turn(NOW - 60, "a", 12.)];
        let rate = usd_per_percent(&u, &turns, |_| true).unwrap();
        assert!((rate - 0.3).abs() < 1e-9, "{rate}");
    }

    #[test]
    fn a_warm_cache_or_a_small_resume_says_nothing() {
        // Opus 4.7 input is $5 per million: 400k tokens rewritten for an hour
        // cost $4, 8% at $0.50 a percent.
        let rate = Some(0.5);
        let warm = check(NOW, session(NOW - 30 * 60, 400_000), rate);
        assert_eq!(warm, None);
        let cold = check(NOW, session(NOW - 2 * 3_600, 400_000), rate).unwrap();
        assert_eq!(cold.percent, Some(8));
        assert_eq!((cold.idle, cold.tokens), (2 * 3_600, 400_000));
        // 100k tokens: 2%, not worth a word.
        assert_eq!(check(NOW, session(NOW - 2 * 3_600, 100_000), rate), None);
        // A session that never answered has no cache to lose.
        let never = Session {
            replied_at: None,
            ..session(0, 400_000)
        };
        assert_eq!(check(NOW, never, rate), None);
    }

    #[test]
    fn without_a_rate_only_a_large_context_is_worth_a_word() {
        let cold = check(NOW, session(NOW - 2 * 3_600, 250_000), None).unwrap();
        assert_eq!(cold.percent, None);
        assert_eq!(check(NOW, session(NOW - 2 * 3_600, 150_000), None), None);
        // A model without a known price falls back the same way.
        let unknown = Session {
            model: Some("some-new-model"),
            ..session(NOW - 2 * 3_600, 250_000)
        };
        assert_eq!(check(NOW, unknown, Some(0.5)).unwrap().percent, None);
    }

    #[test]
    fn the_session_reads_its_own_seat() {
        let mut all = Seats {
            own: Some(usage(10, NOW)),
            ..Seats::default()
        };
        assert!(!several_seats(&all));
        assert_eq!(
            seat_usage(&all, Some(seats::OWN)).unwrap().five_hour(),
            Some(10)
        );
        all.named.push(crate::agent::plan::NamedSeat {
            name: "work".into(),
            usage: Some(usage(40, NOW)),
            ..Default::default()
        });
        assert!(several_seats(&all));
        assert_eq!(
            seat_usage(&all, Some("work")).unwrap().five_hour(),
            Some(40)
        );
        assert_eq!(seat_usage(&all, Some("gone")), None);
        assert_eq!(
            seat_name(None, false),
            seats::OWN,
            "a session saved without a seat is on the active one"
        );
        assert_eq!(seat_name(None, true), seats::BORROWED);
        assert_eq!(seat_name(Some("work"), true), "work");
    }
}
