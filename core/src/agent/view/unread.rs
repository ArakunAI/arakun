//! Where the turns the user has not seen start: a divider above the first
//! turn that came while they were in another session or another app, with
//! how many came and whether one waits on them.
//!
//! The view knows what was on screen: it notes the turns each time it draws
//! in the focused window, and a hidden view does not draw. When the app sees
//! the agent finish or ask while the user is away, it calls
//! [`ThreadView::mark_unread`], and the divider goes above the turns that came
//! after the last ones the user saw. It stays until the user writes again.
//!
//! When the user comes back to it, a small model may recap those turns under
//! the divider ([`super::super::recap`]); the turns stay as they are.

use std::sync::atomic::AtomicBool;

use super::super::recap;
use super::*;
use crate::platform::StopOnDrop;

/// The recap under the unread divider.
#[derive(Debug, Default)]
enum Recap {
    /// The user has not come back to the divider yet.
    #[default]
    Unasked,
    /// Asked for the divider at turn `from`. Leaving this state (the user
    /// wrote, the divider moved, the view closed) stops the agent writing it.
    Writing {
        from: usize,
        _stop: StopOnDrop,
    },
    Written(SharedString),
    /// Turned off, not worth one, nobody to write it, or it failed.
    Skipped,
}

/// What the user has seen of the session, where the unread turns start, and
/// the recap of them.
#[derive(Debug, Default)]
pub(super) struct Unread {
    /// How many turns there were when the user last saw the session; None
    /// until it is first drawn in a focused window.
    seen: Option<usize>,
    /// The first turn the user has not seen, under the divider.
    from: Option<usize>,
    recap: Recap,
}

impl Unread {
    /// The user went away: the turns from the last ones they saw on are
    /// unread, with no recap yet. Gives the turns whose rows change: the old
    /// place, the new.
    fn mark(&mut self) -> Option<(Option<usize>, usize)> {
        let seen = self.seen?;
        if self.from == Some(seen) {
            return None;
        }
        self.recap = Recap::Unasked;
        Some((self.from.replace(seen), seen))
    }

    /// The view drew `turns` turns, in the focused window or not. The divider
    /// goes once the user wrote after it (`wrote_from(from)`), or when they
    /// look and no turn came after it: one that comes while they look is no
    /// news. Gives the turn whose row loses it.
    fn drawn(
        &mut self,
        turns: usize,
        active: bool,
        wrote_from: impl FnOnce(usize) -> bool,
    ) -> Option<usize> {
        if active {
            self.seen = Some(turns);
        }
        let from = self.from?;
        if (active && from >= turns) || from > turns || wrote_from(from) {
            self.from = None;
            self.recap = Recap::Unasked;
            return Some(from);
        }
        None
    }

    /// The divider the user is looking at, with no recap asked for yet.
    fn wants_recap(&self, active: bool) -> Option<usize> {
        self.from
            .filter(|_| active && matches!(self.recap, Recap::Unasked))
    }

    /// A recap is being written for the divider at `from`: the flag that
    /// stops it once nobody waits for it.
    fn writing(&mut self, from: usize) -> Arc<AtomicBool> {
        let stop = StopOnDrop::default();
        let flag = stop.flag();
        self.recap = Recap::Writing { from, _stop: stop };
        flag
    }

    /// The recap written for the divider at `from`, or `None` when it could
    /// not be. False, and dropped, when the divider has moved since.
    fn written(&mut self, from: usize, text: Option<String>) -> bool {
        let asked = matches!(self.recap, Recap::Writing { from: f, .. } if f == from);
        if !asked || self.from != Some(from) {
            return false;
        }
        self.recap = text.map_or(Recap::Skipped, |t| Recap::Written(t.into()));
        true
    }
}

impl ThreadView {
    /// The agent finished or asked while the user was away: what came since
    /// they last saw this session is unread.
    pub fn mark_unread(&mut self, cx: &mut Context<Self>) {
        let Some((old, new)) = self.unread.mark() else {
            return;
        };
        if let Some(old) = old {
            self.remeasure_turn_rows(old);
        }
        self.remeasure_turn_rows(new);
        cx.notify();
    }

    /// The recap asked for with `from`, or `None` when it could not be
    /// written. Dropped when the divider has moved since.
    pub fn set_recap(&mut self, from: usize, text: Option<String>, cx: &mut Context<Self>) {
        if self.unread.written(from, text) {
            self.remeasure_turn_rows(from);
            cx.notify();
        }
    }

    /// The user is back at the divider: ask for a recap once, when it is on
    /// and the new turns are many and long enough to need one.
    fn ask_recap(&mut self, from: usize, cx: &mut Context<Self>) {
        self.unread.recap = Recap::Skipped;
        if !crate::settings::recaps() {
            return;
        }
        let t = self.thread.read(cx);
        let Some(new) = self.turns.get(from..) else {
            return;
        };
        let Some(start) = new.first().map(|r| r.start) else {
            return;
        };
        let shown = shown_turns(t.entries(), new);
        let Some(transcript) = t
            .entries()
            .get(start..)
            .and_then(|e| recap::transcript(e, shown))
        else {
            return;
        };
        let namer = crate::settings::read(|s| s.branches.namer.clone());
        let Some((agent, model)) = recap::writer(&namer, t.kind()) else {
            return;
        };
        let stop = self.unread.writing(from);
        self.remeasure_turn_rows(from);
        cx.emit(ThreadViewEvent::Recap {
            from,
            agent,
            model,
            prompt: recap::prompt(&transcript),
            stop,
        });
    }

    /// Notes what the user sees, drops the divider when it is done with, and
    /// asks for a recap when the user is back at it. Called on each draw.
    pub(super) fn sync_unread(&mut self, window: &Window, cx: &mut Context<Self>) {
        let t = self.thread.read(cx);
        let turns = &self.turns;
        let wrote_from = |from: usize| {
            turns.get(from..).is_some_and(|turns| {
                turns.iter().any(|r| {
                    matches!(
                        t.entries().get(r.start).map(Arc::as_ref),
                        Some(Entry::User { .. })
                    )
                })
            })
        };
        let active = window.is_window_active();
        if let Some(gone) = self.unread.drawn(turns.len(), active, wrote_from) {
            self.remeasure_turn_rows(gone);
        } else if let Some(from) = self.unread.wants_recap(active) {
            self.ask_recap(from, cx);
        }
    }

    /// The divider above turn `ix`, when the unread turns start there.
    pub(super) fn unread_divider(&self, ix: usize, t: &Thread) -> Option<AnyElement> {
        if self.unread.from != Some(ix) {
            return None;
        }
        let turns = shown_turns(t.entries(), self.turns.get(ix..)?);
        if turns == 0 {
            return None;
        }
        let waiting = usize::from(t.pending_permission().is_some())
            + usize::from(t.pending_question().is_some())
            + usize::from(t.pending_secret().is_some());
        let recap = match &self.unread.recap {
            Recap::Writing { .. } => Some(recap_block(None)),
            Recap::Written(text) => Some(recap_block(Some(text))),
            Recap::Unasked | Recap::Skipped => None,
        };
        Some(
            div()
                .flex()
                .flex_col()
                .child(divider(turns, waiting))
                .children(recap)
                .into_any_element(),
        )
    }
}

/// The recap under the divider, or a quiet line while it is written.
fn recap_block(text: Option<&SharedString>) -> AnyElement {
    // Shown as the chat shows text: a secret in it hides, and redacted mode
    // covers what identifies the user.
    let text: Option<SharedString> =
        text.map(|t| crate::redact::chat_text(t).0.into_owned().into());
    let head = div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .ty(Type::Caption)
        .text_color(theme::text_faint())
        .child(icon("sparkles", 13.).text_color(theme::text_faint()))
        .child(match text {
            Some(_) => t!("agent-view-recap"),
            None => t!("agent-view-recap-writing"),
        });
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(4.))
        .px(crate::ui::sp(16.))
        .pb(crate::ui::sp(12.))
        .child(head)
        .when_some(text, |d, text| {
            d.child(
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .child(text.clone()),
            )
            .child(crate::ui::announcer(1, text))
        })
        .into_any_element()
}

/// How many of `turns` show something: a turn the agent took by itself and
/// left empty draws nothing, unless it says what woke the agent.
fn shown_turns(entries: &[Arc<Entry>], turns: &[Range<usize>]) -> usize {
    turns
        .iter()
        .filter(|r| {
            r.len() > 1
                || matches!(
                    entries.get(r.start).map(Arc::as_ref),
                    Some(Entry::User { .. } | Entry::AutoTurn { cause: Some(_), .. })
                )
        })
        .count()
}

fn divider(turns: usize, waiting: usize) -> AnyElement {
    let came = t!("agent-view-unread", count = turns);
    let needs = (waiting > 0).then(|| t!("agent-view-unread-needs-you", count = waiting));
    let said: SharedString = match &needs {
        Some(n) => format!("{came} · {n}").into(),
        None => came.clone(),
    };
    let label = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(6.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(came)
        .when_some(needs, |d, n| {
            d.child("·").child(div().text_color(amber()).child(n))
        })
        // Said once when it comes, and again when the count changes.
        .child(crate::ui::announcer(
            turns as u64 * 10 + waiting as u64,
            said,
        ));
    rule_divider(label.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn user() -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(
                serde_json::json!({"type": "user", "text": "como van?", "at": 0}),
            )
            .unwrap(),
        )
    }

    #[test]
    fn the_divider_goes_above_what_came_since_the_user_last_looked() {
        let mut u = Unread::default();
        assert_eq!(u.mark(), None, "never seen: nothing to mark");
        assert_eq!(u.drawn(2, true, |_| false), None);
        // Away in another session: hidden, the view does not draw.
        assert_eq!(u.mark(), Some((None, 2)));
        assert_eq!(u.mark(), None, "marked already");
        // Back, with two turns that came meanwhile: the divider stays.
        assert_eq!(u.drawn(4, true, |_| false), None);
        assert_eq!(u.from, Some(2));
        // Away again, in another app: the window draws, but not seen.
        assert_eq!(u.drawn(5, false, |_| false), None);
        assert_eq!(u.mark(), Some((Some(2), 4)));
        // The user writes: it goes.
        assert_eq!(u.drawn(6, true, |from| from <= 5), Some(4));
        assert_eq!(u.from, None);
    }

    #[test]
    fn a_divider_with_no_turn_under_it_goes_once_the_user_looks() {
        let mut u = Unread::default();
        u.drawn(3, true, |_| false);
        // The prompt's own turn ended while the user was away: nothing new.
        assert_eq!(u.mark(), Some((None, 3)));
        // Drawn in a window in the background, it waits.
        assert_eq!(u.drawn(3, false, |_| false), None);
        // The user looks: it goes, so a turn the agent starts now is no news.
        assert_eq!(u.drawn(3, true, |_| false), Some(3));
        assert_eq!(u.drawn(4, true, |_| false), None);
        assert_eq!(u.from, None);
    }

    #[test]
    fn a_recap_for_a_divider_that_moved_is_dropped() {
        let mut u = Unread::default();
        u.drawn(2, true, |_| false);
        u.mark();
        assert_eq!(u.wants_recap(false), None, "not while the user is away");
        assert_eq!(u.wants_recap(true), Some(2));
        let stop = u.writing(2);
        assert_eq!(u.wants_recap(true), None, "asked once");
        // The user looks, then leaves again, and more comes: it moves to 4.
        u.drawn(4, true, |_| false);
        u.mark();
        assert!(stop.load(Ordering::Relaxed), "the old recap's agent stops");
        assert!(!u.written(2, Some("old".into())), "its answer is dropped");
        assert!(matches!(u.recap, Recap::Unasked));
        assert_eq!(u.wants_recap(true), Some(4), "the new place gets its own");
    }

    #[test]
    fn marking_again_starts_the_recap_over() {
        let mut u = Unread::default();
        u.drawn(1, true, |_| false);
        u.mark();
        u.writing(1);
        assert!(u.written(1, Some("Fixed the test.".into())));
        assert!(matches!(&u.recap, Recap::Written(t) if t == "Fixed the test."));
        assert!(!u.written(1, Some("again".into())), "written once");
        assert_eq!(u.wants_recap(true), None);
        u.drawn(3, true, |_| false);
        u.mark();
        assert!(matches!(u.recap, Recap::Unasked));
    }

    #[test]
    fn a_failed_recap_is_not_asked_again() {
        let mut u = Unread::default();
        u.drawn(1, true, |_| false);
        u.mark();
        u.writing(1);
        assert!(u.written(1, None));
        assert!(matches!(u.recap, Recap::Skipped));
        assert_eq!(u.wants_recap(true), None);
    }

    #[test]
    fn writing_or_closing_stops_the_recap() {
        let mut u = Unread::default();
        u.drawn(1, true, |_| false);
        u.mark();
        let stop = u.writing(1);
        assert!(!stop.load(Ordering::Relaxed));
        // The user writes: the divider goes, and so does its recap.
        assert_eq!(u.drawn(3, true, |_| true), Some(1));
        assert!(stop.load(Ordering::Relaxed));
        assert!(!u.written(1, Some("late".into())));
        // The view closes while it is written.
        u.mark();
        let stop = u.writing(3);
        drop(u);
        assert!(stop.load(Ordering::Relaxed));
    }

    #[test]
    fn a_turn_that_shows_nothing_is_not_counted() {
        let entries = vec![
            user(),
            Arc::new(Entry::Agent { text: "va".into() }),
            Arc::new(Entry::AutoTurn {
                at: 0,
                elapsed_ms: None,
                tokens: None,
                cause: None,
            }),
            Arc::new(Entry::AutoTurn {
                at: 0,
                elapsed_ms: None,
                tokens: None,
                cause: None,
            }),
            Arc::new(Entry::Agent {
                text: "ya entregó".into(),
            }),
        ];
        let turns = turns_of(&entries);
        assert_eq!(turns.len(), 3);
        assert_eq!(
            shown_turns(&entries, &turns),
            2,
            "the empty one is left out"
        );
        assert_eq!(shown_turns(&entries, &turns[1..]), 1);
        assert_eq!(shown_turns(&entries, &turns[3..]), 0);
        // An empty one that says what woke the agent draws its row.
        let mut entries = entries;
        entries[2] = Arc::new(Entry::AutoTurn {
            at: 0,
            elapsed_ms: None,
            tokens: None,
            cause: Some("A scheduled wakeup fired".into()),
        });
        assert_eq!(shown_turns(&entries, &turns), 3);
    }
}
