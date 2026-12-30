//! Plan limits as they fill up: a desktop notification when a window of
//! Claude's, Droid's or OpenCode Go's plan crosses 80% and again at 100%, once per window
//! and reset, and the composer's warning when the picked agent is out.
//!
//! The first check after start only notes where each window is, so opening
//! arakun with a window already full doesn't notify again. Providers hidden
//! from the rail's usage card stay quiet: hiding is how one says "I know".

use super::island::Open;
use super::*;
use crate::account::UsageMode;
use crate::agent::AgentKind;
use crate::agent::opencode_plan;
use crate::agent::plan::{self, PlanUsage};
use crate::island::AlertKind;
use crate::t;

/// One window of a plan, as the alerts see it.
struct Reading {
    /// Stable for the window's current cycle, so a reset starts over.
    key: String,
    who: &'static str,
    label: String,
    pct: f32,
    reset: Option<String>,
}

/// 0 below 80%, 1 from 80%, 2 at 100%.
fn level(pct: f32) -> u8 {
    if pct >= 100. {
        2
    } else if pct >= 80. {
        1
    } else {
        0
    }
}

/// Claude's windows, or OpenCode Go's (`who` names which).
fn plan_readings(plan: &PlanUsage, who: &'static str, now: u64) -> Vec<Reading> {
    plan.windows
        .iter()
        .filter(|w| w.active)
        .map(|w| Reading {
            key: format!("{who}:{}:{}", w.label, w.resets_at.unwrap_or(0)),
            who,
            label: w.label.clone(),
            pct: w.percent as f32,
            reset: w.reset_text(now),
        })
        .collect()
}

fn droid_readings(account: &Account, now: u64) -> Vec<Reading> {
    let Some(limits) = account.limits() else {
        return Vec::new();
    };
    let pools = [
        ("Standard", limits.standard.as_ref()),
        ("Core", limits.core.as_ref()),
    ];
    pools
        .into_iter()
        .filter_map(|(name, pool)| Some((name, pool?)))
        .flat_map(|(name, pool)| {
            pool.buckets()
                .into_iter()
                .filter(|(_, b)| b.active(now))
                .map(move |(label, b)| Reading {
                    key: format!("droid:{name}:{label}:{}", b.window_end.unwrap_or(0)),
                    who: "Droid",
                    label: format!("{name} · {label}"),
                    pct: b.current(now),
                    reset: Some(usage_card::reset_label(&b, now)),
                })
        })
        .collect()
}

/// The notifications `readings` call for, given the level each window last
/// notified at (updated here). `first` only records the levels.
fn alerts(
    readings: Vec<Reading>,
    seen: &mut std::collections::HashMap<String, u8>,
    first: bool,
) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for r in readings {
        let lvl = level(r.pct);
        let before = seen.insert(r.key.clone(), lvl).unwrap_or(0);
        if first || lvl <= before {
            continue;
        }
        let reset = r.reset.map(|t| format!(" · {t}")).unwrap_or_default();
        out.push(if lvl == 2 {
            (
                t!("limits-reached", who = r.who).into(),
                t!("limits-used-up", window = &r.label, reset = &reset).into(),
                true,
            )
        } else {
            (
                t!("limits-at", who = r.who, percent = format!("{:.0}", r.pct)).into(),
                t!("limits-filling-up", window = &r.label, reset = &reset).into(),
                false,
            )
        });
    }
    out
}

impl Shell {
    /// Notifies about windows that crossed 80% or 100% since the last check.
    pub(super) fn check_limit_alerts(&mut self, cx: &mut Context<Self>) {
        let now = crate::account::unix_now();
        let mut readings = Vec::new();
        if usage_card::rail_shows(AgentKind::Claude) {
            if let Some(plan) = plan::latest() {
                // l10n: the product's name
                readings.extend(plan_readings(&plan, "Claude Code", now));
            }
            // The borrowed seat fills up too, and it is the one to wait on while
            // the own one is in use: alert for it under its own name.
            #[cfg(feature = "coderlabs")]
            if let Some(borrowed) = plan::latest_seats().and_then(|s| s.borrowed)
                && !plan::active_is_borrowed()
            {
                readings.extend(plan_readings(&borrowed, "Borrowed Claude seat", now));
            }
        }
        if usage_card::rail_shows(AgentKind::Droid) {
            readings.extend(droid_readings(self.account.read(cx), now));
        }
        if usage_card::rail_shows(AgentKind::OpenCode)
            && let Some(go) = opencode_plan::latest()
        {
            // l10n: the product's name
            readings.extend(plan_readings(&go, "OpenCode Go", now));
        }
        if usage_card::rail_shows(AgentKind::Devin)
            && let Some(devin) = crate::agent::devin_plan::latest()
        {
            readings.extend(plan_readings(&devin, "Devin", now));
        }
        let first = !self.limits_seen;
        self.limits_seen = true;
        for (title, body, critical) in alerts(readings, &mut self.limit_alerts, first) {
            let kind = if critical {
                AlertKind::Failure
            } else {
                AlertKind::Warning
            };
            self.notify(kind, &title, &body, Some(Open::Usage), cx);
        }
        cx.notify();
    }

    /// Why the composer's agent can't take a prompt right now, if it can't.
    pub(super) fn agent_out_of_limits(&self, agent: AgentKind, cx: &App) -> Option<String> {
        let now = crate::account::unix_now();
        match agent {
            AgentKind::Claude => {
                let plan = plan::latest()?;
                let full = plan.windows.iter().find(|w| w.active && w.percent >= 100)?;
                let reset = full
                    .reset_text(now)
                    .map(|t| format!(", {t}"))
                    .unwrap_or_default();
                Some(
                    t!(
                        "limits-claude-out",
                        window = full.label.to_lowercase(),
                        reset = &reset
                    )
                    .into(),
                )
            }
            AgentKind::Droid => {
                let account = self.account.read(cx);
                let limits = account.limits()?;
                (limits.mode(now) == UsageMode::Blocked)
                    .then(|| t!("limits-droid-out", summary = limits.summary(now)).into())
            }
            // A full Go plan doesn't stop OpenCode: other providers, or Go's
            // extra usage, may still take the prompt; the provider says so if not.
            // Codex says so itself when its ChatGPT limits run out, and so do
            // Devin, Grok Build and Antigravity.
            AgentKind::OpenCode
            | AgentKind::Codex
            | AgentKind::Devin
            | AgentKind::GrokBuild
            | AgentKind::Antigravity
            | AgentKind::WorkersAi
            | AgentKind::Registry(_)
            | AgentKind::Unknown(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Reading, alerts, level};
    use std::collections::HashMap;

    fn r(key: &str, pct: f32) -> Reading {
        Reading {
            key: key.into(),
            who: "Droid",
            label: "Core · Week".into(),
            pct,
            reset: Some("resets Oct 31".into()),
        }
    }

    #[test]
    fn levels() {
        assert_eq!(
            [level(10.), level(80.), level(99.9), level(100.)],
            [0, 1, 1, 2]
        );
    }

    #[test]
    fn each_crossing_notifies_once_per_cycle() {
        let mut seen = HashMap::new();
        // Opening arakun with a full window says nothing.
        assert!(alerts(vec![r("w:1", 100.)], &mut seen, true).is_empty());
        assert!(alerts(vec![r("w:1", 100.)], &mut seen, false).is_empty());
        // Another window filling up: 80% once, then 100% once.
        assert!(alerts(vec![r("x:1", 50.)], &mut seen, false).is_empty());
        let a = alerts(vec![r("x:1", 85.)], &mut seen, false);
        assert_eq!(a.len(), 1);
        assert!(!a[0].2 && a[0].0.contains("85%"));
        assert!(alerts(vec![r("x:1", 90.)], &mut seen, false).is_empty());
        let b = alerts(vec![r("x:1", 100.)], &mut seen, false);
        assert!(b[0].2 && b[0].1.contains("used up · resets Oct 31"));
        // A reset is a new key: it can notify again.
        assert_eq!(alerts(vec![r("x:2", 81.)], &mut seen, false).len(), 1);
    }
}
