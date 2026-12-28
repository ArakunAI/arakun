//! The Clean up dialog in the window: opens it, hands it the rows as they
//! come, and cleans up what was picked.

use futures::StreamExt as _;
use gpui::{AppContext as _, Context, Entity, WeakEntity, Window};

use crate::cleanup::report::{Ended, Only, Outcome, Row};
use crate::dialogs::clean_up::{CleanUpDialog, CleanUpEvent, Totals, said};
use crate::island::AlertKind;
use crate::shell::{Modal, Shell};
use crate::t;

impl Shell {
    /// Opens the Clean up dialog. Settings waits under it and is back when it
    /// closes.
    pub(in crate::shell) fn open_clean_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal, Some((Modal::CleanUp(..), _))) || self.modal_busy(cx) {
            return;
        }
        self.menu = None;
        self.env_menu_open = false;
        let settings = self
            .modal
            .take()
            .filter(|(m, _)| matches!(m, Modal::Settings(_)));
        let dialog = cx.new(|cx| CleanUpDialog::new(window, cx));
        let mut rows = self.look_for_cleanup(Only::default(), cx);
        dialog.update(cx, |d, cx| {
            d.look(cx.spawn(async move |this, cx| {
                while let Some(row) = rows.next().await {
                    if this.update(cx, |d, cx| d.add(row, cx)).is_err() {
                        return;
                    }
                }
                let _ = this.update(cx, |d, cx| d.looked(cx));
            }));
        });
        let sub = cx.subscribe_in(
            &dialog,
            window,
            |this, dialog, ev: &CleanUpEvent, window, cx| match ev {
                CleanUpEvent::Start(picked) => {
                    this.clean_up_from(dialog.downgrade(), picked.clone(), window, cx)
                }
                CleanUpEvent::Reveal(folder) => crate::shell::documents::open_external(folder),
                CleanUpEvent::Dismissed => this.close_modal(window, cx),
            },
        );
        self.modal = Some((Modal::CleanUp(dialog, settings.map(Box::new)), sub));
        cx.notify();
    }

    /// Cleans up the `picked` rows and tells the dialog how it goes. It goes
    /// on when the dialog closes, and an alert then says what went.
    fn clean_up_from(
        &mut self,
        dialog: WeakEntity<CleanUpDialog>,
        picked: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut ended = self.clean_up_picked(picked, window, cx);
        cx.spawn(async move |this, cx| {
            let mut outcomes = Vec::new();
            while let Some(outcome) = ended.next().await {
                outcomes.push(outcome.clone());
                let _ = dialog.update(cx, |d, cx| d.went(outcome, cx));
            }
            let _ = this.update(cx, |this, cx| {
                match dialog.upgrade().filter(|d| this.shows_clean_up(d)) {
                    Some(dialog) => dialog.update(cx, |d, cx| d.ended(cx)),
                    None => {
                        let (title, body) = alert(&outcomes);
                        this.notify(AlertKind::Info, &title, &body, None, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn shows_clean_up(&self, dialog: &Entity<CleanUpDialog>) -> bool {
        matches!(&self.modal, Some((Modal::CleanUp(open, _), _)) if open == dialog)
    }

    /// Closes the Clean up dialog over the Settings it was opened from.
    /// Returns false when Settings is not under it.
    pub(in crate::shell) fn back_to_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((Modal::CleanUp(_, under), _)) = &mut self.modal else {
            return false;
        };
        let Some(settings) = under.take() else {
            return false;
        };
        if let Modal::Settings(dialog) = &settings.0 {
            dialog.update(cx, |d, cx| d.focus_clean_up(window, cx));
        }
        self.modal = Some(*settings);
        cx.notify();
        true
    }
}

/// The alert's title and text for a cleanup nobody watched to its end.
fn alert(outcomes: &[Outcome]) -> (String, String) {
    let (title, body) = said(&Totals::of(outcomes));
    let stayed: Vec<(&Row, &String)> = outcomes
        .iter()
        .filter_map(|o| match &o.ended {
            Ended::NotDone { why } => Some((&o.row, why)),
            Ended::Done { .. } => None,
        })
        .collect();
    let stayed = match stayed.as_slice() {
        [] => None,
        [(row, why)] => Some(t!(
            "clean-up-alert-stayed",
            name = row.branch.clone().unwrap_or_else(|| row.name()),
            why = *why
        )),
        many => Some(t!("clean-up-alert-stayed-many", count = many.len())),
    };
    let body = match stayed {
        // All of it stayed: why says more than that nothing went.
        Some(stayed) if outcomes.len() == 1 => stayed.to_string(),
        Some(stayed) => format!("{body} {stayed}"),
        None => body.to_string(),
    };
    (title.to_string(), body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::report::{Group, Kind};

    fn outcome(name: &str, ended: Ended) -> Outcome {
        Outcome {
            row: Row {
                group: Group::Remove,
                kind: Kind::Environment,
                project: "arakun".into(),
                repo: "/code/arakun".into(),
                path: format!("/envs/{name}").into(),
                branch: Some(format!("feat/{name}")),
                size: 2_000_000_000,
                build_output: 0,
                unused_days: Some(5),
                reason: String::new(),
                picked: true,
            },
            ended,
        }
    }

    fn done(name: &str) -> Outcome {
        outcome(
            name,
            Ended::Done {
                freed: 2_000_000_000,
                branch_deleted: true,
            },
        )
    }

    fn stayed(name: &str) -> Outcome {
        outcome(
            name,
            Ended::NotDone {
                why: "A file changed.".into(),
            },
        )
    }

    #[test]
    fn the_alert_says_what_went_and_what_stayed() {
        let said = |all: &[Outcome]| {
            let (title, body) = alert(all);
            format!("{title} | {body}")
        };
        assert_eq!(
            said(&[done("a"), done("b")]),
            "Removed 2 environments | 4.0 GB freed. 2 branches deleted."
        );
        assert_eq!(
            said(&[done("a"), stayed("b")]),
            "Removed 1 environment | 2.0 GB freed. 1 branch deleted. feat/b stayed: A file changed."
        );
        assert_eq!(
            said(&[done("a"), stayed("b"), stayed("c")]),
            "Removed 1 environment | 2.0 GB freed. 1 branch deleted. 2 stayed as they were."
        );
        assert_eq!(
            said(&[stayed("b")]),
            "Nothing was removed | feat/b stayed: A file changed."
        );
    }
}
