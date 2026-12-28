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
            });
            self.opened(Fold::Ask, key, true);
        } else if let Some(card) = &mut self.automation_card {
            card.answered = true;
            self.opened(Fold::Ask, key, false);
        }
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
                kit::rule_lines(word, icon, text)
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
            .child(kit::rule_well().mt(px(0.)).children(steps))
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
