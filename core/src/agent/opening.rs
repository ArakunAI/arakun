//! The first prompt of a new session, shown as sent while its folder is made
//! and its agent starts. It goes out as soon as the agent can take it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, SharedString};

use super::{AgentKind, Backend, Entry, SessionMeta, Thread, ThreadEvent, ThreadStatus, unix_now};
use crate::agent::Focus;
use crate::t;

/// The session's folder, when it is made for it.
#[derive(Clone, Debug, PartialEq)]
pub enum Folder {
    /// `copying` once git writes the files, after asking the server what is new.
    Making {
        copying: bool,
    },
    Made(Duration),
    Failed(String),
}

#[derive(Default)]
pub(super) struct State {
    /// The first prompt shows at once instead of waiting in the queue.
    on: bool,
    folder: Option<Folder>,
    /// The entry of the prompt that has not gone out yet.
    entry: Option<usize>,
    /// When the step it waits on started.
    since: Option<Instant>,
}

impl State {
    pub(super) fn waits_for_folder(&self) -> bool {
        matches!(self.folder, Some(Folder::Making { .. } | Folder::Failed(_)))
    }

    pub(super) fn step_started(&mut self) {
        self.since = Some(Instant::now());
    }
}

impl Thread {
    /// [`Thread::start_new`], with the first prompt shown as sent while the
    /// agent starts. With `making`, the folder is still being made: the agent
    /// starts once [`Thread::folder_made`] says it is there.
    pub fn start_opening(
        kind: AgentKind,
        cwd: std::path::PathBuf,
        focus: Focus,
        making: bool,
        cx: &mut App,
    ) -> Entity<Thread> {
        cx.new(|cx| {
            let meta = SessionMeta::new(kind, cwd.clone(), focus);
            let mut this = Thread::new(kind, cwd, Some(meta));
            this.opening.on = true;
            this.opening.step_started();
            this.opening.folder = making.then_some(Folder::Making { copying: false });
            this.connect(cx);
            this
        })
    }

    /// The first prompt shows as sent and has not reached the agent.
    pub fn is_opening(&self) -> bool {
        self.opening.entry.is_some()
    }

    /// [`Self::is_opening`], with nothing wrong so far.
    pub fn is_starting(&self) -> bool {
        self.is_opening() && !matches!(self.status, ThreadStatus::Error(_))
    }

    pub fn opening_folder(&self) -> Option<&Folder> {
        self.opening.folder.as_ref()
    }

    /// How long the step the first prompt waits on has taken.
    pub fn opening_elapsed(&self) -> Duration {
        self.opening.since.map_or(Duration::ZERO, |t| t.elapsed())
    }

    /// What the agent's start is doing, when it says more than that it starts:
    /// installing its adapter, signing in.
    pub fn opening_detail(&self) -> Option<SharedString> {
        let agent = self.kind.label();
        self.status_detail.clone().filter(|d| {
            *d != super::starting_line(self.kind)
                && *d != t!("agent-thread-connecting", agent = agent)
        })
    }

    /// Git has what it needs from the server and writes the files now.
    pub fn folder_copying(&mut self, cx: &mut Context<Self>) {
        if let Some(Folder::Making { copying }) = &mut self.opening.folder {
            *copying = true;
            cx.notify();
        }
    }

    /// The folder is there: the agent starts in it. `text` is the first
    /// prompt with the files it mentions as they are found from there.
    pub fn folder_made(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        if !self.opening.waits_for_folder() {
            return;
        }
        self.opening.folder = Some(Folder::Made(self.opening_elapsed()));
        if let Some((ix, text)) = self.opening.entry.zip(text)
            && let Some(Entry::User { text: shown, .. }) =
                self.entries.get_mut(ix).map(Arc::make_mut)
            && *shown != text
        {
            *shown = text;
            self.entries_changed(ix, cx);
        }
        self.connect(cx);
    }

    /// The folder could not be made; [`Thread::retry`] asks for it again.
    pub fn folder_failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.opening.folder = Some(Folder::Failed(why.clone()));
        self.set_status(ThreadStatus::Error(why), cx);
    }

    /// Asks whoever hosts the thread for the folder again, when it could not
    /// be made. Whether it did.
    pub(super) fn retry_folder(&mut self, cx: &mut Context<Self>) -> bool {
        if !matches!(self.opening.folder, Some(Folder::Failed(_))) {
            return false;
        }
        self.opening.folder = Some(Folder::Making { copying: false });
        self.opening.step_started();
        self.set_status(ThreadStatus::Connecting, cx);
        cx.emit(ThreadEvent::FolderWanted);
        true
    }

    /// Takes back what the user sent and the agent has not seen: the first
    /// prompt, then those queued behind it.
    /// For a thread that is about to go: its views are not told.
    pub fn take_unsent(&mut self) -> Vec<String> {
        let first = self.opening_text();
        if let Some(ix) = std::mem::take(&mut self.opening).entry {
            self.entries.remove(ix);
        }
        self.urgent = 0;
        first
            .into_iter()
            .chain(std::mem::take(&mut self.queue))
            .collect()
    }

    /// Stops a session that has not started its first turn: the prompt the
    /// agent has not seen waits in the queue, paused, for the user to send
    /// it. [`Thread::cancel`] has no turn to stop then. Whether one waited.
    pub fn hold_opening(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.park_opening() {
            return false;
        }
        cx.emit(ThreadEvent::Reset);
        cx.emit(ThreadEvent::StatusChanged);
        self.meta_changed(cx);
        true
    }

    /// [`Self::hold_opening`] without telling anyone. The folder it may
    /// still wait for stays as it is: the agent starts in it all the same.
    fn park_opening(&mut self) -> bool {
        let Some(text) = self.opening_text() else {
            return false;
        };
        if let Some(ix) = self.opening.entry.take() {
            self.entries.remove(ix);
        }
        self.queue.insert(0, text);
        self.urgent = 0;
        self.queue_paused = true;
        true
    }

    /// The first prompt, until it goes out.
    pub fn opening_text(&self) -> Option<String> {
        match self.entries.get(self.opening.entry?).map(Arc::as_ref) {
            Some(Entry::User { text, .. }) => Some(text.clone()),
            _ => None,
        }
    }

    /// The entries and queue to save: a prompt the agent has not seen is
    /// still a queued one, so a restart keeps it to send.
    pub(super) fn saved_parts(&self) -> (Vec<Arc<Entry>>, Vec<String>) {
        let (mut entries, mut queue) = (self.entries.clone(), self.queue.clone());
        if let (Some(ix), Some(text)) = (self.opening.entry, self.opening_text()) {
            entries.remove(ix);
            queue.insert(0, text);
        }
        (entries, queue)
    }

    /// Shows `prompt` as sent when it is the first of a session that is still
    /// starting. Whether it did; otherwise it goes the usual way.
    pub(super) fn open_with(&mut self, prompt: &str, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.opening.on) || self.ready() {
            return false;
        }
        let ix = self.push_entry(
            Entry::User {
                text: prompt.to_string(),
                at: unix_now(),
                elapsed_ms: None,
                message_id: None,
                tokens: None,
                shell_changes: Vec::new(),
            },
            cx,
        );
        self.opening.entry = Some(ix);
        cx.emit(ThreadEvent::StatusChanged);
        self.meta_changed(cx);
        true
    }

    /// Sends the first prompt the chat already shows. Whether there was one.
    pub(super) fn send_opening(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.opening_text() else {
            return false;
        };
        let ix = self.opening.entry;
        self.opening = State::default();
        // Nothing was said before it, so a rewind to it starts over; native
        // Droid gets an id of its own in `start_turn`.
        if self.backend == Backend::Acp
            && let Some(Entry::User { message_id, .. }) = ix
                .and_then(|ix| self.entries.get_mut(ix))
                .map(Arc::make_mut)
        {
            *message_id = Some(String::new());
        }
        self.turn_user = ix;
        let text = self.with_notes(text);
        self.start_turn(text, false, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Arc<Entry> {
        Arc::new(Entry::User {
            text: text.into(),
            at: 0,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        })
    }

    fn opening() -> Thread {
        let mut t = Thread::new(AgentKind::Claude, "/p".into(), None);
        t.entries = vec![user("first")];
        t.queue = vec!["second".into()];
        t.opening = State {
            entry: Some(0),
            ..State::default()
        };
        t
    }

    #[test]
    fn a_prompt_the_agent_never_got_is_saved_as_queued() {
        let t = opening();
        let (entries, queue) = t.saved_parts();
        assert!(entries.is_empty());
        assert_eq!(queue, ["first", "second"]);
        // On screen it stays as sent.
        assert_eq!((t.entries.len(), t.queue.len()), (1, 1));
    }

    #[test]
    fn stop_gives_back_everything_not_sent() {
        let mut t = opening();
        assert_eq!(t.take_unsent(), ["first", "second"]);
        assert!(!t.is_opening());
        assert!(t.entries.is_empty() && t.queue.is_empty());
        assert!(t.take_unsent().is_empty());
    }

    #[test]
    fn a_start_that_is_stopped_keeps_its_prompt_in_the_queue_paused() {
        let mut t = opening();
        t.opening.folder = Some(Folder::Making { copying: false });
        assert!(t.park_opening());
        assert!(!t.is_opening() && t.entries.is_empty());
        assert_eq!(t.queue, ["first", "second"]);
        assert!(t.queue_paused());
        // Its agent still starts once the folder is there.
        assert!(t.opening.waits_for_folder());
        // Nothing left to stop.
        assert!(!t.park_opening());
    }

    #[test]
    fn the_agent_waits_for_its_folder() {
        let waits = |folder| {
            State {
                folder,
                ..State::default()
            }
            .waits_for_folder()
        };
        assert!(waits(Some(Folder::Making { copying: true })));
        assert!(waits(Some(Folder::Failed("no space".into()))));
        assert!(!waits(Some(Folder::Made(Duration::ZERO))));
        assert!(!waits(None));
    }

    #[test]
    fn a_failed_start_is_not_starting_but_keeps_the_prompt() {
        let mut t = opening();
        assert!(t.is_starting());
        t.status = ThreadStatus::Error("no folder".into());
        assert!(!t.is_starting());
        assert!(t.is_opening());
    }
}
