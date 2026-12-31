//! The chat's side of `request_secret` (`super::secret`): the requests its
//! agent waits on, and how each ends. Values pass through here only on their
//! way to [`secret::keep`] or [`secret::file`]; no entry, event or saved file holds one. A
//! server's session shows the request its server sends, and the answer goes
//! back there ([`RemoteAction::Secret`]), only over a private connection.

use std::collections::VecDeque;
use std::path::Path;

use futures::StreamExt as _;
use futures::channel::oneshot;
use gpui::{Context, SharedString, Task};

use super::super::saved_secret;
use super::super::secret::{
    self, Allowed, Deliver, ForPerson, McpCommand, Outcome, Route, SecretRequest, Typed, Why,
};
use super::{
    AgentKind, PermissionOption, PermissionRequest, RemoteAction, Thread, ThreadEvent, ThreadStatus,
};
use crate::t;

/// A request on show, and the agent's tool call waiting on it.
pub(super) struct Pending {
    request: SecretRequest,
    reply: oneshot::Sender<Outcome>,
    _timeout: Option<Task<()>>,
}

/// The request a server's session shows, as its server sent it.
struct RemoteSecret {
    request: SecretRequest,
    /// Whether every connection between here and the agent is encrypted.
    private: bool,
    /// Answered here, and the answer is on its way: the card is gone.
    answered: bool,
}

/// Where a session's agent is, for what the person's keychain can give it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AgentPlace {
    /// On this computer, or on a server of the person's own.
    #[default]
    Own,
    /// In a cloud environment, by its label in the account and its name.
    Cloud { label: String, name: String },
    /// On a server that may be a cloud environment: the account has not said.
    Unknown,
}

/// What a chat keeps for its requests.
#[derive(Default)]
pub(super) struct Secrets {
    /// A server's session: the request its server shows.
    remote: Option<RemoteSecret>,
    place: AgentPlace,
    /// Where this chat's calls arrive while its agent runs.
    route: Option<Route>,
    /// They may be for the services of the bot this chat works for.
    services: bool,
    /// Arakun's MCP server for this chat's session, when there is one.
    pub(super) server: Option<McpCommand>,
    _pump: Option<Task<()>>,
    pending: VecDeque<Pending>,
    /// The agent's calls that wait for the user to let the project use the
    /// keychain. Each has its card among the thread's permissions.
    keychain: Vec<Waiting>,
}

/// A `use_saved_secret` that waits, by its card's `tool_call_id`.
struct Waiting {
    card: String,
    reply: oneshot::Sender<Allowed>,
    _timeout: Task<()>,
}

/// The answers of the keychain's card.
const ALLOW: &str = "_arakun/keychain-allow";
const DECLINE: &str = "_arakun/keychain-decline";

impl Secrets {
    /// Whether the chat's agent is offered the services of its bot.
    pub(super) fn has_services(&self) -> bool {
        self.services
    }

    /// The chat's id, for what a bot asks from it: known only once the agent
    /// starts.
    pub(super) fn named(&self, session: &str) {
        if let Some(route) = &self.route {
            route.named(session);
        }
    }

    fn push(&mut self, asked: secret::Asked, timeout: Option<Task<()>>) {
        self.pending.push_back(Pending {
            request: asked.request,
            reply: asked.reply,
            _timeout: timeout,
        });
    }

    /// Keeps what the user typed for the project in `cwd`, one value per
    /// field, and answers the agent with a handle for each. On an error the
    /// request stays open.
    fn save(&mut self, id: u64, values: Vec<String>, cwd: &Path) -> Result<(), String> {
        let at = self
            .pending
            .iter()
            .position(|p| p.request.id == id)
            .ok_or_else(|| t!("agent-secret-card-stopped-waiting").to_string())?;
        let request = &self.pending[at].request;
        if values.len() != request.fields.len() || values.iter().any(|v| v.is_empty()) {
            return Err(t!("agent-secret-card-fill-every-field").to_string());
        }
        let named = request
            .fields
            .iter()
            .map(|f| f.name.clone())
            .zip(values)
            .collect();
        let outcome = match request.deliver {
            Deliver::Handle => {
                let session = self.route.as_ref().map_or("", Route::token);
                Outcome::Saved(secret::keep(cwd, session, id, named)?)
            }
            Deliver::File => Outcome::Filed(secret::file(named)?),
        };
        self.end(id, outcome);
        Ok(())
    }

    /// [`Secrets::save`], and the values saved for the project too, under
    /// `name` ([`saved_secret::names_for`]); `taken` are the secrets the
    /// project has already. With `references`, the values were read from a
    /// password manager, and the project keeps the references instead.
    /// Returns what to list in the project's state. On an error nothing is
    /// kept and the request stays open.
    fn save_kept(
        &mut self,
        id: u64,
        values: Vec<String>,
        references: Option<&[String]>,
        name: &str,
        taken: &[saved_secret::Saved],
        cwd: &Path,
    ) -> Result<Vec<saved_secret::Saved>, String> {
        let request = &self
            .pending
            .iter()
            .find(|p| p.request.id == id)
            .ok_or_else(|| t!("agent-secret-card-stopped-waiting").to_string())?
            .request;
        if values.len() != request.fields.len() || values.iter().any(|v| v.is_empty()) {
            return Err(t!("agent-secret-card-fill-every-field").to_string());
        }
        if references.is_some_and(|r| r.len() != values.len()) {
            return Err(t!("agent-secret-card-fill-every-field").to_string());
        }
        let labels: Vec<String> = request.fields.iter().map(|f| f.label.clone()).collect();
        let mut taken = taken.to_vec();
        let mut names = Vec::with_capacity(labels.len());
        for n in saved_secret::names_for(name, &labels) {
            let n = saved_secret::check_name(&n, &taken, None)?;
            taken.push(saved_secret::Saved {
                id: String::new(),
                name: n.clone(),
                env: None,
                reference: None,
            });
            names.push(n);
        }
        let undo = |stored: &[saved_secret::Saved]| stored.iter().for_each(saved_secret::remove);
        let mut stored: Vec<saved_secret::Saved> = Vec::with_capacity(names.len());
        for (i, (n, v)) in names.iter().zip(&values).enumerate() {
            let kept = match references {
                Some(r) => saved_secret::store_reference(n, &r[i]),
                None => saved_secret::store(n, v),
            };
            match kept {
                Ok(s) => stored.push(s),
                Err(e) => {
                    undo(&stored);
                    return Err(t!("agent-secret-card-save-failed", error = e).to_string());
                }
            }
        }
        if let Err(e) = self.save(id, values, cwd) {
            undo(&stored);
            return Err(e);
        }
        Ok(stored)
    }

    /// A device's answer: declines with `None`, or saves the values. Values
    /// that came over a path that is not `private` are refused, and the
    /// request stays open. True when a request ended.
    fn answer(
        &mut self,
        id: u64,
        values: Option<Typed>,
        private: bool,
        cwd: &Path,
    ) -> Result<bool, String> {
        match secret::answer(values, private)? {
            Some(values) => self.save(id, values.0, cwd).map(|()| true),
            None => Ok(self.end(id, Outcome::Declined)),
        }
    }

    /// Answers one request; false when it was not open.
    fn end(&mut self, id: u64, outcome: Outcome) -> bool {
        let Some(at) = self.pending.iter().position(|p| p.request.id == id) else {
            return false;
        };
        if let Some(p) = self.pending.remove(at) {
            let _ = p.reply.send(outcome);
        }
        true
    }

    /// Answers every request as cancelled; false when none was open.
    fn cancel(&mut self, why: Why) -> bool {
        let open = !self.pending.is_empty();
        for p in std::mem::take(&mut self.pending) {
            let _ = p.reply.send(Outcome::Cancelled(why));
        }
        open
    }
}

impl Thread {
    /// A fresh address for this chat's requests, for the agent about to start.
    /// Requests to the old one end as cancelled. Returns the token for the
    /// server's environment.
    pub(super) fn open_secret_route(&mut self, cx: &mut Context<Self>) -> Option<String> {
        self.close_secret_route(cx);
        let bot = self.services_for();
        self.secrets.services = bot.is_some();
        if self.remote || !(secret::offered_to(self.kind) || bot.is_some()) {
            return None;
        }
        let (route, mut rx) = Route::open(&self.cwd, bot)?;
        let token = route.token().to_string();
        self.secrets.route = Some(route);
        self.secrets._pump = Some(cx.spawn(async move |this, cx| {
            while let Some(asked) = rx.next().await {
                let shown = this.update(cx, |t, cx| match asked {
                    ForPerson::Secret(asked) => t.secret_asked(asked, cx),
                    ForPerson::Keychain(asked) => t.keychain_asked(asked, cx),
                });
                if shown.is_err() {
                    break;
                }
            }
        }));
        Some(token)
    }

    /// The bot whose services this session's agent may use through Arakun.
    fn services_for(&self) -> Option<secret::ForBot> {
        #[cfg(feature = "bots")]
        if crate::bots::own_tools::can_hold(self.kind) {
            return self
                .gated_by()
                .map(|bot| secret::ForBot { bot, session: None });
        }
        None
    }

    /// Ends every request and closes the address.
    pub(super) fn close_secret_route(&mut self, cx: &mut Context<Self>) {
        self.cancel_secrets(Why::Closed, cx);
        self.cancel_automation_asks(Why::Closed, cx);
        self.secrets.route = None;
        self.secrets.server = None;
        self.secrets._pump = None;
    }

    fn secret_asked(&mut self, asked: secret::Asked, cx: &mut Context<Self>) {
        let id = asked.request.id;
        let timer = cx.background_executor().timer(asked.request.timeout);
        let timeout = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |t, cx| {
                t.end_secret(id, Outcome::Cancelled(Why::TimedOut), cx)
            });
        });
        self.secrets.push(asked, Some(timeout));
        self.waits_for_person(cx);
    }

    pub(super) fn waits_for_person(&mut self, cx: &mut Context<Self>) {
        if self.status == ThreadStatus::Working {
            self.set_status(ThreadStatus::NeedsInput, cx);
        }
        cx.emit(ThreadEvent::NeedsPermission);
        cx.notify();
    }

    /// Asks whether the project's agents may use the keychain, with a card
    /// like a tool call's, so every device that shows those shows it.
    fn keychain_asked(&mut self, asked: secret::AskedKeychain, cx: &mut Context<Self>) {
        let card = format!("arakun-keychain-{}", secret::next_id());
        let timer = cx.background_executor().timer(secret::DEFAULT_TIMEOUT);
        let late = card.clone();
        let _timeout = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |t, cx| t.keychain_timed_out(&late, cx));
        });
        let option = |id: &str, name: SharedString, kind: &str| PermissionOption {
            id: id.into(),
            name: name.to_string(),
            kind: kind.into(),
        };
        self.permissions.push_back(PermissionRequest {
            rpc_id: serde_json::Value::Null,
            tool_call_id: card.clone(),
            title: format!(
                "{} {}",
                t!("agent-keychain-asks", name = &*asked.name),
                t!("agent-keychain-asks-why")
            ),
            options: vec![
                option(ALLOW, t!("agent-keychain-allow"), "allow_once"),
                option(DECLINE, t!("agent-keychain-decline"), "reject_once"),
            ],
            plan: None,
            session: None,
            secret: None,
            keychain: Some(asked.name),
            automation: None,
            fs_read: None,
        });
        self.secrets.keychain.push(Waiting {
            card,
            reply: asked.reply,
            _timeout,
        });
        self.waits_for_person(cx);
    }

    /// One answer is for every call that waits: they are of one project.
    /// `chosen` is `None` when the request ended without one.
    pub(super) fn keychain_answered(&mut self, chosen: Option<&str>, cx: &mut Context<Self>) {
        let answer = match chosen {
            Some(ALLOW) => Ok(true),
            Some(DECLINE) => Ok(false),
            _ => Err(Why::Stopped),
        };
        if self.end_keychain(answer) && answer == Ok(true) {
            cx.emit(ThreadEvent::KeychainAllowed);
        }
    }

    /// Takes the keychain's cards away and answers their calls; false when
    /// none was open.
    fn end_keychain(&mut self, answer: Allowed) -> bool {
        self.permissions.retain(|p| p.keychain.is_none());
        let waiting = std::mem::take(&mut self.secrets.keychain);
        let open = !waiting.is_empty();
        for w in waiting {
            let _ = w.reply.send(answer);
        }
        open
    }

    fn keychain_timed_out(&mut self, card: &str, cx: &mut Context<Self>) {
        let Some(at) = self.secrets.keychain.iter().position(|w| w.card == card) else {
            return;
        };
        let _ = self
            .secrets
            .keychain
            .remove(at)
            .reply
            .send(Err(Why::TimedOut));
        self.permissions.retain(|p| p.tool_call_id != card);
        self.secret_ended(cx);
    }

    /// The request the card shows: the oldest one still open.
    pub fn pending_secret(&self) -> Option<&SecretRequest> {
        self.secrets
            .pending
            .front()
            .map(|p| &p.request)
            .or_else(|| {
                let r = self.secrets.remote.as_ref().filter(|r| !r.answered)?;
                Some(&r.request)
            })
    }

    /// Whether what is typed into the card may go: always for a session
    /// here, and for a server's session when its connection is encrypted.
    pub fn secret_private(&self) -> bool {
        self.secrets.remote.as_ref().is_none_or(|r| r.private)
    }

    /// Whether the card may save what is typed for the project too: only in
    /// a session here, where the project's state is.
    pub fn can_keep_secrets(&self) -> bool {
        !self.remote
    }

    /// Where the agent that waits is, when the card may offer the keychain: on
    /// every private connection. What the keychain says about the place is
    /// [`crate::keychain::agents::access`]'s to answer.
    pub fn keychain_place(&self) -> Option<&AgentPlace> {
        self.pending_secret()
            .filter(|_| self.secret_private())
            .map(|_| &self.secrets.place)
    }

    /// Where the agent of a server's session is.
    pub fn set_remote_place(&mut self, place: AgentPlace) {
        self.secrets.place = place;
    }

    /// What a server's session waits on, as the server sent it
    /// (`phone::wire::secret`). `connection_private` says whether this app
    /// reaches the server encrypted.
    pub fn set_remote_secret(
        &mut self,
        wire: &serde_json::Value,
        connection_private: bool,
        cx: &mut Context<Self>,
    ) {
        let old = self.secrets.remote.take();
        self.secrets.remote = SecretRequest::from_wire(wire).map(|(request, private)| {
            let answered = old
                .as_ref()
                .is_some_and(|o| o.answered && o.request.id == request.id);
            RemoteSecret {
                request,
                private: private && connection_private,
                answered,
            }
        });
        let asked = self
            .secrets
            .remote
            .as_ref()
            .is_some_and(|r| old.as_ref().is_none_or(|o| o.request.id != r.request.id));
        if asked {
            cx.emit(ThreadEvent::NeedsPermission);
        }
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    /// The answer to a server's session did not reach the server: the card
    /// shows again.
    pub(super) fn remote_secret_undelivered(&mut self) {
        if let Some(r) = &mut self.secrets.remote {
            r.answered = false;
        }
    }

    /// Answers the card: saves `values`, one per field, or declines with
    /// `None`. `private` says whether they came over an encrypted path (the
    /// card here always does). On an error the card stays, so nothing is lost.
    pub fn answer_secret(
        &mut self,
        id: u64,
        values: Option<Typed>,
        private: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let private = private && self.secret_private();
        if self.remote {
            let values = secret::answer(values, private)?;
            let r = self
                .secrets
                .remote
                .as_mut()
                .filter(|r| r.request.id == id && !r.answered)
                .ok_or_else(|| t!("agent-secret-card-stopped-waiting").to_string())?;
            if let Some(v) = &values
                && (v.0.len() != r.request.fields.len() || v.0.iter().any(String::is_empty))
            {
                return Err(t!("agent-secret-card-fill-every-field").to_string());
            }
            r.answered = true;
            cx.emit(ThreadEvent::Remote(RemoteAction::Secret { id, values }));
            cx.emit(ThreadEvent::Changed);
            cx.notify();
            return Ok(());
        }
        if self.secrets.answer(id, values, private, &self.cwd)? {
            self.secret_ended(cx);
        }
        Ok(())
    }

    /// Saves what the user typed, one value per field, and hands the agent
    /// a handle for each. With `keep_as`, the values are saved for the
    /// project too, under that name ([`saved_secret::names_for`]), and
    /// [`ThreadEvent::SecretsSaved`] asks the shell to list them. With
    /// `references`, the card read the values from a password manager, and
    /// the project keeps the references, not the values. On an error the
    /// card stays, so nothing is lost.
    pub fn save_secret(
        &mut self,
        id: u64,
        values: Vec<String>,
        references: Option<&[String]>,
        keep_as: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(name) = keep_as.filter(|_| !self.remote) else {
            return self.answer_secret(id, Some(Typed(values)), true, cx);
        };
        let taken = super::super::sandbox::saved(&self.cwd);
        let saved = self
            .secrets
            .save_kept(id, values, references, name, &taken, &self.cwd)?;
        self.secret_ended(cx);
        cx.emit(ThreadEvent::SecretsSaved(saved));
        Ok(())
    }

    pub fn decline_secret(&mut self, id: u64, cx: &mut Context<Self>) {
        let _ = self.answer_secret(id, None, true, cx);
    }

    /// Ends every open request without an answer.
    pub(super) fn cancel_secrets(&mut self, why: Why, cx: &mut Context<Self>) {
        let keychain = self.end_keychain(Err(why));
        if !self.secrets.cancel(why) && !keychain {
            return;
        }
        // Callers settle the turn; this only stops saying it waits on the user.
        if self.status == ThreadStatus::NeedsInput {
            let status = self.resting_status();
            self.set_status(status, cx);
        }
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    fn end_secret(&mut self, id: u64, outcome: Outcome, cx: &mut Context<Self>) {
        if self.secrets.end(id, outcome) {
            self.secret_ended(cx);
        }
    }

    fn secret_ended(&mut self, cx: &mut Context<Self>) {
        self.after_input("", cx);
        cx.emit(ThreadEvent::Changed);
        cx.notify();
    }

    /// Arakun's MCP server, as this session's `mcpServers` over ACP. Codex has
    /// it in its config instead, with a longer tool timeout.
    pub(super) fn acp_mcp_servers(&self) -> serde_json::Value {
        match &self.secrets.server {
            Some(server) if self.kind != AgentKind::Codex => serde_json::json!([server.acp()]),
            _ => serde_json::json!([]),
        }
    }

    /// The same for Droid's own protocol.
    pub(super) fn droid_mcp_servers(&self) -> serde_json::Value {
        match &self.secrets.server {
            Some(server) => serde_json::json!([server.droid()]),
            None => serde_json::json!([]),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::{
        Entry, SessionMeta, ToolCall, ToolStatus, Transcript, Usage, parse_tool_content,
    };
    use super::*;
    use std::sync::Arc;

    fn ask(args: &serde_json::Value) -> (Route, oneshot::Receiver<Outcome>, secret::Asked) {
        let (route, mut rx) = Route::open(Path::new("/p"), None).unwrap();
        let answer = secret::ask(route.token(), args).unwrap();
        let Ok(ForPerson::Secret(asked)) = rx.try_recv() else {
            panic!("no request");
        };
        (route, answer, asked)
    }

    fn thread_file(meta: SessionMeta, entries: Vec<Arc<Entry>>, queue: Vec<String>) -> String {
        serde_json::to_string(&Transcript {
            version: 1,
            meta,
            entries,
            usage: Usage::default(),
            fork_point: None,
            interrupted: false,
            resume: false,
            restart_note: None,
            queue,
            handoff: None,
            notes: Vec::new(),
            subagents: Vec::new(),
        })
        .unwrap()
    }

    #[test]
    fn no_field_value_reaches_the_transcript_or_the_thread_file() {
        const USER: &str = "octocat-not-in-the-session";
        const PASSWORD: &str = "hunter2-not-in-the-session";
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let args = json!({
            "label": "GitHub login",
            "reason": "To push the branch.",
            "fields": [{"name": "user", "label": "User name"}, {"name": "password"}],
        });
        let (_route, mut answer, asked) = ask(&args);
        let id = asked.request.id;
        t.secrets.push(asked, None);
        assert_eq!(t.pending_secret().unwrap().label, "GitHub login");

        t.secrets
            .save(id, vec![USER.into(), PASSWORD.into()], &t.cwd)
            .unwrap();
        assert!(t.pending_secret().is_none());

        // What Arakun's MCP server answers, and the agent shows as the call's result.
        let outcome = answer.try_recv().unwrap().unwrap();
        let call = json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": secret::TOOL, "arguments": args}})
        .to_string();
        let reply = secret::mcp_reply(&call, |tool, args| {
            secret::run_tool(|_| Ok(outcome.to_json()), tool, args)
        })
        .unwrap();
        let result = &reply["result"];
        let content: Vec<_> = result["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!({"type": "content", "content": c}))
            .collect();
        t.entries.push(Arc::new(Entry::Tool(ToolCall {
            id: "toolu_1".into(),
            title: "mcp__arakun__request_secret".into(),
            kind: "other".into(),
            status: ToolStatus::Completed,
            content: parse_tool_content(&json!(content)),
            locations: Vec::new(),
            raw_input: Some(args.clone()),
            raw_output: Some(result.to_string()),
            added: 0,
            removed: 0,
            terminal_output: String::new(),
            terminal_dropped_lines: 0,
            exit_code: None,
            elapsed_ms: None,
            parent: None,
            tool_name: None,
            secret: None,
            images: Vec::new(),
        })));

        let saved = thread_file(t.meta(), t.entries.clone(), t.queue.clone());
        for value in [USER, PASSWORD] {
            assert!(!saved.contains(value), "{value} is in the thread file");
            assert!(
                !reply.to_string().contains(value),
                "{value} went to the agent"
            );
        }
        assert!(saved.contains("secret-ref:"), "the outcome is recorded");

        // The values wait behind the handles, for this project only, once.
        let Outcome::Saved(handles) = outcome else {
            panic!("not saved: {outcome:?}");
        };
        assert_eq!(handles[0].0, "user");
        let password = &handles[1].1;
        assert!(secret::take(password, Path::new("/elsewhere")).is_err());
        assert_eq!(
            secret::take(password, Path::new("/p")).unwrap().expose(),
            PASSWORD
        );
        assert!(secret::take(password, Path::new("/p")).is_err());
    }

    #[test]
    fn a_card_saved_for_the_project_keeps_each_field_under_a_name() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let args = json!({
            "label": "Staging DB",
            "reason": "To run the migration.",
            "fields": [{"name": "user", "label": "User"}, {"name": "pw", "label": "Password"}],
        });
        let (_route, mut answer, asked) = ask(&args);
        let id = asked.request.id;
        t.secrets.push(asked, None);
        let taken = [saved_secret::Saved {
            id: "old".into(),
            name: "staging db (user)".into(),
            env: None,
            reference: None,
        }];
        let values = || vec!["admin".to_string(), "pw-kept".to_string()];
        // A name the project has already: nothing is kept, the card stays.
        assert!(
            t.secrets
                .save_kept(id, values(), None, "Staging DB", &taken, &t.cwd)
                .is_err()
        );
        assert!(t.pending_secret().is_some());
        assert!(
            matches!(answer.try_recv(), Ok(None)),
            "the agent still waits"
        );

        let saved = t
            .secrets
            .save_kept(id, values(), None, " Staging DB ", &[], &t.cwd)
            .unwrap();
        let names: Vec<&str> = saved.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Staging DB (User)", "Staging DB (Password)"]);
        assert_eq!(saved_secret::value(&saved[1]).unwrap().expose(), "pw-kept");
        // The agent got its one-use handles as before.
        assert!(matches!(answer.try_recv(), Ok(Some(Outcome::Saved(h))) if h.len() == 2));
        saved.iter().for_each(saved_secret::remove);
    }

    #[test]
    fn a_card_answered_from_a_password_manager_keeps_the_reference() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let (_route, mut answer, asked) =
            ask(&json!({"label": "Stripe key", "reason": "To test."}));
        let id = asked.request.id;
        t.secrets.push(asked, None);
        let reference = "op://Dev/card-stripe/credential".to_string();
        let value = crate::password_manager::read_text(&reference).unwrap();
        let saved = t
            .secrets
            .save_kept(
                id,
                vec![value.expose().into()],
                Some(std::slice::from_ref(&reference)),
                "Stripe key",
                &[],
                &t.cwd,
            )
            .unwrap();
        assert_eq!(saved[0].reference.as_deref(), Some(reference.as_str()));
        assert_eq!(
            saved_secret::value(&saved[0]).unwrap().expose(),
            "value-of-card-stripe"
        );
        // The agent got a handle for the value that was read.
        let Ok(Some(Outcome::Saved(h))) = answer.try_recv() else {
            panic!("no handle");
        };
        assert_eq!(
            secret::take(&h[0].1, Path::new("/p")).unwrap().expose(),
            "value-of-card-stripe"
        );
    }

    #[test]
    fn a_failed_save_keeps_the_request_open() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        let (_route, mut answer, asked) = ask(&json!({"label": "Token", "reason": "To deploy."}));
        let id = asked.request.id;
        t.secrets.push(asked, None);
        assert!(t.secrets.save(id, vec![String::new()], &t.cwd).is_err());
        assert!(t.secrets.save(id + 1000, vec!["x".into()], &t.cwd).is_err());
        assert!(t.pending_secret().is_some());
        assert!(
            matches!(answer.try_recv(), Ok(None)),
            "the agent still waits"
        );
    }

    #[test]
    fn values_from_an_unencrypted_path_are_refused() {
        const VALUE: &str = "token-sent-in-the-clear";
        let mut secrets = Secrets::default();
        let (_route, mut answer, asked) = ask(&json!({"label": "Token", "reason": "To deploy."}));
        let id = asked.request.id;
        secrets.push(asked, None);

        let refused = secrets.answer(id, Some(Typed(vec![VALUE.into()])), false, Path::new("/p"));
        assert_eq!(refused, Err(secret::NOT_PRIVATE.to_string()));
        assert_eq!(secrets.pending.len(), 1, "the card stays open");
        assert!(
            matches!(answer.try_recv(), Ok(None)),
            "the agent still waits"
        );

        // Over the relay or Tailscale it goes.
        assert_eq!(
            secrets.answer(id, Some(Typed(vec![VALUE.into()])), true, Path::new("/p")),
            Ok(true)
        );
        let Some(Outcome::Saved(handles)) = answer.try_recv().unwrap() else {
            panic!("not saved");
        };
        assert_eq!(
            secret::take(&handles[0].1, Path::new("/p"))
                .unwrap()
                .expose(),
            VALUE
        );

        // Declining sends nothing, so a plain path may carry it.
        let (_b, mut declined, asked) = ask(&json!({"label": "PIN", "reason": "To pair."}));
        let id = asked.request.id;
        secrets.push(asked, None);
        assert_eq!(secrets.answer(id, None, false, Path::new("/p")), Ok(true));
        assert_eq!(declined.try_recv().unwrap(), Some(Outcome::Declined));
    }

    #[test]
    fn declining_and_cancelling_tell_the_agent() {
        let mut secrets = Secrets::default();
        let (_a, mut declined, asked) = ask(&json!({"label": "PIN", "reason": "To pair."}));
        let id = asked.request.id;
        secrets.push(asked, None);
        assert!(secrets.end(id, Outcome::Declined));
        assert_eq!(declined.try_recv().unwrap(), Some(Outcome::Declined));

        let (_b, mut first, asked1) = ask(&json!({"label": "A", "reason": "r"}));
        let (_c, mut second, asked2) = ask(&json!({"label": "B", "reason": "r"}));
        secrets.push(asked1, None);
        secrets.push(asked2, None);
        assert!(secrets.cancel(Why::NewMessage));
        assert!(!secrets.cancel(Why::NewMessage), "nothing left open");
        for answer in [&mut first, &mut second] {
            assert_eq!(
                answer.try_recv().unwrap(),
                Some(Outcome::Cancelled(Why::NewMessage))
            );
        }
    }

    #[test]
    fn a_file_request_gives_a_private_file_and_no_handle() {
        const VALUE: &str = "sudo-password-not-in-the-session";
        let mut secrets = Secrets::default();
        let (_route, mut answer, asked) =
            ask(&json!({"label": "sudo", "reason": "To install.", "deliver": "file"}));
        let id = asked.request.id;
        assert_eq!(asked.request.deliver, Deliver::File);
        secrets.push(asked, None);
        secrets
            .save(id, vec![VALUE.into()], Path::new("/p"))
            .unwrap();
        let outcome = answer.try_recv().unwrap().unwrap();
        let Outcome::Filed(files) = &outcome else {
            panic!("not filed: {outcome:?}");
        };
        let path = Path::new(&files[0].1);
        assert_eq!(std::fs::read_to_string(path).unwrap(), VALUE);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }
        assert!(!outcome.text().contains(VALUE));
        assert!(outcome.text().contains(&files[0].1));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_keychain_is_offered_on_every_private_connection() {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        assert_eq!(t.keychain_place(), None);
        let two = json!({
            "label": "Staging DB", "reason": "To run the migration.",
            "fields": [{"name": "user"}, {"name": "pw"}],
        });
        let (_route, _answer, asked) = ask(&two);
        let mut there = asked.request.clone();
        t.secrets.push(asked, None);
        assert_eq!(t.keychain_place(), Some(&AgentPlace::Own));

        // A server's session, over a private connection and over another one.
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        there.id = 7;
        let mut remote = |private| {
            t.secrets.remote = Some(RemoteSecret {
                request: there.clone(),
                private,
                answered: false,
            });
            t.keychain_place().cloned()
        };
        assert_eq!(remote(true), Some(AgentPlace::Own));
        assert_eq!(remote(false), None);
    }
}
