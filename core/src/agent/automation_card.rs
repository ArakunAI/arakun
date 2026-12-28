//! The card a session shows when its agent asks to add, change or remove an
//! automation (`arakun automation`). It is a permission like a tool call's,
//! so every device that shows those shows it, but only a person answers it:
//! nothing that allows an agent's own calls by itself does.
//!
//! The command waits in a terminal of the agent, which often gives up on it
//! or ends its turn first. The card stays through that: what it says is still
//! what gets saved.

use std::time::Duration;

use futures::channel::oneshot;
use gpui::{Context, SharedString, Task};
use serde_json::Value;

use super::super::secret::{Allowed, Why, next_id};
use super::{Approval, PermissionOption, PermissionRequest, Thread, ThreadEvent, ThreadStatus};
use crate::t;

/// How long the person has to answer.
pub const AUTOMATION_WAIT: Duration = Duration::from_secs(10 * 60);

/// A command that waits, by its card's `tool_call_id`.
pub(super) struct Waiting {
    card: String,
    reply: oneshot::Sender<Allowed>,
    _timeout: Task<()>,
}

const ALLOW: &str = "_arakun/automation-allow";
const DECLINE: &str = "_arakun/automation-decline";

/// Only the card's own option allows: an answer meant for something else, or
/// none, saves nothing.
fn meant(chosen: Option<&str>) -> Allowed {
    match chosen {
        Some(ALLOW) => Ok(true),
        Some(DECLINE) => Ok(false),
        _ => Err(Why::Stopped),
    }
}

impl Thread {
    /// Shows the card and hears the answer: `Ok(false)` declines. The same
    /// request again takes the older card's place, as an agent runs a command
    /// again that took too long.
    pub fn ask_automation(
        &mut self,
        ask: Approval,
        cx: &mut Context<Self>,
    ) -> oneshot::Receiver<Allowed> {
        let same = |p: &PermissionRequest| p.automation.as_deref() == Some(&ask);
        if let Some(old) = self.permissions.iter().find(|p| same(p)) {
            let card = old.tool_call_id.clone();
            self.end_automation_ask(&card, Err(Why::Closed));
        }
        let card = format!("arakun-automation-{}", next_id());
        let timer = cx.background_executor().timer(AUTOMATION_WAIT);
        let late = card.clone();
        let _timeout = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |t, cx| {
                if t.end_automation_ask(&late, Err(Why::TimedOut)) {
                    t.after_automation_asks(cx);
                }
            });
        });
        let option = |id: &str, name: SharedString, kind: &str| PermissionOption {
            id: id.into(),
            name: name.to_string(),
            kind: kind.into(),
        };
        self.permissions.push_back(PermissionRequest {
            rpc_id: Value::Null,
            tool_call_id: card.clone(),
            title: ask.headline(),
            options: vec![
                option(ALLOW, t!("automations-ask-allow"), "allow_once"),
                option(DECLINE, t!("automations-ask-decline"), "reject_once"),
            ],
            plan: None,
            session: None,
            secret: None,
            keychain: None,
            automation: Some(Box::new(ask)),
            fs_read: None,
        });
        let (reply, answer) = oneshot::channel();
        self.automation_asks.push(Waiting {
            card,
            reply,
            _timeout,
        });
        if self.status == ThreadStatus::Idle {
            self.set_status(ThreadStatus::NeedsInput, cx);
        }
        self.waits_for_person(cx);
        answer
    }

    /// The person chose, or the request went without a choice.
    pub(super) fn automation_answered(&mut self, card: &str, chosen: Option<&str>) {
        self.end_automation_ask(card, meant(chosen));
    }

    /// Takes one card away and answers its command; false when it was gone.
    fn end_automation_ask(&mut self, card: &str, answer: Allowed) -> bool {
        self.permissions.retain(|p| p.tool_call_id != card);
        let Some(at) = self.automation_asks.iter().position(|w| w.card == card) else {
            return false;
        };
        let _ = self.automation_asks.remove(at).reply.send(answer);
        true
    }

    /// Ends every card without an answer.
    pub(super) fn cancel_automation_asks(&mut self, why: Why, cx: &mut Context<Self>) {
        if self.automation_asks.is_empty() {
            return;
        }
        self.permissions.retain(|p| p.automation.is_none());
        for w in std::mem::take(&mut self.automation_asks) {
            let _ = w.reply.send(Err(why));
        }
        self.after_automation_asks(cx);
    }

    fn after_automation_asks(&mut self, cx: &mut Context<Self>) {
        self.after_input("", cx);
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    /// A turn ended with a card still up: the session waits on the person.
    pub(super) fn automation_still_asks(&mut self, cx: &mut Context<Self>) {
        if self.status == ThreadStatus::Idle && !self.automation_asks.is_empty() {
            self.set_status(ThreadStatus::NeedsInput, cx);
        }
    }

    /// Whether the turn ended while a card was still up.
    pub(super) fn rests_after_ask(&self) -> bool {
        self.turn_started.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_cards_own_option_allows() {
        assert_eq!(meant(Some(ALLOW)), Ok(true));
        assert_eq!(meant(Some(DECLINE)), Ok(false));
        for other in [None, Some("allow"), Some("allow_once"), Some("")] {
            assert_eq!(meant(other), Err(Why::Stopped), "{other:?}");
        }
    }
}
