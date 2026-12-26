//! The conflict forecast in the window: a mark on an environment's row in
//! the sidebar, and a section of the Changes tab that lists what the
//! environment on screen would conflict with and offers to sync it onto its
//! base or land another environment's branch in it.

use super::*;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::git_call::{Conflicts, Landing};
use crate::t;
use crate::ui::Type;

/// The least time between two forecasts of one environment.
const EVERY: Duration = Duration::from_secs(30);

/// The forecast of one environment, as read last.
#[derive(Default)]
pub struct Seen {
    pub found: Conflicts,
    at: Option<Instant>,
    reading: bool,
    /// Asked again too soon: it is read once more when [`EVERY`] has passed.
    again: bool,
}

/// How the last sync or landing ended, shown in the section.
pub struct Note {
    pub env: PathBuf,
    pub title: SharedString,
    pub text: SharedString,
    pub failed: bool,
    /// The history entry it made: undoing that takes it back.
    pub entry: Option<u64>,
    /// The sync would conflict: offer to start it all the same.
    pub start: bool,
    /// A landing went through and the project has a check to run.
    pub check: Option<String>,
}

/// The files that would conflict, each counted once.
pub(super) fn files(found: &Conflicts) -> usize {
    let mut all: Vec<&String> = found.with.iter().flat_map(|f| &f.files).collect();
    all.sort();
    all.dedup();
    all.len()
}

fn names(list: &[String]) -> String {
    list.join(", ")
}

/// What a sync's answer says to a person. With the prompt for a session when
/// it left a conflict in the files.
fn sync_note(env: &Path, result: Result<Landing, String>) -> (Note, Option<String>) {
    let mut note = Note {
        env: env.to_path_buf(),
        title: t!("conflicts-note-failed-sync"),
        text: SharedString::default(),
        failed: true,
        entry: None,
        start: false,
        check: None,
    };
    let landing = match result {
        Ok(landing) => landing,
        Err(e) => {
            note.text = e.into();
            return (note, None);
        }
    };
    if let Some(refused) = landing.refused {
        note.text = history::refused_text(refused).into();
        return (note, None);
    }
    let done = landing.done;
    let base = done.with.first().cloned().unwrap_or_default();
    note.failed = false;
    note.entry = done.entry;
    if done.up_to_date {
        note.title = t!("conflicts-note-up-to-date", base = base);
    } else if done.started {
        note.title = t!("conflicts-note-started");
        note.text = names(&done.conflicts).into();
    } else if let Some(n) = done.kept {
        note.title = t!("conflicts-note-synced", base = base);
        note.text = t!(
            "conflicts-note-kept",
            files = names(&done.conflicts),
            checkpoint = n
        );
    } else if !done.conflicts.is_empty() {
        note.title = t!("conflicts-note-would", base = base);
        note.text = names(&done.conflicts).into();
        note.start = true;
    } else {
        note.title = t!("conflicts-note-synced", base = base);
    }
    (note, done.prompt.filter(|_| done.started))
}

/// The same for a landing.
fn land_note(env: &Path, result: Result<Landing, String>) -> (Note, Option<String>) {
    let mut note = Note {
        env: env.to_path_buf(),
        title: t!("conflicts-note-failed-land"),
        text: SharedString::default(),
        failed: true,
        entry: None,
        start: false,
        check: None,
    };
    let landing = match result {
        Ok(landing) => landing,
        Err(e) => {
            note.text = e.into();
            return (note, None);
        }
    };
    if let Some(refused) = landing.refused {
        note.text = history::refused_text(refused).into();
        return (note, None);
    }
    let done = landing.done;
    note.failed = false;
    note.entry = done.entry;
    let mut text = Vec::new();
    if done.started {
        let name = done.stopped_at.clone().unwrap_or_default();
        note.title = t!("conflicts-note-land-stopped", name = name);
        text.push(names(&done.conflicts));
    } else if done.up_to_date {
        note.title = t!("conflicts-note-nothing");
    } else {
        note.title = t!("conflicts-note-landed", names = names(&done.with));
    }
    if !done.uncommitted.is_empty() {
        text.push(t!("conflicts-uncommitted", names = names(&done.uncommitted)).to_string());
    }
    note.text = text.join("\n").into();
    (note, done.prompt.filter(|_| done.started))
}

impl Shell {
    /// Reads the forecast of the environment at `env` to the side, at most
    /// once in [`EVERY`]; a call that comes sooner is answered when the time
    /// is up.
    pub(super) fn forecast_env(&mut self, env: &Path, cx: &mut Context<Self>) {
        if self.project_of_env(env).is_none_or(|p| p.is_space()) {
            return;
        }
        let seen = self.panel.conflicts.entry(env.to_path_buf()).or_default();
        if seen.reading {
            seen.again = true;
            return;
        }
        let env = env.to_path_buf();
        if let Some(wait) = seen
            .at
            .and_then(|at| EVERY.checked_sub(at.elapsed()))
            .filter(|wait| !wait.is_zero())
        {
            if !seen.again {
                seen.again = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(seen) = this.panel.conflicts.get_mut(&env) {
                            seen.again = false;
                        }
                        this.forecast_env(&env, cx);
                    });
                })
                .detach();
            }
            return;
        }
        seen.reading = true;
        seen.at = Some(Instant::now());
        let at = self.git_at(&env);
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task(async move { at.conflicts() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(seen) = this.panel.conflicts.get_mut(&env) else {
                    return;
                };
                seen.reading = false;
                // A server too old to answer keeps what was known: nothing.
                if let Ok(found) = found
                    && seen.found != found
                {
                    seen.found = found;
                    cx.notify();
                }
                if std::mem::take(&mut seen.again) {
                    this.forecast_env(&env, cx);
                }
            });
        })
        .detach();
    }

    /// The forecast again now, whatever the time since the last: after a
    /// sync or a landing the old one is wrong.
    fn forecast_now(&mut self, env: &Path, cx: &mut Context<Self>) {
        if let Some(seen) = self.panel.conflicts.get_mut(env) {
            seen.at = None;
        }
        self.forecast_env(env, cx);
    }

    /// The mark on an environment's row: how many files would conflict, or
    /// that its base moved on. Nothing when neither.
    pub(super) fn render_conflict_mark(
        &self,
        pi: usize,
        ei: usize,
        env: &Environment,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let found = &self.panel.conflicts.get(&env.path)?.found;
        let count = files(found);
        let (label, name, color) = if count > 0 {
            (
                t!("sidebar-conflicts", count = count),
                t!(
                    "sidebar-conflicts-name",
                    name = env.name.as_ref(),
                    count = count
                ),
                theme::warn().into(),
            )
        } else if found.behind > 0 {
            let name = t!(
                "sidebar-behind-name",
                name = env.name.as_ref(),
                count = found.behind
            );
            (t!("sidebar-behind"), name, theme::text_faint())
        } else {
            return None;
        };
        let color: Hsla = color;
        Some(
            div()
                .id(("env-conflicts", pi * 1000 + ei))
                .map(|d| ui::labelled(d, gpui::Role::Button, name.clone()))
                .flex_none()
                .px(crate::ui::sp(4.))
                .rounded(crate::ui::rad(4.))
                .ty(Type::Caption)
                .text_color(color)
                .hover(|s| s.bg(theme::fill_selected()))
                .tooltip(ui::tip_text(name))
                .child(label)
                // action: none, it shows a section of the Changes tab.
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.select_env(pi, ei, window, cx);
                    this.panel.conflicts_folded = false;
                    this.show_changes(cx);
                }))
                .into_any_element(),
        )
    }

    /// The session of `env` a conflict goes to: the one in front when it is
    /// there, or the one used last.
    fn session_for(&self, env: &Path) -> Option<SharedString> {
        let found = self.find_env(env)?;
        let front = self
            .active_session_id()
            .filter(|id| found.session_index(id).is_some());
        front.or_else(|| {
            let last = found.sessions.iter().max_by_key(|s| s.updated)?;
            Some(last.id.clone())
        })
    }

    fn landing_done(
        &mut self,
        env: &Path,
        (mut note, prompt): (Note, Option<String>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel.landing_busy = false;
        if let Some(prompt) = prompt {
            let asked = self
                .session_for(env)
                .is_some_and(|id| self.send_to_session(env, &id, prompt, window, cx));
            let more = match asked {
                true => t!("conflicts-note-asked"),
                false => t!("conflicts-note-resolve"),
            };
            note.text = format!("{}\n{more}", note.text).into();
        }
        self.panel.landing = Some(note);
        self.panel.landings += 1;
        // The files and the branch changed under the tabs and the lists.
        self.refresh_status(env, cx);
        self.refresh_history(cx);
        self.forecast_now(env, cx);
        cx.notify();
    }

    /// `sync-base`: brings the branch of the environment at `env` onto its
    /// base. With `start`, a sync that conflicts is left in the files and a
    /// session of the environment is asked to resolve it.
    pub(super) fn sync_base(
        &mut self,
        env: &Path,
        start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.panel.landing_busy, true) {
            return;
        }
        let env = env.to_path_buf();
        let at = self.git_at(&env);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    at.sync(None, false, start).map_err(|e| e.to_string())
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.landing_done(&env, sync_note(&env, result), window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// `land-branch`: merges the branch of the environment (or the branch)
    /// `name` into the branch of the environment at `env`.
    pub(super) fn land_branch(
        &mut self,
        env: &Path,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.panel.landing_busy, true) {
            return;
        }
        let env = env.to_path_buf();
        let at = self.git_at(&env);
        let check = self.project_of_env(&env).and_then(|p| p.check.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    at.land(vec![name]).map_err(|e| e.to_string())
                }))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let (mut note, prompt) = land_note(&env, result);
                // A landing that went through: the check says whether it holds.
                if note.entry.is_some() && prompt.is_none() {
                    note.check = check;
                }
                this.landing_done(&env, (note, prompt), window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The Conflicts section of the Changes tab. Nothing until a forecast
    /// has something to say, and nothing in a space, which has no git.
    pub(super) fn render_conflicts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let env = self.env().path.clone();
        let found = self.panel.conflicts.get(&env).map(|seen| &seen.found);
        let note = self.panel.landing.as_ref().filter(|n| n.env == env);
        let known = found.is_some_and(|f| f.off.is_some() || !f.with.is_empty());
        if !known && note.is_none() {
            return None;
        }
        let open = !self.panel.conflicts_folded;
        let title = t!("conflicts-title");
        let count = found.map(files).unwrap_or(0);
        let summary: SharedString = match found {
            Some(_) if count > 0 => t!("conflicts-files", count = count),
            Some(f) if f.behind > 0 => t!("conflicts-behind", count = f.behind),
            _ => SharedString::default(),
        };
        let header = div()
            .id("conflicts-fold")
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
            .text_color(if count > 0 {
                theme::warn().into()
            } else {
                theme::text_subtle()
            })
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
            .child(div().flex_1().min_w_0().truncate().child(summary))
            // action: none, it folds a section of this panel.
            .on_click(cx.listener(|this, _, _, cx| {
                this.panel.conflicts_folded = !this.panel.conflicts_folded;
                cx.notify();
            }));
        let body = open.then(|| self.conflicts_body(&env, found, note, cx));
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

    fn conflicts_body(
        &self,
        env: &Path,
        found: Option<&Conflicts>,
        note: Option<&Note>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let busy = self.panel.landing_busy;
        let leads = self.leads_here();
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(note) = note {
            children.push(self.conflicts_note(note, cx));
        }
        if let Some(off) = found.and_then(|f| f.off.clone()) {
            children.push(caption(off.into()));
        }
        for (i, with) in found.iter().flat_map(|f| &f.with).enumerate() {
            let behind = found.map_or(0, |f| f.behind);
            let mut said = match with.files.len() {
                0 => vec![t!("conflicts-none").to_string()],
                _ => vec![with.files.join(" · ")],
            };
            if with.base && behind > 0 {
                said.push(t!("conflicts-behind", count = behind).to_string());
            }
            let said: SharedString = said.join(" · ").into();
            let button = if with.base && behind > 0 {
                let env = env.to_path_buf();
                let tip = t!("conflicts-sync-tip", base = with.with.as_str());
                Some(
                    ui::button(
                        "conflicts-sync",
                        t!("conflicts-sync"),
                        ui::ButtonKind::Outline,
                        !busy,
                    )
                    .tooltip(ui::tip_text(tip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let env = Some(env.clone());
                        let _ = this.run_action(Act::SyncBase, Caller::Person, env, window, cx);
                    })),
                )
            } else if let Some(branch) = with.branch.clone().filter(|_| !with.base && leads) {
                // A captain collects its workers; a conflict is resolved here.
                let env = env.to_path_buf();
                let tip = t!("conflicts-land-tip", branch = branch.as_str());
                Some(
                    ui::button(
                        ("conflicts-land", i),
                        t!("conflicts-land"),
                        ui::ButtonKind::Outline,
                        !busy,
                    )
                    .tooltip(ui::tip_text(tip))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let act = Act::LandBranch(branch.clone());
                        let env = Some(env.clone());
                        let _ = this.run_action(act, Caller::Person, env, window, cx);
                    })),
                )
            } else {
                None
            };
            let color = if with.files.is_empty() {
                theme::text_subtle()
            } else {
                theme::warn().into()
            };
            children.push(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .mx(crate::ui::sp(6.))
                    .px(crate::ui::sp(8.))
                    .pb(crate::ui::sp(8.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(ui::text(
                                Type::Body,
                                theme::text(),
                                t!("conflicts-with", name = with.with.as_str()),
                            ))
                            .child(div().ty(Type::Caption).text_color(color).child(said)),
                    )
                    .children(button)
                    .into_any_element(),
            );
        }
        if found.is_some_and(|f| !f.with.is_empty()) {
            children.push(caption(t!("conflicts-hint")));
        }
        div()
            .flex()
            .flex_col()
            .children(children)
            .into_any_element()
    }

    fn conflicts_note(&self, note: &Note, cx: &mut Context<Self>) -> AnyElement {
        let color = if note.failed {
            theme::error().into()
        } else {
            theme::text()
        };
        let env = note.env.clone();
        let undo = note.entry.map(|n| {
            let env = env.clone();
            ui::button(
                "conflicts-note-undo",
                t!("history-undo-this"),
                ui::ButtonKind::Outline,
                true,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let act = Act::HistoryUndo(n as u32);
                this.panel.landing = None;
                this.panel.history_folded = false;
                let _ = this.run_action(act, Caller::Person, Some(env.clone()), window, cx);
            }))
        });
        let start = note.start.then(|| {
            let env = env.clone();
            ui::button(
                "conflicts-note-start",
                t!("conflicts-start"),
                ui::ButtonKind::Outline,
                true,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let env = Some(env.clone());
                let _ = this.run_action(Act::SyncBaseStart, Caller::Person, env, window, cx);
            }))
        });
        let check = note.check.clone().map(|command| {
            let env = env.clone();
            ui::button(
                "conflicts-note-check",
                t!("conflicts-run-check"),
                ui::ButtonKind::Outline,
                true,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let act = Act::RunInTerminal(command.clone());
                let _ = this.run_action(act, Caller::Person, Some(env.clone()), window, cx);
            }))
        });
        let close = ui::button(
            "conflicts-note-close",
            t!("history-note-close"),
            ui::ButtonKind::Ghost,
            true,
        )
        // action: none, it closes a note of this panel.
        .on_click(cx.listener(|this, _, _, cx| {
            this.panel.landing = None;
            cx.notify();
        }));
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
            .when(!note.text.is_empty(), |d| {
                d.child(
                    div()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(note.text.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(crate::ui::sp(6.))
                    .pt(crate::ui::sp(6.))
                    .children(start)
                    .children(check)
                    .children(undo)
                    .child(close),
            );
        let id = ("conflicts-note", self.panel.landings);
        ui::motion::rise(card, id, 6., ui::motion::FAST).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::forecast::Forecast;
    use crate::vcs::land::Outcome;
    use crate::vcs::restore::Refused;

    fn with(name: &str, files: &[&str]) -> Forecast {
        Forecast {
            with: name.into(),
            base: false,
            branch: None,
            files: files.iter().map(|f| f.to_string()).collect(),
        }
    }

    fn landing(done: Outcome) -> Result<Landing, String> {
        Ok(Landing {
            refused: None,
            done,
        })
    }

    #[test]
    fn a_file_two_environments_conflict_in_counts_once() {
        let found = Conflicts {
            with: vec![
                with("a", &["x.rs", "y.rs"]),
                with("b", &["x.rs"]),
                with("c", &[]),
            ],
            ..Conflicts::default()
        };
        assert_eq!(files(&found), 2);
        assert_eq!(files(&Conflicts::default()), 0);
    }

    #[test]
    fn a_sync_that_would_conflict_offers_to_start() {
        let env = Path::new("/work/app");
        let would = Outcome {
            with: vec!["origin/main".into()],
            conflicts: vec!["a.rs".into(), "b.rs".into()],
            ..Outcome::default()
        };
        let (note, prompt) = sync_note(env, landing(would.clone()));
        assert!(note.start && !note.failed && prompt.is_none());
        assert_eq!(note.text.as_ref(), "a.rs, b.rs");
        let started = Outcome {
            started: true,
            entry: Some(7),
            prompt: Some("resolve".into()),
            ..would
        };
        let (note, prompt) = sync_note(env, landing(started));
        assert!(!note.start);
        assert_eq!((note.entry, prompt.as_deref()), (Some(7), Some("resolve")));
        let clean = Outcome {
            with: vec!["origin/main".into()],
            entry: Some(8),
            ..Outcome::default()
        };
        let (note, prompt) = sync_note(env, landing(clean));
        assert!(note.title.contains("origin/main") && note.text.is_empty());
        assert_eq!((note.entry, prompt), (Some(8), None));
    }

    #[test]
    fn a_refused_or_failed_call_says_why() {
        let env = Path::new("/work/app");
        let refused = Ok(Landing {
            refused: Some(Refused::Failed("no branch is checked out here".into())),
            done: Outcome::default(),
        });
        let (note, _) = sync_note(env, refused);
        assert!(note.failed);
        assert_eq!(note.text.as_ref(), "no branch is checked out here");
        let (note, _) = land_note(env, Err("the server did not answer".into()));
        assert!(note.failed && note.entry.is_none());
    }

    #[test]
    fn a_landing_says_who_landed_and_what_was_left() {
        let env = Path::new("/work/app");
        let done = Outcome {
            with: vec!["docs".into()],
            entry: Some(3),
            uncommitted: vec!["docs".into()],
            ..Outcome::default()
        };
        let (note, prompt) = land_note(env, landing(done));
        assert!(note.title.contains("docs") && note.text.contains("docs"));
        assert!(prompt.is_none() && note.entry == Some(3));
        let stopped = Outcome {
            started: true,
            stopped_at: Some("login".into()),
            conflicts: vec!["a.rs".into()],
            prompt: Some("resolve".into()),
            ..Outcome::default()
        };
        let (note, prompt) = land_note(env, landing(stopped));
        assert!(note.title.contains("login") && prompt.is_some());
        assert_eq!(note.text.as_ref(), "a.rs");
    }
}
