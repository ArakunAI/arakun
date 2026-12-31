//! What Arakun told a bot about one of its items (`bots::aside`). The person
//! said it on the item, and the bot answers there, so the chat keeps only one
//! line for the decisions made one after the other, and nothing for the rest.

use super::*;
use crate::bots::aside::{self, Aside, Kind};
use crate::bots::group;

/// What the turn opens with, when Arakun wrote it about an item.
pub(super) fn aside_of(entries: &[Arc<Entry>], turn: &Range<usize>) -> Option<Aside> {
    match entries.get(turn.start).map(Arc::as_ref) {
        Some(Entry::User { text, .. }) => aside::parse(text),
        _ => None,
    }
}

/// The turn whose line tells the decisions of turn `ix`: the first of the
/// asides around it that is a decision.
fn first_of_run(entries: &[Arc<Entry>], turns: &[Range<usize>], ix: usize) -> usize {
    let mut first = ix;
    for j in (0..=ix).rev() {
        match turns.get(j).and_then(|t| aside_of(entries, t)) {
            Some(a) if a.kind == Kind::Decision => first = j,
            Some(_) => {}
            None => break,
        }
    }
    first
}

/// Where to measure again from when the turn at `entry` changed: its
/// decision may be told in a line further up.
pub(super) fn measured_from(entries: &[Arc<Entry>], turns: &[Range<usize>], entry: usize) -> usize {
    turns
        .iter()
        .position(|t| t.contains(&entry))
        .filter(|&ix| aside_of(entries, &turns[ix]).is_some())
        .map_or(entry, |ix| {
            turns[first_of_run(entries, turns, ix)].start.min(entry)
        })
}

/// The decisions the line at turn `ix` tells; empty when it has none.
pub(super) fn told_at(entries: &[Arc<Entry>], turns: &[Range<usize>], ix: usize) -> Vec<Aside> {
    let decision = |a: &Aside| a.kind == Kind::Decision;
    let here = turns.get(ix).and_then(|t| aside_of(entries, t));
    if !here.as_ref().is_some_and(decision) || first_of_run(entries, turns, ix) != ix {
        return Vec::new();
    }
    turns[ix..]
        .iter()
        .map_while(|t| aside_of(entries, t))
        .filter(decision)
        .collect()
}

/// The items' titles, each once.
fn titles(told: &[Aside]) -> String {
    let mut seen: Vec<u32> = Vec::new();
    let mut out: Vec<&str> = Vec::new();
    for a in told {
        if !seen.contains(&a.item) {
            seen.push(a.item);
            out.push(&a.title);
        }
    }
    out.join(", ")
}

/// What waited for the bot's new Home Chat, in words.
fn moved_line() -> SharedString {
    t!("agent-view-bot-moved")
}

fn back_line((how, who): (group::Back, &str)) -> SharedString {
    match how {
        group::Back::Finished => t!("agent-view-group-back", who = who),
        group::Back::Asks => t!("agent-view-group-asks", who = who),
        group::Back::Failed => t!("agent-view-group-failed", who = who),
    }
}

fn gray_line(says: SharedString) -> AnyElement {
    div()
        .px(crate::ui::sp(16.))
        .pb(crate::ui::sp(8.))
        .ty(Type::Body)
        .text_color(theme::text_subtle())
        .child(says)
        .into_any_element()
}

/// A queued prompt on its line over the message box: the person's words, and
/// not what Arakun adds for the bot.
pub(super) fn queued(prompt: &str) -> String {
    let what = if let Some(a) = aside::parse(prompt) {
        match (a.kind, prompt.trim_start().lines().nth(1)) {
            (Kind::Message | Kind::Decision, Some(said)) => {
                t!("agent-view-queued-item", item = a.title, what = said).to_string()
            }
            _ => a.title,
        }
    } else if let Some(back) = group::back_from(prompt) {
        back_line(back).to_string()
    } else if crate::bots::session::is_moved(prompt) {
        moved_line().to_string()
    } else if let Some(given) = group::given(prompt) {
        given.text.to_string()
    } else {
        prompt.to_string()
    };
    what.replace('\n', " ")
}

/// When the turn's prompt was sent.
fn asked_at(turn: &[Arc<Entry>]) -> Option<u64> {
    match turn.first().map(Arc::as_ref) {
        Some(Entry::User { at, .. }) => Some(*at),
        _ => None,
    }
}

impl ThreadView {
    /// A prompt Arakun wrote for the bot, sent `at`, as a gray line: its
    /// group's work, with what was asked for when it is
    /// a member's task. The rest of it is for the bot. Work that came back
    /// has no line when its thread shows above.
    pub(super) fn group_line<'a>(
        &self,
        prompt: &'a str,
        at: u64,
        cx: &App,
    ) -> Option<(AnyElement, Option<&'a str>)> {
        if let Some(back) = group::back_from(prompt) {
            // The thread is only where the person asked for it: after `/new`
            // that is the chat before.
            let entries = self.thread.read(cx).entries();
            let mut here = self.turns.iter().map_while(|t| entries.get(t.clone()));
            let told = here.any(|t| {
                let from = asked_at(t).filter(|from| *from < at);
                from.is_some_and(|from| self.under_turns.iter().any(|(u, _)| *u == from))
            });
            let line = if told {
                div().into_any_element()
            } else {
                gray_line(back_line(back))
            };
            return Some((line, None));
        }
        if crate::bots::session::is_moved(prompt) {
            return Some((gray_line(moved_line()), None));
        }
        let given = group::given(prompt)?;
        let line = t!("agent-view-group-given", bot = given.leader);
        Some((gray_line(line), Some(given.text)))
    }

    /// Puts each view under the turn whose prompt was sent then.
    pub fn set_under_turns(&mut self, views: Vec<(u64, gpui::AnyView)>, cx: &mut Context<Self>) {
        let ids = |v: &[(u64, gpui::AnyView)]| {
            let ids = v.iter().map(|(at, v)| (*at, v.entity_id()));
            ids.collect::<Vec<_>>()
        };
        if ids(&views) == ids(&self.under_turns) {
            return;
        }
        self.under_turns = views;
        self.list.remeasure();
        cx.notify();
    }

    /// The view under the turn sent `at` is taller or shorter now.
    pub fn under_turn_changed(&mut self, at: u64, cx: &mut Context<Self>) {
        let entries = self.thread.read(cx).entries();
        let turns = self.turns.iter();
        let mut there = turns.map(|t| entries.get(t.clone()).and_then(asked_at) == Some(at));
        if let Some(ix) = there.position(|here| here) {
            self.remeasure_turn_rows(ix);
            cx.notify();
        }
    }

    pub(super) fn under_turn(&self, turn: &[Arc<Entry>]) -> Option<AnyElement> {
        let at = asked_at(turn)?;
        let (_, view) = self.under_turns.iter().find(|(from, _)| *from == at)?;
        let view = div()
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(8.))
            .child(view.clone());
        Some(view.into_any_element())
    }

    pub(super) fn has_learned(&self, turn: &[Arc<Entry>], t: &Thread) -> bool {
        asked_at(turn).is_some_and(|at| t.learned_at(at).next().is_some())
    }

    /// "Remembered: You prefer one commit per fix", with the way back.
    pub(super) fn learned_line(
        &self,
        turn: &[Arc<Entry>],
        t: &Thread,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let mut col = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(crate::ui::sp(4.))
            .px(crate::ui::sp(16.))
            .py(crate::ui::sp(4.));
        let mut any = false;
        for l in t.learned_at(asked_at(turn)?) {
            any = true;
            let (new, what) = l.says();
            let says = match (l.undone, new) {
                (true, true) => t!("agent-view-unlearned", what = what),
                (true, false) => t!("agent-view-put-back", what = what),
                (false, true) => t!("agent-view-learned", what = what),
                (false, false) => t!("agent-view-forgot", what = what),
            };
            let id = l.id;
            let undo = t!("agent-view-learned-undo");
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .max_w_full()
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(4.))
                    .rounded(crate::ui::rad(8.))
                    .bg(theme::fill_raised())
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(icon("note01", 12.).text_color(theme::text_faint()))
                    .child(div().min_w_0().truncate().child(says))
                    .when(!l.undone, |d| {
                        d.child(
                            div()
                                .id(("learned-undo", id as usize))
                                .map(|d| crate::ui::labelled(d, gpui::Role::Button, undo.clone()))
                                .map(crate::ui::focusable)
                                .flex_none()
                                .cursor_pointer()
                                .text_color(theme::link())
                                .hover(|d| d.underline())
                                .child(undo)
                                // action: none, the same as `arakun bot memory undo`.
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.thread.update(cx, |t, cx| t.undo_learned(id, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        any.then(|| col.into_any_element())
    }

    /// "You decided 2 things · Bank signature, Discounts", and what they were once opened.
    pub(super) fn decided_line(
        &self,
        start: usize,
        told: &[Aside],
        cx: &Context<Self>,
    ) -> AnyElement {
        let open = self.folds.contains(&start);
        let label = t!("agent-view-decided", count = told.len());
        let on: SharedString = format!("· {}", titles(told)).into();
        div()
            .flex()
            .flex_col()
            .px(crate::ui::sp(16.))
            .pb(crate::ui::sp(8.))
            .child(
                div()
                    .id(("decided", start))
                    .map(|d| crate::ui::labelled(d, gpui::Role::Button, label.clone()))
                    .aria_expanded(open)
                    .map(crate::ui::focusable)
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .py(crate::ui::sp(4.))
                    .cursor_pointer()
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .hover(|d| d.text_color(theme::text_muted()))
                    .child(chevron(
                        ("decided-chevron", start),
                        open,
                        icon("arrow-right01", 14.).text_color(theme::text_subtle()),
                    ))
                    .child(div().flex_none().child(label))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(theme::text_faint())
                            .child(on),
                    )
                    // action: none, folds a line of this chat.
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(start, cx))),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .ml(crate::ui::sp(6.))
                        .pl(crate::ui::sp(16.))
                        .border_l_1()
                        .border_color(theme::border())
                        .flex()
                        .flex_col()
                        .gap(crate::ui::sp(4.))
                        .children(told.iter().map(|a| {
                            div()
                                .flex()
                                .gap(crate::ui::sp(12.))
                                .ty(Type::Body)
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(160.))
                                        .truncate()
                                        .text_color(theme::text_faint())
                                        .child(a.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(theme::text_muted())
                                        .child(a.chose.clone()),
                                )
                        })),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::item::Item;

    #[test]
    fn a_queued_prompt_shows_only_what_the_person_said() {
        let item = Item {
            number: 3,
            title: "Fix the total".into(),
            ..Default::default()
        };
        let sent = aside::message(&item, "How many tests?");
        assert_eq!(queued(&sent), "On Fix the total: How many tests?");
        let done = aside::work(3, "Fix the total", "Fern: done");
        assert_eq!(queued(&done), "Fix the total");
        assert_eq!(queued("two\nlines"), "two lines");
    }

    fn chat(prompts: &[String]) -> (Vec<Arc<Entry>>, Vec<Range<usize>>) {
        let mut entries = Vec::new();
        for text in prompts {
            entries.push(Arc::new(Entry::User {
                text: text.clone(),
                at: 1,
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            }));
            entries.push(Arc::new(Entry::Agent { text: "ok".into() }));
        }
        let turns = turns_of(&entries);
        (entries, turns)
    }

    #[test]
    fn decisions_in_a_row_share_one_line() {
        let twelve = crate::bots::Item {
            number: 12,
            ..Default::default()
        };
        let (e, t) = chat(&[
            "hi".into(),
            aside::message(&twelve, "why?"),
            aside::decision(9, "Bank", "Fake key", ""),
            aside::message(&twelve, "look"),
            aside::decision(12, "Discounts", "Follow the review", ""),
            "and now?".into(),
            aside::decision(14, "Refunds", "Merge it", ""),
        ]);
        let items = |ix| {
            let told = told_at(&e, &t, ix);
            told.iter().map(|a| a.item).collect::<Vec<_>>()
        };
        assert_eq!(items(2), [9, 12]);
        assert_eq!(items(6), [14]);
        for quiet in [0, 1, 3, 4, 5] {
            assert!(items(quiet).is_empty(), "{quiet}");
        }
        assert_eq!(titles(&told_at(&e, &t, 2)), "Bank, Discounts");
        // One more decision redraws the line that tells it.
        assert_eq!(measured_from(&e, &t, t[4].start), t[2].start);
        assert_eq!(measured_from(&e, &t, t[5].start), t[5].start);
    }
}
