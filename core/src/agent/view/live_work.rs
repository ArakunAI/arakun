//! What still runs on its own, in a line above the input: each subagent,
//! background task and worker of this session's swarm with how long it has
//! run. One that ends leaves the line; what it did comes in as a turn.

use super::*;
use crate::agent::LiveWork;
use crate::agent::subagent_list::Standing;
use crate::ui::motion;

/// How many names the line shows before it counts the rest.
const SHOWN: usize = 3;
/// The room one name needs: its mark, a dozen letters and its time.
const NAME_W: f32 = 130.;
/// What the line holds beside the names: its edges, "needs you", the count
/// of the rest and the mascot's corner.
const REST_W: f32 = 142. + MASCOT_W;

/// How many names a line `width` wide shows, one at least. Names cut to a
/// few letters each say nothing: the rest is a count. A view not laid out
/// yet has no width and shows them all.
fn names_that_fit(width: f32) -> usize {
    if width <= 0. {
        return SHOWN;
    }
    (((width - REST_W) / NAME_W) as usize).clamp(1, SHOWN)
}

/// What a name on the line opens.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Opens {
    /// A subagent of this session, by its id.
    Subagent(String),
    /// A worker's session, by its id.
    Worker(String),
}

/// One name on the line.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    name: String,
    /// Unix seconds.
    started: u64,
    /// It may never end: it holds still and shows no time.
    open_ended: bool,
    /// It waits for an answer.
    asks: bool,
    /// None for a background task, which has no transcript.
    opens: Option<Opens>,
}

/// The line's names in the order it shows them: the ones that wait for an
/// answer first, then this session's own work, then its workers.
/// `needs_you` holds the ids of the subagents that ask.
fn items(work: Vec<LiveWork>, needs_you: &[String], workers: &[&WorkerSeen]) -> Vec<Item> {
    let own = work.into_iter().map(|w| Item {
        asks: (w.subagent.as_ref()).is_some_and(|id| needs_you.contains(id)),
        name: w.name,
        started: w.started,
        open_ended: w.open_ended,
        opens: w.subagent.map(Opens::Subagent),
    });
    let workers = workers.iter().map(|w| Item {
        name: w.title.clone(),
        started: w.since,
        open_ended: false,
        asks: w.standing() == Standing::NeedsYou,
        opens: Some(Opens::Worker(w.id.clone())),
    });
    let mut items: Vec<Item> = own.chain(workers).collect();
    items.sort_by_key(|i| !i.asks);
    items
}

impl ThreadView {
    pub(super) fn render_live_work(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.thread.read(cx);
        let needs_you: Vec<String> = t
            .subagent_lines(cx)
            .into_iter()
            .filter(|l| l.standing == Standing::NeedsYou)
            .map(|l| l.id)
            .collect();
        let workers: Vec<&WorkerSeen> = self.live_workers().collect();
        let work = items(t.live_work(), &needs_you, &workers);
        if work.is_empty() {
            return None;
        }
        let shown = names_that_fit(self.list.viewport_bounds().size.width.into());
        let more = work.len().saturating_sub(shown);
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
                        .children(work.iter().take(shown).enumerate().map(|(i, w)| {
                            let name = shown_name(&w.name);
                            let asks = w.asks;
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
                                    standing_mark(Standing::NeedsYou, false)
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
                            let Some(opens) = w.opens.clone() else {
                                return item.into_any_element();
                            };
                            let (Opens::Subagent(id) | Opens::Worker(id)) = &opens;
                            let key = SharedString::from(format!("live-work-in-{id}"));
                            let item = crate::ui::focusable(crate::ui::labelled(
                                item,
                                gpui::Role::Button,
                                t!("agent-view-live-work-open", name = name),
                            ))
                            .rounded(crate::ui::rad(8.))
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::content()))
                            // action: none, opens one of this chat's own
                            // subagents, or a session it started.
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.emit(match opens.clone() {
                                        Opens::Subagent(id) => {
                                            ThreadViewEvent::OpenSubagent(Some(id))
                                        }
                                        Opens::Worker(id) => ThreadViewEvent::OpenSession(id),
                                    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;

    fn task(name: &str, subagent: Option<&str>) -> LiveWork {
        LiveWork {
            name: name.into(),
            started: 10,
            subagent: subagent.map(str::to_string),
            open_ended: subagent.is_none(),
        }
    }

    fn worker(id: &str, status: Status) -> WorkerSeen {
        WorkerSeen {
            id: id.into(),
            title: id.to_uppercase(),
            branch: None,
            status,
            stopped: false,
            since: 20,
        }
    }

    #[test]
    fn the_one_that_asks_comes_first_then_own_work_then_workers() {
        let workers = [
            worker("w1", Status::Working),
            worker("w2", Status::NeedsInput),
        ];
        let work = vec![
            task("server", None),
            task("review", Some("s1")),
            task("tests", Some("s2")),
        ];
        let line = items(
            work,
            &["s2".to_string()],
            &workers.iter().collect::<Vec<_>>(),
        );
        let names: Vec<&str> = line.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["tests", "W2", "server", "review", "W1"]);
        assert!(line[0].asks && line[1].asks && !line[2].asks);
        assert_eq!(line[1].opens, Some(Opens::Worker("w2".into())));
        assert_eq!(line[3].opens, Some(Opens::Subagent("s1".into())));
        // A command left running has no transcript, and no time to count.
        assert_eq!((line[2].opens.clone(), line[2].open_ended), (None, true));
        assert_eq!((line[4].started, line[4].open_ended), (20, false));
    }

    #[test]
    fn a_narrow_line_shows_fewer_names() {
        // Before the first layout there is no width to go by.
        assert_eq!(names_that_fit(0.), SHOWN);
        assert_eq!(names_that_fit(896.), SHOWN);
        // A pane beside the open Workspace panel in a small window.
        assert_eq!(names_that_fit(420.), 1);
        assert_eq!(names_that_fit(520.), 2);
        // The one that asks is the first, so it is the one that stays.
        assert_eq!(names_that_fit(200.), 1);
    }

    #[test]
    fn a_session_with_nothing_running_has_no_line() {
        assert!(items(Vec::new(), &[], &[]).is_empty());
    }
}
