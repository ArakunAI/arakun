//! Where the turns the user has not seen start: a divider above the first
//! turn that came while they were in another session or another app, with
//! how many came and whether one waits on them.
//!
//! The view knows what was on screen: it notes the turns each time it draws
//! in the focused window, and a hidden view does not draw. When the app sees
//! the agent finish or ask while the user is away, it calls
//! [`ThreadView::mark_unread`], and the divider goes above the turns that came
//! after the last ones the user saw. It stays until the user writes again.

use super::*;

impl ThreadView {
    /// The agent finished or asked while the user was away: what came since
    /// they last saw this session is unread.
    pub fn mark_unread(&mut self, cx: &mut Context<Self>) {
        let Some(seen) = self.seen_turns else {
            return;
        };
        if self.unread_from == Some(seen) {
            return;
        }
        if let Some(old) = self.unread_from.replace(seen) {
            self.remeasure_turn_rows(old);
        }
        self.remeasure_turn_rows(seen);
        cx.notify();
    }

    /// Notes what the user sees, and drops the divider once they wrote
    /// after it. Called on each draw.
    pub(super) fn sync_unread(&mut self, window: &Window, cx: &App) {
        if window.is_window_active() {
            self.seen_turns = Some(self.turns.len());
        }
        let Some(from) = self.unread_from else {
            return;
        };
        let t = self.thread.read(cx);
        let wrote = self.turns.get(from..).is_some_and(|turns| {
            turns.iter().any(|r| {
                matches!(
                    t.entries().get(r.start).map(Arc::as_ref),
                    Some(Entry::User { .. })
                )
            })
        });
        if wrote || from > self.turns.len() {
            self.unread_from = None;
            self.remeasure_turn_rows(from);
        }
    }

    /// The divider above turn `ix`, when the unread turns start there.
    pub(super) fn unread_divider(&self, ix: usize, t: &Thread) -> Option<AnyElement> {
        if self.unread_from != Some(ix) {
            return None;
        }
        let turns = shown_turns(t.entries(), self.turns.get(ix..)?);
        if turns == 0 {
            return None;
        }
        let waiting = usize::from(t.pending_permission().is_some())
            + usize::from(t.pending_question().is_some())
            + usize::from(t.pending_secret().is_some());
        Some(divider(turns, waiting))
    }
}

/// How many of `turns` show something: a turn the agent took by itself and
/// left empty draws nothing.
fn shown_turns(entries: &[Arc<Entry>], turns: &[Range<usize>]) -> usize {
    turns
        .iter()
        .filter(|r| {
            r.len() > 1
                || matches!(
                    entries.get(r.start).map(Arc::as_ref),
                    Some(Entry::User { .. })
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

    fn user() -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(
                serde_json::json!({"type": "user", "text": "como van?", "at": 0}),
            )
            .unwrap(),
        )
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
    }
}
