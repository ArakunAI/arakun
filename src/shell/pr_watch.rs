//! Watching the pull request a session opened. Once a turn links a new pull
//! request, the session offers to watch it. While it does, the pull request
//! is read every few minutes, and new review threads and failed checks go
//! back to the session as a prompt (`github::pr::watch` decides which), only
//! while it has nothing else to do. The watch ends when the pull request is
//! merged or closed, or from the Session tab.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, SharedString, Window};

use super::Shell;
use crate::agent::Thread;
use crate::ci::LogLine;
use crate::github::Error;
use crate::github::pr::{self, ItemRef, LOGS_READ, Pull, Watch, WatchStep};
use crate::model::Status;
use crate::t;

/// How often a watched pull request is read. Reviews take minutes, and every
/// read is a few `gh` calls.
const POLL: Duration = Duration::from_secs(3 * 60);

/// What one read brought: the pull request and the ends of the logs of its
/// new failed checks, by check name.
type Read = Result<(Pull, Vec<(String, Vec<LogLine>)>), Error>;

/// `#41` of a pull request's address.
fn label(url: &str) -> String {
    match url.rsplit('/').next().filter(|n| n.parse::<u64>().is_ok()) {
        Some(n) => format!("#{n}"),
        None => t!("pr-watch-the-pull-request").into(),
    }
}

/// Reads the pull request and the logs of up to [`LOGS_READ`] of its new
/// failed checks. Blocks: run it off the main thread.
fn read(item: &ItemRef, watch: &Watch, host: &str) -> Read {
    let pull = pr::fetch_pull(item)?;
    let logs = pr::new_failures(watch, &pull)
        .iter()
        .filter_map(|c| Some((pr::check_name(c), c.failed_job(&item.repo, host)?)))
        .take(LOGS_READ)
        .filter_map(|(name, job)| Some((name, pr::check_log(item, job).ok()?)))
        .collect();
    Ok((pull, logs))
}

impl Shell {
    /// Reads the watched pull requests every [`POLL`] while the window is open.
    pub(super) fn start_pr_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pr_watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok(watched) = this.update(cx, |this, _| this.watched()) else {
                    return;
                };
                for (env, id, watch) in watched {
                    let host = pr::gh_host();
                    // The address came from what an agent wrote: only one on
                    // the host `gh` talks to is read.
                    let Some(item) = ItemRef::from_url_on(&watch.url, &host) else {
                        continue;
                    };
                    let (url, at) = (watch.url.clone(), item.clone());
                    let got = cx
                        .background_spawn(crate::guard::task(
                            async move { read(&at, &watch, &host) },
                        ))
                        .await;
                    let done = this.update_in(cx, |this, window, cx| {
                        this.watch_read(&env, &id, &item, &url, got, window, cx)
                    });
                    if done.is_err() {
                        return;
                    }
                }
            }
        }));
    }

    /// The watched sessions, with what each watches. A server's sessions
    /// are left out: their checkout is there.
    fn watched(&self) -> Vec<(PathBuf, SharedString, Watch)> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| e.remote.is_none())
            .flat_map(|e| {
                e.sessions
                    .iter()
                    .filter_map(|s| Some((e.path.clone(), s.id.clone(), s.watch.clone()?)))
            })
            .collect()
    }

    /// The pull requests the person's own sessions watch, not a bot's workers.
    #[cfg(feature = "bots")]
    pub(super) fn watched_by_person(&self) -> Vec<ItemRef> {
        self.projects
            .iter()
            .flat_map(|p| &p.environments)
            .filter(|e| e.remote.is_none())
            .flat_map(|e| &e.sessions)
            .filter(|s| s.bot.is_none())
            .filter_map(|s| ItemRef::from_url(&s.watch.as_ref()?.url))
            .collect()
    }

    /// The pull request the session `id` of `env_path` watches, if any:
    /// None when it can't watch one (a server's session).
    pub(super) fn watching(&self, env_path: &Path, id: &str) -> Option<Option<String>> {
        let env = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .find(|e| e.path == env_path)?;
        if env.remote.is_some() {
            return None;
        }
        let s = env.sessions.iter().find(|s| s.id.as_ref() == id)?;
        Some(s.watch.as_ref().map(|w| w.url.clone()))
    }

    /// After a turn linked a new pull request: offers to watch it, unless
    /// the session already does. Watching it replaces a watch on another one.
    pub(super) fn offer_watch(
        &mut self,
        env_path: &Path,
        id: &str,
        thread: &Entity<Thread>,
        cx: &mut Context<Self>,
    ) {
        // A bot follows pull requests with its automations.
        #[cfg(feature = "bots")]
        if crate::bots::session::in_bots_folder(&crate::bots::store::root(), env_path) {
            return;
        }
        let Some(url) = thread.read(cx).meta().pr else {
            return;
        };
        match self.watching(env_path, id) {
            Some(Some(watched)) if watched == url => {}
            Some(_) => thread.update(cx, |t, cx| t.offer_watch(url, cx)),
            None => {}
        }
    }

    /// Starts watching `url` for the session, or stops with None.
    pub(super) fn set_watch(
        &mut self,
        env_path: &Path,
        id: &str,
        url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session_mut(env_path, id) else {
            return;
        };
        let text: String = match (&url, &s.watch) {
            (Some(url), _) => t!("pr-watch-watching", pr = label(url)).into(),
            (None, Some(w)) => t!("pr-watch-stopped", pr = label(&w.url)).into(),
            (None, None) => return,
        };
        s.watch = url.map(Watch::new);
        if let Some(live) = &s.live {
            live.thread.update(cx, |t, cx| {
                t.drop_watch_offer(cx);
                t.post_notice(text, false, cx)
            });
        }
        self.save(cx);
        cx.notify();
    }

    /// The person wrote to the session: failed checks get their rounds again.
    pub(super) fn watch_took_over(&mut self, env_path: &Path, id: &str) {
        if let Some(w) = self
            .session_mut(env_path, id)
            .and_then(|s| s.watch.as_mut())
        {
            w.rounds = 0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn watch_read(
        &mut self,
        env_path: &Path,
        id: &str,
        item: &ItemRef,
        url: &str,
        got: Read,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let busy = self.check_running(id);
        let Some(s) = self.session_mut(env_path, id) else {
            return;
        };
        // Stopped, or watching another one, while it was read.
        let Some(mut watch) = s.watch.clone().filter(|w| w.url == url) else {
            return;
        };
        let (pull, logs) = match got {
            Ok(got) => got,
            Err(e) => {
                eprintln!("arakun: could not read {url}: {}", e.text());
                return;
            }
        };
        // Whatever is new waits for the turn (or the person) to finish.
        let busy = busy || matches!(s.status, Status::Working | Status::NeedsInput);
        if busy && pull.open() {
            return;
        }
        let label = label(url);
        match pr::watch_step(&mut watch, item, &pull, &logs) {
            WatchStep::Wait => return,
            WatchStep::Done { merged } => {
                s.watch = None;
                let how = if merged { "merged" } else { "closed" };
                let text: String = t!("pr-watch-stopped-done", pr = &label, how = how).into();
                if let Some(live) = &s.live {
                    live.thread
                        .update(cx, |t, cx| t.post_notice(text, false, cx));
                }
            }
            WatchStep::GiveUp { notice } => {
                s.watch = Some(watch);
                if let Some(live) = &s.live {
                    live.thread
                        .update(cx, |t, cx| t.post_notice(notice, true, cx));
                }
            }
            WatchStep::Send { prompt, notice } => {
                s.watch = Some(watch);
                self.ensure_live(env_path, id, window, cx);
                if let Some(thread) = self
                    .session_mut(env_path, id)
                    .and_then(|s| s.live.as_ref().map(|l| l.thread.clone()))
                {
                    thread.update(cx, |t, cx| t.post_notice(notice, false, cx));
                }
                self.send_to_session(env_path, id, prompt, window, cx);
            }
        }
        self.save(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_name_the_number() {
        assert_eq!(label("https://github.com/a/b/pull/41"), "#41");
        assert_eq!(label("https://github.com/a/b"), "the pull request");
    }
}
