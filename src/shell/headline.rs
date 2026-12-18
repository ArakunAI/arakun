//! The line under a session's row in the sidebar (`crate::headline`): what a
//! live turn does or asks, read from its thread, and after a turn the line
//! the session keeps.

use std::path::Path;

use super::*;

impl Shell {
    /// After a turn of session `id` ended (`stop_reason`), leaving `turn`
    /// entries in its thread, with `reply` to `asked`: its headline, and a
    /// model to write a better one when the reply is long and the session's
    /// agent has a small model.
    pub(super) fn headline_after_turn(
        &mut self,
        (env_path, id): (&Path, &SharedString),
        (turn, stop_reason): (usize, &str),
        agent: AgentKind,
        (asked, reply): (String, String),
        cx: &mut Context<Self>,
    ) {
        if !crate::headline::on() {
            return;
        }
        let Some(s) = self.session_mut(env_path, id) else {
            return;
        };
        // Claude's adapter can end one turn twice, with nothing new between:
        // once is enough.
        if s.headline_turn == Some(turn) {
            return;
        }
        s.headline_turn = Some(turn);
        let (line, better) =
            crate::headline::after_turn(&reply, crate::headline::ended(stop_reason));
        s.headline = line.map(Into::into);
        // A write for an earlier turn would only overwrite this one.
        s.headline_job = None;
        let Some(model) = crate::headline::writer(agent).filter(|_| better) else {
            return;
        };
        let job = crate::pr_writer::StopOnDrop::default();
        let stop = job.flag();
        s.headline_job = Some(job);
        let (env_path, id) = (env_path.to_path_buf(), id.clone());
        cx.spawn(async move |this, cx| {
            let flag = stop.clone();
            let written = cx
                .background_spawn(crate::guard::task(async move {
                    crate::headline::write(agent, model, &asked, &reply, &flag)
                }))
                .await;
            let line = match written {
                Ok(line) => line,
                // The reply's first line stays: a failed write is not worth a
                // notice for a line under a row.
                Err(e) => {
                    if !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        eprintln!("arakun: no headline for session {id}: {e:#}");
                    }
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                // Stopped while it answered: a newer turn has its own. Or
                // headlines were turned off meanwhile.
                if stop.load(std::sync::atomic::Ordering::Relaxed) || !crate::headline::on() {
                    return;
                }
                if let Some(s) = this.session_mut(&env_path, &id) {
                    s.headline = Some(line.into());
                    s.headline_job = None;
                    this.save(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The line under `s`'s row: what its live turn does or waits on, else
    /// the headline its last turn left. None with headlines off.
    pub(super) fn row_headline(&self, s: &model::Session, cx: &App) -> Option<SharedString> {
        if !crate::headline::on() {
            return None;
        }
        let thread = s.live.as_ref().map(|l| l.thread.read(cx));
        let line = thread
            .and_then(super::island::live_line)
            .map(SharedString::from)
            .or_else(|| s.headline.clone())
            .or_else(|| {
                thread
                    .and_then(|t| super::island::last_reply(t.entries()))
                    .map(Into::into)
            })
            .filter(|l| !l.is_empty())?;
        Some(match crate::redact::text(&line) {
            std::borrow::Cow::Borrowed(_) => line,
            std::borrow::Cow::Owned(hidden) => hidden.into(),
        })
    }
}
