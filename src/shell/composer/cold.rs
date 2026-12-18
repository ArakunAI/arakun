//! A Claude Code session whose prompt cache has expired: the next message
//! sends the whole conversation again, which on a long one is a large part
//! of the 5-hour limit (`cold_resume`). Before it goes, a notice above the
//! text says how much, and offers to compact first, to send anyway or to go
//! back.

use super::view::held_notice;
use super::*;
use crate::cold_resume::Cold;
use crate::t;

/// Past two days the idle time reads in days.
const DAYS_FROM: u64 = 48 * 60 * 60;

/// The notice on show for one environment's draft.
pub(in crate::shell) struct ColdNotice {
    /// The send that opened it was Ctrl+Enter, so sending stops the running
    /// turn too.
    now: bool,
    cold: Cold,
}

impl Composer {
    /// Holds the draft with the notice on show.
    pub fn hold_for_cold(&mut self, now: bool, cold: Cold, cx: &mut Context<Self>) {
        self.here_mut().cold_notice = Some(ColdNotice { now, cold });
        self.completion = None;
        cx.notify();
    }

    pub(super) fn cold_notice_open(&self) -> bool {
        self.here().cold_notice.is_some()
    }

    /// Cancel: the notice goes, and the draft stays as it is.
    pub(super) fn close_cold_notice(&mut self, cx: &mut Context<Self>) {
        self.here_mut().cold_notice = None;
        cx.notify();
    }

    fn resume(&mut self, compact: bool, cx: &mut Context<Self>) {
        let Some(notice) = self.here_mut().cold_notice.take() else {
            return;
        };
        cx.emit(ComposerEvent::Resume {
            now: notice.now,
            compact,
        });
        cx.notify();
    }

    /// The notice above the text: what sending costs, and the three choices.
    pub(super) fn render_cold_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cold = &self.here().cold_notice.as_ref()?.cold;
        let tokens = crate::agent::fmt_count(cold.tokens);
        let cost = match cold.percent {
            Some(percent) => t!("composer-cold-cost", tokens = tokens, percent = percent),
            None => t!("composer-cold-cost-tokens", tokens = tokens),
        };
        let buttons = vec![
            ui::button(
                "composer-cold-cancel",
                t!("composer-secret-cancel"),
                ui::ButtonKind::Ghost,
                true,
            )
            // action: none, answers the notice that holds this composer's draft
            .on_click(cx.listener(|this, _, _, cx| this.close_cold_notice(cx)))
            .into_any_element(),
            ui::button(
                "composer-cold-compact",
                t!("composer-cold-compact"),
                ui::ButtonKind::Outline,
                true,
            )
            // action: none, answers the notice that holds this composer's draft
            .on_click(cx.listener(|this, _, _, cx| this.resume(true, cx)))
            .into_any_element(),
            ui::button(
                "composer-cold-send",
                t!("composer-secret-send-anyway"),
                ui::ButtonKind::Primary,
                true,
            )
            // action: none, answers the notice that holds this composer's draft
            .on_click(cx.listener(|this, _, _, cx| this.resume(false, cx)))
            .into_any_element(),
        ];
        Some(held_notice(
            "composer-cold-notice",
            idle_text(cold.idle),
            vec![
                div()
                    .text_color(theme::content())
                    .child(cost)
                    .into_any_element(),
                t!("composer-cold-compact-hint").into_any_element(),
            ],
            buttons,
        ))
    }
}

/// "Idle for 3 hours, so its prompt cache has expired."
fn idle_text(idle: u64) -> SharedString {
    if idle >= DAYS_FROM {
        t!("composer-cold-idle-days", count = idle / (24 * 60 * 60))
    } else {
        t!(
            "composer-cold-idle-hours",
            count = (idle / (60 * 60)).max(1)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_time_reads_in_hours_then_days() {
        assert_eq!(
            idle_text(61 * 60).as_ref(),
            "Idle for an hour, so its prompt cache has expired."
        );
        assert_eq!(
            idle_text(47 * 60 * 60).as_ref(),
            "Idle for 47 hours, so its prompt cache has expired."
        );
        assert_eq!(
            idle_text(3 * 24 * 60 * 60 + 5).as_ref(),
            "Idle for 3 days, so its prompt cache has expired."
        );
    }
}
