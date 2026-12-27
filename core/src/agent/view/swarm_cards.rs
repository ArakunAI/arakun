//! A swarm in a session's transcript: one card for the workers a turn
//! started, a card for each report a worker sent, and the state marks they
//! share with the lists in the Session tab.

use super::*;
use crate::agent::subagent_list::Standing;
use crate::agent::swarm::{self, Launch, Launched};
use crate::model::Status;

/// How many workers a start card lists before it counts the rest.
const LISTED: usize = 3;

/// About how many lines a long report shows until it is opened.
const REPORT_LINES: usize = 6;

/// A session below this one in its swarm, as the shell knows it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerSeen {
    pub id: String,
    pub title: String,
    /// The branch of its environment, when it works in one of its own.
    pub branch: Option<String>,
    pub status: Status,
    /// Its last turn was stopped, not finished.
    pub stopped: bool,
    /// Unix seconds its turn began, while it works or asks.
    pub since: u64,
}

impl WorkerSeen {
    pub(super) fn standing(&self) -> Standing {
        match self.status {
            Status::Working => Standing::Working,
            Status::NeedsInput => Standing::NeedsYou,
            Status::Error => Standing::Failed,
            Status::Idle if self.stopped => Standing::Stopped,
            Status::Idle => Standing::Done,
        }
    }

    /// It works or asks: the line above the input names it.
    pub(super) fn is_live(&self) -> bool {
        matches!(self.status, Status::Working | Status::NeedsInput)
    }
}

/// What the ticket of a queued start names now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TicketNow {
    /// It still waits, under this title.
    Waiting(String),
    /// The session it became.
    Session(String),
    /// It was stopped, or failed, before it started.
    Dropped,
}

/// The swarm around a session, which the shell hands its view on each draw.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwarmSeen {
    /// The sessions it started and the ones those started, oldest first.
    pub workers: Vec<WorkerSeen>,
    /// The queue's tickets and what each names now.
    pub tickets: Vec<(String, TicketNow)>,
    /// The Unix second the queue began. Tickets start over with it, so the
    /// ticket of a turn from before names nothing in `tickets`.
    pub tickets_since: u64,
}

impl SwarmSeen {
    /// Whether `other` draws the same. A turn's start is worked out from a
    /// clock on each draw and moves by a second; that alone is no change.
    fn draws_as(&self, other: &Self) -> bool {
        let same = |a: &WorkerSeen, b: &WorkerSeen| {
            (&a.id, &a.title, &a.branch, a.status, a.stopped)
                == (&b.id, &b.title, &b.branch, b.status, b.stopped)
                && a.since.abs_diff(b.since) <= 2
        };
        self.tickets == other.tickets
            && self.tickets_since == other.tickets_since
            && self.workers.len() == other.workers.len()
            && self
                .workers
                .iter()
                .zip(&other.workers)
                .all(|(a, b)| same(a, b))
    }

    /// Whether `other` lists the same workers and tickets: with those, a
    /// start card keeps its lines and its height.
    fn lists_as(&self, other: &Self) -> bool {
        self.tickets == other.tickets
            && self
                .workers
                .iter()
                .map(|w| &w.id)
                .eq(other.workers.iter().map(|w| &w.id))
    }
}

/// One line of a start card.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StartLine {
    /// A worker, by its place in [`SwarmSeen::workers`].
    Worker(usize),
    /// A start that waits in the queue, by its title.
    Queued(String),
    /// A start that was stopped, or failed, before it began.
    Dropped(String),
    /// A queued start of an earlier run: what became of it is not known.
    Unknown(String),
}

/// The lines of the card for a turn's `launches`. `fresh`: the turn began
/// after the queue did, so its tickets are the queue's.
fn start_lines(launches: &[Launch], seen: &SwarmSeen, fresh: bool) -> Vec<StartLine> {
    let worker = |id: &str| seen.workers.iter().position(|w| w.id == id);
    let mut lines = Vec::new();
    for launch in launches {
        let ticket = match &launch.what {
            Launched::Session(id) => {
                lines.extend(worker(id).map(StartLine::Worker));
                continue;
            }
            Launched::Queued(ticket) => ticket,
        };
        // The ticket is what the command printed, and `arakun agent status` reads it.
        let asked = || launch.title.clone().unwrap_or_else(|| ticket.clone());
        let now = seen
            .tickets
            .iter()
            .find(|(t, _)| t == ticket)
            .map(|(_, now)| now);
        lines.push(match now.filter(|_| fresh) {
            Some(TicketNow::Session(id)) => match worker(id) {
                Some(at) => StartLine::Worker(at),
                // Removed since.
                None => continue,
            },
            Some(TicketNow::Waiting(title)) => StartLine::Queued(title.clone()),
            Some(TicketNow::Dropped) => StartLine::Dropped(asked()),
            None => StartLine::Unknown(asked()),
        });
    }
    // A worker a queued start became may also be named by a later call.
    let mut seen_at = Vec::new();
    lines.retain(|l| match l {
        StartLine::Worker(at) if seen_at.contains(at) => false,
        StartLine::Worker(at) => {
            seen_at.push(*at);
            true
        }
        _ => true,
    });
    lines
}

/// The mark of a row's state, as sessions have it: a pulsing ring while it
/// works (still unless `moving`), an amber dot when it needs you, a red one
/// when it failed, a dashed ring while it is queued, and none once it is
/// done or stopped.
pub fn standing_mark(standing: Standing, moving: bool) -> AnyElement {
    let dot = |color: Hsla| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(10.))
            .child(div().size(px(7.)).rounded_full().bg(color))
            .into_any_element()
    };
    match standing {
        Standing::Working => crate::ui::working_ring(moving),
        Standing::NeedsYou => dot(theme::needs_you()),
        Standing::Failed => dot(theme::failed().into()),
        Standing::Queued => icon("circle-dashed", 10.)
            .text_color(theme::text_faint())
            .into_any_element(),
        Standing::Stopped | Standing::Done => div().flex_none().size(px(10.)).into_any_element(),
    }
}

/// A session's title as the transcript shows it.
fn shown_title(title: &str) -> String {
    crate::redact::chat_text(title.trim()).0.into_owned()
}

impl ThreadView {
    /// Takes the swarm as the shell knows it now; redraws only when what it
    /// draws changed.
    pub fn sync_swarm(&mut self, seen: SwarmSeen, cx: &mut Context<Self>) {
        if self.swarm.draws_as(&seen) {
            return;
        }
        // A start card gains or loses a line.
        if !self.swarm.lists_as(&seen) {
            self.list.remeasure();
        }
        self.swarm = seen;
        cx.notify();
    }

    /// The workers that work or ask, for the line above the input.
    pub(super) fn live_workers(&self) -> impl Iterator<Item = &WorkerSeen> {
        self.swarm.workers.iter().filter(|w| w.is_live())
    }

    /// The card for the workers the turn `turn`, whose entries begin at
    /// `start`, started; `None` when it started none. `at`: when the turn
    /// began, if it says.
    pub(super) fn start_card(
        &self,
        (turn, start): (usize, usize),
        at: Option<u64>,
        content: &[Arc<Entry>],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let seen = &self.swarm;
        // Most sessions start none: they read no call for it.
        if seen.workers.is_empty() && seen.tickets.is_empty() {
            return None;
        }
        let known: Vec<&str> = seen.workers.iter().map(|w| w.id.as_str()).collect();
        let fresh = at.is_some_and(|at| at >= seen.tickets_since);
        let lines = start_lines(&swarm::launches(content, &known), seen, fresh);
        if lines.is_empty() {
            return None;
        }
        let title = match lines.len() {
            1 => t!("swarm-started-one"),
            n => t!("swarm-started", count = n),
        };
        let all = self.starts_open.contains(&start);
        let more = lines.len().saturating_sub(LISTED);
        let shown = if all { lines.len() } else { LISTED };
        let names: Vec<String> = (lines.iter())
            .map(|l| match l {
                StartLine::Worker(at) => shown_title(&seen.workers[*at].title),
                StartLine::Queued(t) | StartLine::Dropped(t) | StartLine::Unknown(t) => {
                    shown_title(t)
                }
            })
            .collect();
        let rows = (lines.iter().zip(&names).take(shown).enumerate())
            .map(|(k, (line, name))| self.start_line((start, k), line, name.clone(), cx));
        let fold = (more > 0).then(|| {
            let label = if all {
                t!("agent-view-show-less")
            } else {
                t!("swarm-started-more", count = more)
            };
            crate::ui::focusable(crate::ui::labelled(
                div().id(("starts-more", start)),
                gpui::Role::Button,
                label.clone(),
            ))
            .aria_expanded(all)
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(12.))
            .py(crate::ui::sp(4.))
            .cursor_pointer()
            .ty(Type::Body)
            .text_color(theme::text_subtle())
            .hover(|s| s.bg(theme::fill_hover()).text_color(theme::content()))
            .child(div().flex_none().size(px(10.)))
            .child(label)
            // action: none, opens the rest of this card in place.
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.starts_open.remove(&start) {
                    this.starts_open.insert(start);
                }
                this.remeasure_turn_rows(turn);
                cx.notify();
            }))
        });
        let card = crate::ui::article(div().id(("starts", start)), title.clone(), names.join(", "))
            .flex()
            .flex_col()
            .pb(crate::ui::sp(6.))
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .bg(theme::raised())
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .px(crate::ui::sp(12.))
                    .pt(crate::ui::sp(8.))
                    .pb(crate::ui::sp(4.))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_center()
                            .w(px(10.))
                            .child(icon("steering", 14.).text_color(theme::text_subtle())),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Body)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::content())
                            .child(title),
                    ),
            )
            .children(rows)
            .children(fold);
        Some(
            div()
                .px(crate::ui::sp(16.))
                .py(crate::ui::sp(4.))
                .child(card)
                .into_any_element(),
        )
    }

    /// One worker of a start card: its mark, its title and its branch. A
    /// start that is no session has no branch and opens nothing.
    fn start_line(
        &self,
        (start, k): (usize, usize),
        line: &StartLine,
        name: String,
        cx: &Context<Self>,
    ) -> AnyElement {
        let worker = match line {
            StartLine::Worker(at) => Some(&self.swarm.workers[*at]),
            _ => None,
        };
        let mark = match line {
            StartLine::Worker(_) => worker.map_or(Standing::Done, WorkerSeen::standing),
            StartLine::Queued(_) => Standing::Queued,
            StartLine::Dropped(_) | StartLine::Unknown(_) => Standing::Stopped,
        };
        let note: Option<SharedString> = match line {
            StartLine::Queued(_) => Some(t!("swarm-started-queued")),
            StartLine::Dropped(_) => Some(t!("swarm-started-dropped")),
            StartLine::Worker(_) | StartLine::Unknown(_) => None,
        };
        let branch = worker.and_then(|w| w.branch.clone());
        let row = div()
            .id(SharedString::from(format!("start-{start}-{k}")))
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(12.))
            .py(crate::ui::sp(4.))
            .ty(Type::Body)
            .child(match mark {
                // A line without a mark reads as a gap among the others:
                // a worker that finished has the tick its report has.
                Standing::Done if worker.is_some() => div()
                    .flex()
                    .flex_none()
                    .size(px(10.))
                    .items_center()
                    .justify_center()
                    .child(icon("tick02", 10.).text_color(theme::text_faint()))
                    .into_any_element(),
                mark => standing_mark(mark, self.active),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if worker.is_some() {
                        theme::content()
                    } else {
                        theme::text_subtle()
                    })
                    .child(name.clone()),
            )
            .when_some(note, |d, note| {
                d.child(
                    div()
                        .flex_none()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(note),
                )
            })
            .when_some(branch, |d, branch| {
                d.child(
                    div()
                        .flex()
                        .flex_shrink(1.)
                        .min_w_0()
                        .items_center()
                        .gap(crate::ui::sp(4.))
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .child(icon("git-branch", 12.).text_color(theme::text_faint()))
                        .child(div().min_w_0().truncate().child(branch)),
                )
            });
        let Some(id) = worker.map(|w| w.id.clone()) else {
            return row.into_any_element();
        };
        crate::ui::focusable(crate::ui::labelled(
            row,
            gpui::Role::Button,
            t!("agent-view-live-work-open", name = name),
        ))
        .cursor_pointer()
        .hover(|s| s.bg(theme::fill_hover()))
        // action: none, opens a session this one started.
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(ThreadViewEvent::OpenSession(id.clone()))))
        .into_any_element()
    }

    /// The message of `r`, the `k`-th report in entry `ix`, as its card draws
    /// it: a worker's words are Markdown, an error is not.
    pub(super) fn report_doc(&mut self, ix: usize, k: usize, r: &swarm::Report) -> Rc<Doc> {
        if r.failed {
            return Rc::new(Doc::plain(r.message));
        }
        self.markdown_for(report_surface(ix, k), r.message)
    }

    /// The prompt of entry `ix` as the reports it holds, one card each;
    /// `None` when a person wrote it, which draws as their bubble.
    pub(super) fn report_cards(
        &mut self,
        ix: usize,
        text: &str,
        at: u64,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let reports = swarm::reports(text);
        if reports.is_empty() {
            return None;
        }
        let docs: Vec<Rc<Doc>> = (reports.iter().enumerate())
            .map(|(k, r)| self.report_doc(ix, k, r))
            .collect();
        let open = self.open.contains(&ix);
        // Find counts its matches down the cards: what the ones above hold.
        let mut above = 0;
        let cards = reports.iter().zip(&docs).enumerate().map(|(k, (r, doc))| {
            let find = self.find_for(ix).map(|f| {
                let skip = above;
                above += find_bar::hits_in(&doc.blocks, f.query);
                Find {
                    current: f.current.and_then(|c| c.checked_sub(skip)),
                    ..f
                }
            });
            let title = shown_title(r.title);
            let heading = if r.failed {
                t!("swarm-report-failed", name = title.clone())
            } else {
                t!("swarm-reported", name = title.clone())
            };
            let id = r.id.to_string();
            let folded = prompt_is_long(r.message)
                .then(|| markdown::fold(&doc.blocks, REPORT_LINES))
                .flatten();
            let long = folded.is_some();
            let blocks = folded.filter(|_| !open);
            let blocks = blocks.as_deref().unwrap_or(&doc.blocks);
            let head = crate::ui::focusable(crate::ui::labelled(
                div().id(SharedString::from(format!("report-open-{ix}-{k}"))),
                gpui::Role::Button,
                t!("agent-view-live-work-open", name = title),
            ))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(crate::ui::sp(8.))
            .cursor_pointer()
            .ty(Type::Body)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::content())
            .hover(|s| s.text_color(theme::text_muted()))
            .child(if r.failed {
                icon("alert-circle", 14.).text_color(theme::failed())
            } else {
                icon("tick02", 14.).text_color(theme::text_subtle())
            })
            .child(div().min_w_0().truncate().child(heading.clone()))
            // action: none, opens the session that sent this report.
            .on_click(
                cx.listener(move |_, _, _, cx| cx.emit(ThreadViewEvent::OpenSession(id.clone()))),
            );
            let more = long.then(|| {
                let label = if open {
                    t!("agent-view-show-less")
                } else {
                    t!("agent-view-show-more")
                };
                crate::ui::focusable(crate::ui::labelled(
                    div().id(SharedString::from(format!("report-more-{ix}-{k}"))),
                    gpui::Role::Button,
                    label.clone(),
                ))
                .aria_expanded(open)
                .mt(crate::ui::sp(4.))
                .px(crate::ui::sp(4.))
                .py(crate::ui::sp(2.))
                .rounded(crate::ui::rad(4.))
                .ty(Type::Label)
                .text_color(theme::text_subtle())
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                .child(label)
                // action: none, opens this card in place.
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(ix, cx)))
            });
            crate::ui::article(
                div().id(SharedString::from(format!("report-{ix}-{k}"))),
                heading,
                r.message.to_string(),
            )
            .flex()
            .flex_col()
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .bg(theme::raised())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .px(crate::ui::sp(12.))
                    .py(crate::ui::sp(8.))
                    .child(head)
                    .child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(fmt_clock(at)),
                    ),
            )
            .when(!r.message.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .px(crate::ui::sp(12.))
                        .pb(crate::ui::sp(8.))
                        .child(div().w_full().min_w_0().child(self.surface_faded(
                            report_surface(ix, k),
                            blocks,
                            MdStyle::reply(),
                            None,
                            find,
                            cx,
                        )))
                        .children(more),
                )
            })
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(16.))
                .pt(crate::ui::sp(6.))
                .pb(crate::ui::sp(12.))
                .children(cards.collect::<Vec<_>>())
                .into_any_element(),
        )
    }
}

/// What the outline's card says of a prompt that is reports: who reported.
pub(super) fn reports_line(text: &str) -> Option<String> {
    let reports = swarm::reports(text);
    let named =
        |r: &swarm::Report| t!("swarm-outline-report", name = shown_title(r.title)).to_string();
    (!reports.is_empty()).then(|| reports.iter().map(named).collect::<Vec<_>>().join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(id: &str, status: Status) -> WorkerSeen {
        WorkerSeen {
            id: id.into(),
            title: id.to_uppercase(),
            branch: None,
            status,
            stopped: false,
            since: 100,
        }
    }

    fn launch(title: Option<&str>, what: Launched) -> Launch {
        Launch {
            title: title.map(str::to_string),
            what,
        }
    }

    #[test]
    fn a_start_card_lists_what_each_start_is_now() {
        let seen = SwarmSeen {
            workers: vec![worker("w1", Status::Working), worker("w2", Status::Idle)],
            tickets: vec![
                ("q1".into(), TicketNow::Session("w2".into())),
                ("q2".into(), TicketNow::Waiting("Docs".into())),
                ("q3".into(), TicketNow::Dropped),
                ("q5".into(), TicketNow::Session("gone".into())),
            ],
            tickets_since: 50,
        };
        let queued = |t: &str| Launched::Queued(t.into());
        let launches = [
            launch(Some("Auth"), Launched::Session("w1".into())),
            launch(Some("Billing"), queued("q1")),
            launch(None, queued("q2")),
            launch(Some("Tests"), queued("q3")),
            launch(None, queued("q4")),
            // The session it became was removed.
            launch(Some("Old"), queued("q5")),
            // The worker `q1` became, named again by a later call.
            launch(None, Launched::Session("w2".into())),
        ];
        assert_eq!(
            start_lines(&launches, &seen, true),
            [
                StartLine::Worker(0),
                StartLine::Worker(1),
                StartLine::Queued("Docs".into()),
                StartLine::Dropped("Tests".into()),
                StartLine::Unknown("q4".into()),
            ]
        );
        // A turn of an earlier run: its tickets are not this queue's.
        assert_eq!(
            start_lines(&launches[..3], &seen, false),
            [
                StartLine::Worker(0),
                StartLine::Unknown("Billing".into()),
                StartLine::Unknown("q2".into()),
            ]
        );
    }

    #[test]
    fn the_outline_names_a_report_by_its_worker() {
        // Compared with the catalog, so the machine's language does not matter.
        let named = |title: &str| t!("swarm-outline-report", name = title).to_string();
        let done = swarm::report_text("w1", "Billing routes", Ok("Moved."));
        assert_eq!(reports_line(&done), Some(named("Billing routes")));
        let failed = swarm::report_text("w2", "Docs", Err("The usage limit was reached"));
        assert_eq!(
            reports_line(&format!("{done}\n\n{failed}")),
            Some(format!("{} · {}", named("Billing routes"), named("Docs")))
        );
        // A message of the person's that quotes a report reads as their message.
        assert_eq!(reports_line(&format!("See this:\n{done}")), None);
    }

    #[test]
    fn each_report_has_a_text_surface_of_its_own() {
        let mut ids = vec![PLAN_SURFACE, 0, 1, 70_000];
        for ix in [0, 1, 70_000] {
            ids.extend((0..3).map(|k| report_surface(ix, k)));
        }
        let all = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all);
    }

    #[test]
    fn a_stopped_worker_is_not_done() {
        let mut w = worker("w1", Status::Idle);
        assert_eq!(w.standing(), Standing::Done);
        w.stopped = true;
        assert_eq!(w.standing(), Standing::Stopped);
        // It was sent more to do since: the stop is of an earlier turn.
        w.status = Status::Working;
        assert_eq!(w.standing(), Standing::Working);
    }

    #[test]
    fn a_turns_clock_alone_does_not_redraw_the_swarm() {
        let seen = SwarmSeen {
            workers: vec![worker("w1", Status::Working)],
            ..Default::default()
        };
        let mut later = seen.clone();
        later.workers[0].since += 1;
        assert!(seen.draws_as(&later) && seen.lists_as(&later));
        later.workers[0].status = Status::NeedsInput;
        assert!(!seen.draws_as(&later));
        // Its lines are the same: no row is measured again.
        assert!(seen.lists_as(&later));
        later.workers.push(worker("w2", Status::Working));
        assert!(!seen.draws_as(&later) && !seen.lists_as(&later));
    }
}
