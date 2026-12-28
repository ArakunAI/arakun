//! The card that asks the person about an automation: everything it would do,
//! in full, before they allow it. It unfolds when it comes and folds away
//! once answered.

use super::anim::Fold;
use super::*;
use crate::automation::approval::Approval;
use crate::ui::{self as kit, Type};

/// The card as it is drawn, which outlives its request while it folds away.
pub(super) struct AutomationCard {
    /// Tells one card's motion from the next one's.
    key: usize,
    request: PermissionRequest,
    answered: bool,
    /// When it was first drawn.
    since: Instant,
}

/// The card takes no key this long after it appears: whoever types or answers
/// the request before it has not read this one.
const SETTLE: Duration = Duration::from_secs(1);
/// A key that comes sooner than this after the last one is that key held
/// down. X11 reports each repeat as a new press, so the event does not say.
const REPEAT: Duration = Duration::from_millis(300);

/// Whether a key pressed `now` is meant for the card drawn `since` then. The
/// key before it, to any request, came at `last`.
fn is_meant(since: Instant, last: Option<Instant>, held: bool, now: Instant) -> bool {
    let after = |then: Instant| now.saturating_duration_since(then);
    !held && after(since) >= SETTLE && last.is_none_or(|last| after(last) >= REPEAT)
}

impl ThreadView {
    /// Notes the automation the session asks about, so a new card unfolds and
    /// an answered one folds away.
    pub(super) fn sync_automation_card(&mut self, cx: &App) {
        let now = self
            .thread
            .read(cx)
            .pending_permission()
            .filter(|p| p.automation.is_some());
        let shown = self.automation_card.as_ref().filter(|c| !c.answered);
        if now.map(|p| &p.tool_call_id) == shown.map(|c| &c.request.tool_call_id) {
            return;
        }
        let key = self.automation_card.as_ref().map_or(0, |c| c.key);
        if let Some(request) = now.cloned() {
            let key = key + 1;
            self.automation_card = Some(AutomationCard {
                key,
                request,
                answered: false,
                since: Instant::now(),
            });
            self.opened(Fold::Ask, key, true);
        } else if let Some(card) = &mut self.automation_card {
            card.answered = true;
            self.opened(Fold::Ask, key, false);
        }
    }

    /// Whether key press `ev` may answer the request in front. Any may, but for
    /// an automation's card: what that allows runs later with nobody watching,
    /// and it often comes up right behind another request.
    pub(super) fn key_answers(&mut self, ev: &KeyDownEvent, cx: &App) -> bool {
        let now = Instant::now();
        let last = self.last_key.replace(now);
        let front = self.thread.read(cx).pending_permission();
        let Some(front) = front.filter(|p| p.automation.is_some()) else {
            return true;
        };
        // One that is not drawn yet nobody has seen.
        let card = self.automation_card.as_ref().filter(|c| !c.answered);
        card.filter(|c| c.request.tool_call_id == front.tool_call_id)
            .is_some_and(|c| is_meant(c.since, last, ev.is_held, now))
    }

    /// The card, while the session asks about an automation or it folds away.
    pub(super) fn automation_ask(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let AutomationCard {
            key,
            request,
            answered,
            ..
        } = self.automation_card.as_ref()?;
        let (key, answered) = (*key, *answered);
        if answered && !self.shutting(Fold::Ask, key, cx) {
            return None;
        }
        let focused = !answered && self.focus.is_focused(window);
        let card = self.draw_automation(request, request.automation.as_deref()?, focused, cx);
        let card = if answered {
            // Its buttons would answer whatever the session asks next.
            div()
                .relative()
                .child(card)
                .child(div().absolute().inset_0().occlude())
                .into_any_element()
        } else {
            self.waiting_card(card, cx)
        };
        Some(self.unfold(Fold::Ask, key, card, cx))
    }

    fn draw_automation(
        &self,
        p: &PermissionRequest,
        ask: &Approval,
        focused: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let steps = ask
            .lines()
            .into_iter()
            .enumerate()
            .map(|(i, (word, icon, text))| {
                let text = Self::reveal_handle(cx).text(div().id(("automation-line", i)), &text);
                (word, icon, text)
            });
        let facts = ask.facts().into_iter().map(|(label, value)| {
            div()
                .flex()
                .items_start()
                .gap(crate::ui::sp(12.))
                .ty(Type::Body)
                .child(
                    div()
                        .flex_none()
                        .w(px(92.))
                        .text_color(theme::text_subtle())
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        });
        div()
            .id("automation-ask")
            .mt(px(6.))
            .mb(px(6.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(amber().opacity(if focused { 0.45 } else { 0.22 }))
            .bg(theme::raised())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(icon("shield-alert", 14.).text_color(amber()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Body)
                            .text_color(theme::text_muted())
                            .child(ask.title()),
                    ),
            )
            .child(
                div()
                    .ty(Type::Heading)
                    .child(SharedString::from(ask.automation.name.clone())),
            )
            .child(kit::rule_box(steps))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(8.))
                    .children(facts),
            )
            .when_some(ask.note(), |d, note| {
                d.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(crate::ui::sp(8.))
                        .ty(Type::Caption)
                        .text_color(theme::text_muted())
                        .child(icon("square-lock02", 14.).flex_none().text_color(amber()))
                        .child(div().flex_1().min_w_0().child(note)),
                )
            })
            .child(self.permission_options(
                p,
                "automation-opt",
                t!("agent-view-cards-permission-keys"),
                focused,
                cx,
            ))
            // a11y: a click anywhere on the card gives it the keyboard; its buttons are the controls.
            // action: none, it only moves the keyboard to this view.
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_for_the_request_before_does_not_allow_the_card() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // Enter answered the request before at 0, and the card came up.
        let since = at(10);
        // Pressed again at once, for one more of the same.
        assert!(!is_meant(since, Some(at(0)), false, at(200)));
        // Kept down: macOS, Windows and Wayland say so, however long it is.
        assert!(!is_meant(since, Some(at(1400)), true, at(1900)));
        // X11 does not. The repeats start late, and then come close together.
        assert!(!is_meant(since, Some(at(0)), false, at(660)));
        let mut last = at(660);
        for ms in (700..5000).step_by(40) {
            assert!(!is_meant(since, Some(last), false, at(ms)), "{ms}");
            last = at(ms);
        }
        // Let go, read, and pressed.
        assert!(is_meant(since, Some(last), false, at(6000)));
        assert!(is_meant(since, None, false, at(1010)));
    }
}
