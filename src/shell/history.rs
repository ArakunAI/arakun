//! The history of the environment on screen, a section of the Changes tab
//! under the files: one row per turn, commit, edit, restore and undo, newest
//! first. A row opens what it changed as a diff and offers to take it back.

use super::*;
use std::path::PathBuf;

use crate::git_call::{HistoryPage, PutBack};
use crate::t;
use crate::ui::Type;
use crate::vcs::history::{Entry, Kind};
use crate::vcs::restore::Refused;

/// The rows asked for at first, and with each "Show older".
const PAGE: usize = 30;

/// What the section shows of one environment.
pub struct Shown {
    pub env: PathBuf,
    pub page: HistoryPage,
    /// The entry whose row is open.
    pub open: Option<u64>,
    pub note: Option<Note>,
    /// How many entries were asked for.
    pub limit: usize,
    /// An undo or a restore is running.
    pub busy: bool,
    /// Counts the notes, so a new one eases in again.
    pub notes: usize,
}

/// How the last undo or restore ended, shown above the rows.
pub struct Note {
    pub title: SharedString,
    pub text: SharedString,
    pub failed: bool,
    /// The entry it made: undoing that takes it back.
    pub entry: Option<u64>,
}

fn short(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Turn => "bot",
        Kind::Git => "git-commit",
        Kind::Edit => "pencil-edit01",
        Kind::Restore | Kind::Undo => "undo",
        Kind::Sync | Kind::Land => "git-merge",
        Kind::Named => "clock01",
    }
}

/// What an entry was, in one line.
fn title(e: &Entry) -> String {
    let files = t!("git-files", count = e.files).to_string();
    let branch = |b: &Option<String>| b.clone().unwrap_or_else(|| t!("history-detached").into());
    let mut parts = match e.kind {
        Kind::Turn => match e.who.turn {
            Some(turn) => vec![t!("history-row-turn", turn = turn).to_string(), files],
            None => vec![t!("history-row-agent").to_string(), files],
        },
        Kind::Edit => vec![t!("history-row-edit", count = e.files).to_string()],
        Kind::Git if e.after.branch != e.before.branch => vec![
            t!(
                "history-row-branch",
                from = branch(&e.before.branch),
                to = branch(&e.after.branch)
            )
            .to_string(),
        ],
        Kind::Git if e.commits.is_empty() => {
            let commit = e.after.head.as_deref().map(short).unwrap_or_default();
            vec![t!("history-row-moved", commit = commit).to_string()]
        }
        Kind::Git => vec![t!("history-commits", count = e.commits.len()).to_string()],
        Kind::Restore => vec![t!("history-row-restore").to_string(), files],
        Kind::Undo => match e.undoes {
            Some(n) => vec![t!("history-row-undo", entry = n).to_string(), files],
            None => vec![t!("history-row-undo-plain").to_string(), files],
        },
        Kind::Sync => vec![t!("history-row-sync").to_string(), files],
        Kind::Land => vec![t!("history-row-land").to_string(), files],
        Kind::Named => vec![e.name.clone().unwrap_or_default(), files],
    };
    if e.kind == Kind::Turn && !e.commits.is_empty() {
        parts.push(t!("history-commits", count = e.commits.len()).to_string());
    }
    parts.join(" · ")
}

/// Why nothing was done, for a person.
pub(super) fn refused_text(refused: Refused) -> String {
    match refused {
        Refused::TurnOpen => t!("history-refused-turn").into(),
        Refused::BranchMoved(Some(n)) => t!("history-refused-branch", entry = n).into(),
        Refused::BranchMoved(None) => t!("history-refused-branch-moved").into(),
        Refused::NoCheckpoint => t!("history-refused-checkpoint").into(),
        Refused::NoEntry(_) => t!("history-refused-entry").into(),
        Refused::NoRepository => t!("history-refused-git").into(),
        Refused::Failed(why) => why,
    }
}

/// How an undo or restore ended, in words.
fn note_of(undo: bool, result: Result<PutBack, String>) -> Note {
    let failed = |text: String| Note {
        title: if undo {
            t!("history-failed-undo")
        } else {
            t!("history-failed-restore")
        },
        text: text.into(),
        failed: true,
        entry: None,
    };
    let back = match result {
        Ok(back) => back,
        Err(e) => return failed(e),
    };
    if let Some(refused) = back.refused {
        return failed(refused_text(refused));
    }
    let mut text = vec![t!("history-done-files", count = back.files).to_string()];
    if let Some(head) = &back.head {
        text.push(t!("history-done-branch", commit = short(head)).to_string());
    }
    if back.skipped > 0 {
        text.push(t!("history-done-skipped", count = back.skipped).to_string());
    }
    if back.pushed {
        text.push(t!("history-done-pushed").to_string());
    }
    Note {
        title: if undo {
            t!("history-done-undo")
        } else {
            t!("history-done-restore")
        },
        text: text.join(" ").into(),
        failed: false,
        entry: back.entry,
    }
}

impl Shell {
    /// The history of the environment on screen, when it was read.
    fn history_shown(&self) -> Option<&Shown> {
        let path = &self.env().path;
        self.panel.history.as_ref().filter(|s| s.env == *path)
    }

    /// Reads the history of the environment on screen again, while the
    /// section is open.
    pub(super) fn refresh_history(&mut self, cx: &mut Context<Self>) {
        if self.panel.history_folded || !self.has_projects() {
            return;
        }
        let env = self.env().path.clone();
        if self.project_of_env(&env).is_some_and(|p| p.is_space()) {
            return;
        }
        let limit = self.history_shown().map_or(PAGE, |s| s.limit);
        let at = self.git_at(&env);
        cx.spawn(async move |this, cx| {
            let page = cx
                .background_spawn(crate::guard::task(async move { at.history(limit) }))
                .await;
            let _ = this.update(cx, |this, cx| {
                let Ok(page) = page else {
                    return;
                };
                match this.panel.history.as_mut().filter(|s| s.env == env) {
                    Some(shown) => shown.page = page,
                    None => {
                        this.panel.history = Some(Shown {
                            env,
                            page,
                            open: None,
                            note: None,
                            limit,
                            busy: false,
                            notes: 0,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the row of entry `n` and shows what it changed in a tab.
    fn open_history_entry(&mut self, n: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(shown) = self.panel.history.as_mut() {
            shown.open = Some(n);
        }
        let here = self.env().path.clone();
        let is_entry = |t: &crate::model::Tab| matches!(t.kind, TabKind::EntryDiff { .. });
        let had = self
            .strip
            .find_in(
                &here,
                |t| matches!(t.kind, TabKind::EntryDiff { n: m } if m == n),
            )
            .is_some();
        let old_preview = self
            .strip
            .active()
            .filter(|t| t.preview && t.is_in(&here) && is_entry(t))
            .map(|t| t.id);
        self.open_doc_tab(TabKind::EntryDiff { n }, window, cx);
        let Some(new) = self.strip.active().map(|t| t.id) else {
            return;
        };
        // Walking the rows reuses one tab, as the files above do.
        if !had && let Some(tab) = self.strip.tabs.iter_mut().find(|t| t.id == new) {
            tab.preview = true;
        }
        if let Some(old) = old_preview.filter(|&old| old != new) {
            self.strip.remove_where(|t| t.id == old);
        }
        cx.notify();
    }

    /// Takes entry `n` of the environment at `env` back (`undo`), or puts its
    /// files back as they were after it. The answer shows as a note in the
    /// section.
    pub(super) fn history_put_back(
        &mut self,
        env: &std::path::Path,
        n: u64,
        undo: bool,
        cx: &mut Context<Self>,
    ) {
        if self.history_shown().is_some_and(|s| s.busy) {
            return;
        }
        if let Some(shown) = self.panel.history.as_mut().filter(|s| s.env == *env) {
            shown.busy = true;
        }
        let env = env.to_path_buf();
        let at = self.git_at(&env);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    match undo {
                        true => at.undo(n),
                        false => at.restore(n),
                    }
                    .map_err(|e| e.to_string())
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(shown) = this.panel.history.as_mut().filter(|s| s.env == env) {
                    shown.busy = false;
                    shown.note = Some(note_of(undo, result));
                    shown.notes += 1;
                    shown.open = None;
                }
                // The files changed under the tabs and the list above.
                this.refresh_status(&env, cx);
                this.refresh_history(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Up and Down walk the rows, Enter keeps the diff open, U takes the open
    /// row back and R puts the files back as they were after it.
    fn on_history_key(
        &mut self,
        ev: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &ev.keystroke;
        if k.modifiers.modified() || !self.panel.history_focus.is_focused(window) {
            return;
        }
        let Some(shown) = self.history_shown() else {
            return;
        };
        let rows: Vec<u64> = shown.page.entries.iter().map(|e| e.n).collect();
        let current = shown.open.and_then(|n| rows.iter().position(|r| *r == n));
        let waits = shown.page.turns_open > 0 || shown.busy;
        if let ("u" | "r", Some(at), false) = (k.key.as_str(), current, waits) {
            cx.stop_propagation();
            let act = match k.key.as_str() {
                "u" => Act::HistoryUndo(rows[at] as u32),
                _ => Act::HistoryRestore(rows[at] as u32),
            };
            let _ = self.run_action(act, Caller::Person, None, window, cx);
            return;
        }
        let Some(to) = git_actions::step(rows.len(), current, &k.key) else {
            return;
        };
        cx.stop_propagation();
        self.open_history_entry(rows[to], window, cx);
        if k.key == "enter" {
            self.pin_preview(cx);
        }
    }

    /// The History section. Nothing in a space, which has no git.
    pub(super) fn render_history(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self
            .project_of_env(&self.env().path)
            .is_some_and(|p| p.is_space())
        {
            return None;
        }
        let open = !self.panel.history_folded;
        let shown = self.history_shown();
        let title = t!("history-title");
        let count = shown
            .filter(|s| !s.page.entries.is_empty())
            .map(|s| s.page.entries.len().to_string())
            .unwrap_or_default();
        let header = div()
            .id("history-fold")
            .map(|d| ui::labelled(d, gpui::Role::Button, title.clone()))
            .aria_expanded(open)
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(6.))
            .h(px(30.))
            .mx(crate::ui::sp(6.))
            .px(crate::ui::sp(8.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle())
            .cursor_pointer()
            .child(
                icon(
                    if open {
                        "arrow-down01"
                    } else {
                        "arrow-right01"
                    },
                    12.,
                )
                .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .child(title),
            )
            .child(div().flex_1().min_w_0().truncate().child(count))
            // action: none, it folds a section of this panel.
            .on_click(cx.listener(|this, _, window, cx| {
                this.panel.history_folded = !this.panel.history_folded;
                if !this.panel.history_folded {
                    this.refresh_history(cx);
                    this.panel.history_focus.focus(window, cx);
                }
                cx.notify();
            }));
        let body = open.then(|| self.history_body(shown, cx));
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .border_t_1()
                .border_color(theme::border_subtle())
                .child(header)
                .children(body)
                .into_any_element(),
        )
    }

    fn history_body(&self, shown: Option<&Shown>, cx: &mut Context<Self>) -> AnyElement {
        let caption = |text: SharedString| {
            div()
                .mx(crate::ui::sp(6.))
                .px(crate::ui::sp(8.))
                .pb(crate::ui::sp(8.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(text)
                .into_any_element()
        };
        let Some(shown) = shown else {
            // Read in a moment: the heading alone is the placeholder.
            return div().into_any_element();
        };
        let env = shown.env.clone();
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(note) = &shown.note {
            children.push(Self::history_note(note, shown.notes, &env, cx));
        }
        if shown.page.off {
            children.push(caption(t!("history-off")));
        }
        if shown.page.entries.is_empty() {
            if !shown.page.off {
                children.push(caption(t!("history-empty")));
            }
        } else if shown.page.turns_open > 0 {
            children.push(caption(t!("history-waits")));
        }
        let waits = shown.page.turns_open > 0 || shown.busy;
        let now = crate::model::unix_now();
        for e in &shown.page.entries {
            let is_open = shown.open == Some(e.n);
            children.push(self.history_row(e, is_open, now, cx));
            if is_open {
                children.push(Self::history_actions(e.n, &env, !waits, cx));
            }
        }
        if shown.page.entries.len() >= shown.limit {
            children.push(
                div()
                    .id("history-older")
                    .map(|d| ui::labelled(d, gpui::Role::Button, t!("history-older")))
                    .mx(crate::ui::sp(6.))
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(4.))
                    .rounded(crate::ui::rad(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fill_hover()))
                    .child(t!("history-older"))
                    // action: none, it shows more rows of this list.
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(shown) = this.panel.history.as_mut() {
                            shown.limit += PAGE;
                        }
                        this.refresh_history(cx);
                    }))
                    .into_any_element(),
            );
        }
        div()
            .id("history")
            .track_focus(&self.panel.history_focus)
            .on_key_down(cx.listener(Self::on_history_key))
            .flex()
            .flex_col()
            // About six rows: the files stay in view.
            .max_h(px(280.))
            .pb(crate::ui::sp(6.))
            .overflow_y_scroll()
            .children(children)
            .into_any_element()
    }

    fn history_row(&self, e: &Entry, open: bool, now: u64, cx: &mut Context<Self>) -> AnyElement {
        let n = e.n;
        let title = title(e);
        let mut about: Vec<String> = Vec::new();
        match (&e.who.agent, e.kind) {
            (Some(agent), _) => {
                about.push(crate::agent::AgentKind::from_id(agent).label().to_string());
            }
            (None, Kind::Git | Kind::Edit) => about.push(t!("history-between-turns").into()),
            _ => {}
        }
        // The session's title says what the turn was for.
        let session = e.who.session.as_ref().and_then(|id| {
            let env = self.env();
            env.sessions.iter().find(|s| s.id.as_ref() == id.as_str())
        });
        if let Some(session) = session.filter(|s| !s.title.is_empty()) {
            about.push(session.title.to_string());
        }
        if e.shared {
            about.push(t!("history-shared").into());
        }
        about.push(crate::servers_view::ago(e.at, now));
        let about = crate::redact::text(&about.join(" · ")).into_owned();
        div()
            .id(("history-row", n as usize))
            .map(|d| ui::labelled(d, gpui::Role::Button, format!("{title}, {about}")))
            .aria_expanded(open)
            .flex()
            .flex_none()
            .items_start()
            .gap(crate::ui::sp(8.))
            .mx(crate::ui::sp(6.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(4.))
            .rounded(crate::ui::rad(4.))
            .cursor_pointer()
            .when(open, |d| d.bg(theme::fill_hover()))
            .hover(|s| s.bg(theme::fill_hover()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(18.))
                    .child(icon(icon_of(e.kind), 13.).text_color(theme::text_subtle())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(ui::text(Type::Body, theme::text(), title).truncate())
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(about),
                    ),
            )
            // action: none, it opens a row of this list and its diff.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.panel.history_focus.focus(window, cx);
                this.open_history_entry(n, window, cx);
            }))
            .into_any_element()
    }

    /// Undo and "Restore files to here", under the open row.
    fn history_actions(
        n: u64,
        env: &std::path::Path,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = |id: &'static str, label: SharedString, kind, undo: bool| {
            let env = env.to_path_buf();
            ui::button(id, label, kind, enabled).on_click(cx.listener(
                move |this, _, window, cx| {
                    let act = match undo {
                        true => Act::HistoryUndo(n as u32),
                        false => Act::HistoryRestore(n as u32),
                    };
                    let _ = this.run_action(act, Caller::Person, Some(env.clone()), window, cx);
                },
            ))
        };
        let row = div()
            .flex()
            .flex_none()
            .gap(crate::ui::sp(6.))
            .ml(crate::ui::sp(32.))
            .mr(crate::ui::sp(6.))
            .pb(crate::ui::sp(6.))
            .child(button(
                "history-undo",
                t!("history-undo"),
                ui::ButtonKind::Outline,
                true,
            ))
            .child(button(
                "history-restore",
                t!("history-restore"),
                ui::ButtonKind::Ghost,
                false,
            ));
        ui::motion::enter(
            row,
            ("history-actions", n as usize),
            ui::motion::From::Above,
            4.,
            ui::motion::FAST,
        )
        .into_any_element()
    }

    fn history_note(
        note: &Note,
        id: usize,
        env: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = note.entry;
        let env = env.to_path_buf();
        let color = if note.failed {
            theme::error().into()
        } else {
            theme::text()
        };
        let buttons = div()
            .flex()
            .gap(crate::ui::sp(6.))
            .pt(crate::ui::sp(6.))
            .children(entry.map(|n| {
                ui::button(
                    "history-note-undo",
                    t!("history-undo-this"),
                    ui::ButtonKind::Outline,
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let act = Act::HistoryUndo(n as u32);
                    let _ = this.run_action(act, Caller::Person, Some(env.clone()), window, cx);
                }))
            }))
            .child(
                ui::button(
                    "history-note-close",
                    t!("history-note-close"),
                    ui::ButtonKind::Ghost,
                    true,
                )
                // action: none, it closes a note of this panel.
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some(shown) = this.panel.history.as_mut() {
                        shown.note = None;
                    }
                    this.panel.history_focus.focus(window, cx);
                    cx.notify();
                })),
            );
        let card = div()
            .flex()
            .flex_col()
            .flex_none()
            .mx(crate::ui::sp(12.))
            .mb(crate::ui::sp(8.))
            .p(crate::ui::sp(8.))
            .rounded(crate::ui::rad(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::raised())
            .child(ui::text(Type::Body, color, note.title.clone()))
            .child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(note.text.clone()),
            )
            .child(buttons);
        ui::motion::rise(card, ("history-note", id), 6., ui::motion::FAST).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::history::{State, Who};

    fn entry(kind: Kind) -> Entry {
        Entry {
            n: 7,
            at: 0,
            kind,
            who: Who::default(),
            before: State::default(),
            after: State::default(),
            commits: Vec::new(),
            files: 3,
            shared: false,
            name: None,
            undoes: None,
        }
    }

    #[test]
    fn a_row_says_what_the_entry_was() {
        let mut turn = entry(Kind::Turn);
        turn.who.turn = Some(4);
        turn.commits = vec!["a".into()];
        assert_eq!(title(&turn), "Turn 4 · 3 files · 1 commit");
        assert_eq!(title(&entry(Kind::Edit)), "You edited 3 files");
        let mut moved = entry(Kind::Git);
        moved.after.head = Some("4e1a9c02aaaa".into());
        assert_eq!(title(&moved), "The branch moved to 4e1a9c02");
        moved.after.branch = Some("fix".into());
        moved.before.branch = Some("main".into());
        assert_eq!(title(&moved), "Switched from main to fix");
        let mut undo = entry(Kind::Undo);
        undo.undoes = Some(5);
        assert_eq!(title(&undo), "Undo of entry 5 · 3 files");
    }

    #[test]
    fn a_note_says_how_an_undo_ended() {
        let done = note_of(
            true,
            Ok(PutBack {
                entry: Some(9),
                files: 3,
                head: Some("9c41d7e0ffff".into()),
                pushed: true,
                ..PutBack::default()
            }),
        );
        assert!(!done.failed);
        assert_eq!(done.entry, Some(9));
        assert_eq!(
            done.text.as_ref(),
            "3 files put back. The branch is back at 9c41d7e0. A remote still has the commits."
        );
        let refused = note_of(
            true,
            Ok(PutBack {
                refused: Some(Refused::BranchMoved(Some(12))),
                ..PutBack::default()
            }),
        );
        assert!(refused.failed && refused.entry.is_none());
        assert!(refused.text.contains("12"), "{}", refused.text);
        assert!(note_of(false, Err("not connected".into())).failed);
    }
}
