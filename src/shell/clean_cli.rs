//! `arakun clean` in the window: looks, acts on what is picked with `--yes`,
//! and answers with both.

use futures::StreamExt as _;
use futures::channel::oneshot;
use gpui::{Context, Window};

use super::Shell;
use crate::cleanup::cli::{Answer, Asked};
use crate::cleanup::report::{Only, Report};
use crate::control::{Reply, Request};

impl Shell {
    pub(super) fn clean_command(
        &mut self,
        req: Request,
        done: oneshot::Sender<Reply>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(asked) = Asked::from_args(&req.args) else {
            let _ = done.send(Reply::err(
                // l10n: CLI reply to `arakun clean`, printed in a terminal.
                "usage: arakun clean [--yes] [<path or branch>…]",
            ));
            return;
        };
        let only = Only::new(asked.only.clone(), req.cwd);
        let mut looked = self.look_for_cleanup(only.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let mut report = Report::default();
            while let Some(row) = looked.next().await {
                report.rows.push(row);
            }
            // A name nobody has can be a typo in one that should have stayed.
            let missing = only.missing(&report.rows);
            if !missing.is_empty() {
                // l10n: CLI reply to `arakun clean`, printed in a terminal.
                let why = format!("no environment is called {}", missing.join(", "));
                let _ = done.send(Reply::err(why));
                return;
            }
            report.sort();
            if !only.all() {
                report.pick_all();
            }
            if asked.keep_build_output {
                report.keep_build_output();
            }
            let mut results = None;
            if asked.yes {
                let picked = report.picked().cloned().collect();
                let Ok(ended) = this.update_in(cx, |this, window, cx| {
                    this.clean_up_picked(picked, window, cx)
                }) else {
                    // l10n: CLI reply to `arakun <command>`, printed in a terminal.
                    let _ = done.send(Reply::err("the window is gone"));
                    return;
                };
                results = Some(ended.collect().await);
            }
            let reply = match serde_json::to_value(Answer::new(report, results)) {
                Ok(answer) => Reply {
                    data: Some(Box::new(answer)),
                    ..Reply::ok("")
                },
                Err(e) => Reply::err(e.to_string()),
            };
            let _ = done.send(reply);
        })
        .detach();
    }
}
