//! What still runs on its own, in a line above the input: each subagent and
//! background task with how long it has run. One that ends leaves the line;
//! what it did comes in as a turn.

use super::*;
use crate::agent::LiveWork;
use crate::agent::subagent_list::Standing;
use crate::ui::motion;

/// How many names the line shows before it counts the rest.
const SHOWN: usize = 3;

impl ThreadView {
    pub(super) fn render_live_work(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.thread.read(cx);
        let mut work = t.live_work();
        if work.is_empty() {
            return None;
        }
        // The one that waits for an answer comes first, and says so.
        let needs_you: Vec<String> = t
            .subagent_lines(cx)
            .into_iter()
            .filter(|l| l.standing == Standing::NeedsYou)
            .map(|l| l.id)
            .collect();
        let waits = |w: &LiveWork| w.subagent.as_ref().is_some_and(|id| needs_you.contains(id));
        work.sort_by_key(|w| !waits(w));
        // Names cut to a few letters each say nothing: the rest is a count.
        let more = work.len().saturating_sub(SHOWN);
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
                        .children(work.iter().take(SHOWN).enumerate().map(|(i, w)| {
                            let name = shown_name(&w.name);
                            let asks = waits(w);
                            let item = div()
                                .id(("live-work-item", i))
                                .flex()
                                .flex_shrink(1.)
                                .min_w_0()
                                .items_center()
                                .gap(crate::ui::sp(6.))
                                // Work that may never end holds still and asks
                                // for no redraws: its time would go stale.
                                .child(if asks {
                                    needs_you_dot()
                                } else {
                                    crate::ui::working_ring(self.active && !w.open_ended)
                                })
                                .child(div().min_w_0().truncate().child(name.clone()))
                                .when(asks, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_color(theme::needs_you())
                                            .child(t!("agent-view-live-work-needs-you")),
                                    )
                                })
                                .when(!w.open_ended, |d| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_color(theme::text_faint())
                                            .child(fmt_waited(now.saturating_sub(w.started))),
                                    )
                                });
                            // A background command has no transcript to open.
                            let Some(id) = w.subagent.clone() else {
                                return item.into_any_element();
                            };
                            let key = SharedString::from(format!("live-work-in-{id}"));
                            let item = crate::ui::focusable(crate::ui::labelled(
                                item,
                                gpui::Role::Button,
                                t!("agent-view-live-work-open", name = name),
                            ))
                            .rounded(crate::ui::rad(8.))
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::content()))
                            // action: none, opens one of this chat's own subagents.
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.emit(ThreadViewEvent::OpenSubagent(Some(id.clone())))
                                },
                            ));
                            motion::fade_in(item, key, motion::FAST).into_any_element()
                        }))
                        .when(more > 0, |d| {
                            d.child(
                                crate::ui::focusable(crate::ui::labelled(
                                    div().id("live-work-more"),
                                    gpui::Role::Button,
                                    t!("agent-view-live-work-more", count = more),
                                ))
                                .flex_none()
                                .rounded(crate::ui::rad(8.))
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme::content()))
                                .child(t!("agent-view-live-work-more", count = more))
                                // action: none, opens this chat's own subagents.
                                .on_click(cx.listener(
                                    |_, _, _, cx| cx.emit(ThreadViewEvent::OpenSubagent(None)),
                                )),
                            )
                        })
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

/// The needs-you mark: a still dot in `status.needs-you`.
fn needs_you_dot() -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(10.))
        .child(div().size(px(7.)).rounded_full().bg(theme::needs_you()))
        .into_any_element()
}
