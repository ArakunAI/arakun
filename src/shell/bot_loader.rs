//! What the bot does with the last thing said on an item, until its answer is
//! there: that it reads it, the step it is on, or why there is no answer.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::bot_look::avatar;
use super::{Shell, bot_item::step_row};
use crate::agent::{Entry, ThreadStatus};
use crate::bots::aside::{self, After, Kind, Stand};
use crate::bots::item::Item;
use crate::bots::{Bot, store};
use crate::island::{fmt_elapsed, one_line};
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _};

/// Past this the card says it is still going, so a long one doesn't look stuck.
const LONG: Duration = Duration::from_secs(60);

/// Where the last thing said on an item is, while its answer isn't there.
enum Now {
    Reading {
        decision: bool,
    },
    Working {
        step: Option<String>,
    },
    /// It asks something in its chat before it goes on.
    AsksInChat,
    Limit(u64),
    Stopped,
    Failed(Option<String>),
}

/// Three dots that light up one after the other.
pub(super) fn dots(color: Hsla) -> AnyElement {
    ui::motion::looping(Duration::from_millis(1200), move |t| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(4.))
            .children((0..3).map(|i| {
                // Each one a third of the loop after the one before.
                let at = (t - i as f32 / 3.).rem_euclid(1.);
                let lit = (1. - at * 2.).max(0.);
                div()
                    .size(px(4.))
                    .rounded_full()
                    .bg(color)
                    .opacity(0.35 + 0.65 * lit)
            }))
    })
}

/// The step the running turn is on: its latest tool call, in its own words.
pub(super) fn step_of(entries: &[Arc<Entry>]) -> Option<String> {
    entries
        .iter()
        .rev()
        .take_while(|e| !matches!(&***e, Entry::User { .. } | Entry::AutoTurn { .. }))
        .find_map(|e| match &**e {
            Entry::Tool(call) => {
                let says = call
                    .raw_input
                    .as_ref()
                    .and_then(|i| i["description"].as_str());
                Some(one_line(says.unwrap_or(&call.title)))
            }
            _ => None,
        })
        .filter(|s| !s.is_empty())
}

fn now_link(id: &'static str, label: SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
        .map(ui::focusable)
        .flex_none()
        .cursor_pointer()
        .ty(Type::Caption)
        .text_color(theme::text_muted())
        .hover(|d| d.text_color(theme::content()).underline())
        .child(label)
}

impl Shell {
    fn item_now(&self, bot: &Bot, n: u32, cx: &Context<Self>) -> Option<(Now, Option<Duration>)> {
        let t = self.home_thread(bot, cx)?;
        let (entries, busy) = (t.entries(), t.is_busy());
        let waits = aside::waits_after(entries, t.queued(), busy, n);
        if let ThreadStatus::Error(why) = t.status() {
            let open = |i: &Item| aside::unanswered_since(entries, i).is_some();
            let ours = waits.is_some() || self.bot_item(&bot.id, n).is_some_and(open);
            return ours.then(|| (Now::Failed(Some(one_line(&why))), None));
        }
        let Some((stand, _)) = aside::stand(entries, busy, n) else {
            // The chat still opens: to the person it is read already.
            let opens = waits == Some(After::Nothing) && !t.queue_paused();
            return opens.then_some((Now::Reading { decision: false }, None));
        };
        if let Some(at) = t.limit_due() {
            return Some((Now::Limit(at), None));
        }
        let now = match stand {
            Stand::Running { .. } if matches!(t.status(), ThreadStatus::NeedsInput) => {
                Now::AsksInChat
            }
            Stand::Running { acts: true } => Now::Working {
                step: step_of(entries),
            },
            Stand::Running { acts: false } => Now::Reading {
                decision: aside::last(entries).is_some_and(|a| a.kind == Kind::Decision),
            },
            Stand::Stopped => Now::Stopped,
            Stand::Failed(why) => Now::Failed(why.map(|w| one_line(&w))),
        };
        Some((now, t.turn_elapsed().filter(|_| busy)))
    }

    /// Under the person's message while the bot has not got to it.
    pub(super) fn item_waits_note(
        &self,
        bot: &Bot,
        n: u32,
        cx: &Context<Self>,
    ) -> Option<SharedString> {
        let t = self.home_thread(bot, cx)?;
        let after = aside::waits_after(t.entries(), t.queued(), t.is_busy(), n)?;
        Some(match after {
            _ if t.queue_paused() => t!("bots-item-sent-paused", bot = bot.name.as_str()),
            After::Nothing => return None,
            After::Same => t!("bots-item-sent-next"),
            After::Item(title) => t!("bots-item-sent-after", title = title),
            After::Work => t!("bots-item-sent-waits", bot = bot.name.as_str()),
        })
    }

    /// The card at the end of the item's thread, where the answer goes.
    pub(super) fn render_item_now(
        &self,
        bot: &Bot,
        n: u32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (now, elapsed) = self.item_now(bot, n, cx)?;
        let works = matches!(now, Now::Reading { .. } | Now::Working { .. });
        let long = elapsed.is_some_and(|e| e >= LONG);
        let id = bot.id.clone();
        let (says, color, under): (SharedString, Hsla, Option<SharedString>) = match &now {
            _ if works && long => (t!("bots-now-still"), theme::content(), None),
            Now::Reading { decision: false } => (t!("bots-now-reading"), theme::content(), None),
            Now::Reading { decision: true } => (t!("bots-now-decision"), theme::content(), None),
            Now::Working { .. } => (t!("bots-now-working"), theme::content(), None),
            Now::AsksInChat => (t!("bots-now-asks"), theme::needs_you(), None),
            Now::Limit(at) => (
                t!("bots-now-limit"),
                theme::content(),
                Some(t!(
                    "bots-now-limit-until",
                    when = crate::schedule::when(*at, crate::model::unix_now())
                )),
            ),
            Now::Stopped => (t!("bots-now-stopped"), theme::text_muted(), None),
            Now::Failed(why) => (
                match why {
                    Some(why) => t!("bots-now-failed", why = why.as_str()),
                    None => t!("bots-now-no-answer"),
                },
                theme::error().into(),
                None,
            ),
        };
        let step = match now {
            Now::Working { ref step } => step.clone(),
            _ => None,
        };
        let act = match now {
            Now::Reading { .. } | Now::Working { .. } => Some(
                now_link("bot-now-stop", t!("bots-now-stop"))
                    // action: none, the same as Stop in the bot's chat.
                    .on_click(cx.listener(move |this, _, _, cx| this.stop_bot_answer(&id, n, cx))),
            ),
            Now::AsksInChat => Some(
                now_link("bot-now-open", t!("bots-now-open-chat"))
                    // action: none, `open-session` opens the same chat.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(bot) = store::find(&store::root(), &id) {
                            let _ = this.open_home_chat(&bot, false, "", window, cx);
                        }
                    })),
            ),
            Now::Limit(_) => None,
            Now::Stopped | Now::Failed(_) => {
                let label = match now {
                    Now::Stopped => t!("bots-now-send-again"),
                    _ => t!("bots-first-again"),
                };
                Some(
                    now_link("bot-now-again", label)
                        // action: none, sends what the person said once more.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ask_bot_again(&id, n, cx);
                        })),
                )
            }
        };
        let card = div()
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::rad(8.))
            .border_1()
            .border_color(if works {
                theme::working().opacity(0.4)
            } else {
                theme::border()
            })
            .bg(theme::fill_raised())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .min_h(px(20.))
                    .child(div().min_w_0().ty(Type::Body).text_color(color).child(says))
                    .when(works, |d| d.child(dots(theme::working())))
                    .child(div().flex_1())
                    .children(elapsed.filter(|_| works).map(|e| {
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(fmt_elapsed(e))
                    }))
                    .children(act),
            )
            .children(step.map(|s| {
                div()
                    .truncate()
                    .ty(Type::Caption)
                    .font_family(theme::FONT_MONO)
                    .text_color(theme::text_subtle())
                    .child(s)
            }))
            .children(under.map(|u| {
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(u)
            }));
        let face = div()
            .rounded(ui::rad(6.))
            .when(works, |d| {
                d.border_1().border_color(theme::working()).p(ui::sp(2.))
            })
            .child(avatar(&bot.picture, 16.));
        Some(step_row(
            face.into_any_element(),
            true,
            card.into_any_element(),
        ))
    }

    /// On the item's card in the queue: that the bot answers there now, or
    /// what it answered while the person was elsewhere.
    pub(super) fn render_item_answer(
        &self,
        bot: &Bot,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let row = || {
            div()
                .flex()
                .items_center()
                .gap(ui::sp(6.))
                .min_w_0()
                .ty(Type::Caption)
        };
        let answers = match self.item_now(bot, item.number, cx) {
            Some((Now::Reading { .. } | Now::Working { .. }, elapsed)) => Some(elapsed),
            _ => None,
        };
        if let Some(elapsed) = answers {
            return Some(
                row()
                    .text_color(theme::working())
                    .child(dots(theme::working()))
                    .child(t!("bots-now-answering"))
                    .children(
                        elapsed
                            .map(|e| div().text_color(theme::text_faint()).child(fmt_elapsed(e))),
                    )
                    .into_any_element(),
            );
        }
        let said = one_line(item.unseen_answer()?);
        Some(
            row()
                .text_color(theme::content())
                .child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(theme::content()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(t!("bots-now-answered", words = said)),
                )
                .into_any_element(),
        )
    }

    /// The title of the item the bot answers on now, for its row.
    pub(super) fn bot_answers_on(&self, bot: &Bot, cx: &Context<Self>) -> Option<String> {
        let t = self.home_thread(bot, cx).filter(|t| t.is_busy())?;
        aside::running(t.entries()).map(|a| a.title)
    }

    /// Stops the answer, and lets the bot go on with what waits behind it.
    fn stop_bot_answer(&mut self, bot: &str, n: u32, cx: &mut Context<Self>) {
        if let Some(thread) = self.home_chat_live(bot) {
            thread.update(cx, |t, cx| {
                t.cancel(cx);
                t.resume_queue(cx);
            });
        }
        self.stop_item_work(bot, n, cx);
        cx.notify();
    }

    /// Sends again what got no answer.
    fn ask_bot_again(&mut self, bot: &str, n: u32, cx: &mut Context<Self>) {
        let Some(thread) = self.home_chat_live(bot) else {
            return;
        };
        thread.update(cx, |t, cx| {
            if matches!(t.status(), ThreadStatus::Error(_)) {
                return t.retry(cx);
            }
            let again = aside::stand(t.entries(), t.is_busy(), n).map(|(_, p)| p.to_string());
            if let Some(prompt) = again {
                t.send(prompt, cx);
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(title: &str, input: Option<serde_json::Value>) -> Arc<Entry> {
        let call = serde_json::json!({
            "id": "t", "title": title, "kind": "read", "status": "completed",
            "raw_input": input,
        });
        Arc::new(Entry::Tool(serde_json::from_value(call).unwrap()))
    }

    #[test]
    fn the_step_is_the_last_tool_in_words() {
        let asks = Arc::new(Entry::User {
            text: "why?".into(),
            at: 1,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        });
        let mut e = vec![call("Read old.js", None), asks];
        assert_eq!(step_of(&e), None, "the turn before doesn't count");
        e.push(call("Read src/discount.js", None));
        assert_eq!(step_of(&e).as_deref(), Some("Read src/discount.js"));
        let input = serde_json::json!({"command": "npm t", "description": "Run the tests"});
        e.push(call("npm t", Some(input)));
        e.push(Arc::new(Entry::Agent { text: "ok".into() }));
        assert_eq!(step_of(&e).as_deref(), Some("Run the tests"));
    }
}
