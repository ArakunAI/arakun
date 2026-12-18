//! What still runs on its own, in a line above the input: each subagent and
//! background task with how long it has run. One that ends leaves the line;
//! what it did comes in as a turn.

use super::*;
use crate::ui::motion;

impl ThreadView {
    pub(super) fn render_live_work(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.thread.read(cx);
        let work = t.live_work();
        if work.is_empty() {
            return None;
        }
        // Left running once the turn was handed back: it can be seen and stopped.
        let background = !t.is_busy() && t.running_subagents() > 0;
        let now = crate::agent::rpc::unix_now();
        let names = work
            .iter()
            .map(|w| shown_name(&w.name))
            .collect::<Vec<_>>()
            .join(", ");
        let button = |id: &'static str, glyph: &'static str, label: SharedString| {
            crate::ui::labelled(div().id(id), gpui::Role::Button, label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(crate::ui::sp(6.))
                .h(px(24.))
                .px(crate::ui::sp(6.))
                .rounded(crate::ui::rad(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                .child(icon(glyph, 14.).text_color(theme::text_subtle()))
                .child(label)
        };
        Some(
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("live-work")
                        .role(gpui::Role::Status)
                        .aria_label(t!("agent-view-live-work", names = names))
                        .w_full()
                        .max_w(px(COLUMN_W))
                        .min_h(px(28.))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(16.))
                        .px(crate::ui::sp(16.))
                        .overflow_hidden()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .children(work.iter().map(|w| {
                            div()
                                .flex()
                                .flex_shrink(1.)
                                .min_w_0()
                                .items_center()
                                .gap(crate::ui::sp(6.))
                                // Work that may never end holds still and asks
                                // for no redraws: its time would go stale.
                                .child(working_ring(self.active && !w.open_ended))
                                .child(div().min_w_0().truncate().child(shown_name(&w.name)))
                                .when(!w.open_ended, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_color(theme::text_faint())
                                            .child(fmt_waited(now.saturating_sub(w.started))),
                                    )
                                })
                        }))
                        .when(background, |d| {
                            d.child(div().flex_1())
                                .child(
                                    button(
                                        "background-view",
                                        "sidebar-right01",
                                        t!("agent-view-footer-view"),
                                    )
                                    // action: none, opens this chat's own subagents.
                                    .on_click(cx.listener(
                                        |_, _, _, cx| cx.emit(ThreadViewEvent::OpenSubagent(None)),
                                    )),
                                )
                                .child(
                                    button(
                                        "background-stop",
                                        "square",
                                        t!("agent-view-footer-stop"),
                                    )
                                    // action: none, stops this chat's agent.
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.thread.update(cx, |t, cx| t.cancel(cx))
                                        },
                                    )),
                                )
                        })
                        // Clear of the raccoon perched on the right of the input.
                        .child(div().flex_none().w(px(MASCOT_W))),
                )
                .into_any_element(),
        )
    }
}

/// A name for what runs, the agent's own when it gave one.
fn shown_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        t!("agent-view-live-work-unnamed").to_string()
    } else {
        crate::redact::chat_text(name).0.into_owned()
    }
}

/// The working mark: a ring in `status.working` that pulses slowly, and
/// holds still with Reduce motion on or the window in the background.
fn working_ring(moving: bool) -> AnyElement {
    let ring = |opacity: f32| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(10.))
            .child(
                div()
                    .size(px(7.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::working())
                    .opacity(opacity),
            )
    };
    if !moving {
        return ring(1.).into_any_element();
    }
    motion::looping(motion::PULSE, move |t| {
        ring(0.7 + 0.3 * (t * std::f32::consts::TAU).cos())
    })
}
