//! The commands the session on screen ran, on top of the Changes tab: which
//! failed, which passed, and which ended without the agent saying how. A
//! click goes to the command in the session.

use super::*;
use crate::agent::{CommandEnd, CommandRun, Entry, Thread, ToolCall, command_runs};
use crate::t;
use crate::ui::Type;

/// The most rows drawn: a long session runs hundreds, and the ones that
/// failed and the newest come first.
const MOST: usize = 100;

/// The first line of a command: the rest of a script is in the session.
fn first_line(t: &ToolCall) -> String {
    let command = t.command().unwrap_or_default();
    command.lines().next().unwrap_or_default().to_string()
}

/// Under a command: how it ended, how long it took, and the folder when it is
/// not the session's.
fn about(t: &ToolCall, end: CommandEnd, session: &std::path::Path) -> String {
    let mut parts = vec![match (end, t.exit_code) {
        (CommandEnd::Unknown, _) => t!("commands-unknown").to_string(),
        (CommandEnd::Failed, None | Some(0)) => t!("commands-failed").to_string(),
        (_, code) => t!("commands-exit", code = code.unwrap_or(0)).to_string(),
    }];
    // A command left running in the background answered at once: that time
    // says nothing about it.
    if let Some(ms) = t.elapsed_ms.filter(|_| end != CommandEnd::Unknown) {
        parts.push(crate::ci::duration_label(((ms + 500) / 1000).max(1)));
    }
    if let Some(folder) = t.command_folder()
        && std::path::Path::new(folder) != session
    {
        parts.push(folder.to_string());
    }
    parts.join(" · ")
}

/// The section's count: how many ran, failed and ended without a result.
fn summary(ends: &[CommandEnd]) -> String {
    let count = |end| ends.iter().filter(|e| **e == end).count();
    let mut parts = vec![ends.len().to_string()];
    let failed = count(CommandEnd::Failed);
    if failed > 0 {
        parts.push(t!("commands-count-failed", count = failed).to_string());
    }
    let unknown = count(CommandEnd::Unknown);
    if unknown > 0 {
        parts.push(t!("commands-count-unknown", count = unknown).to_string());
    }
    parts.join(" · ")
}

impl Shell {
    /// The session whose commands show: the one on screen, else the one used
    /// last in this environment, so a diff opened from the list below keeps
    /// them.
    fn commands_of(&self, cx: &gpui::App) -> Option<(SharedString, Entity<Thread>)> {
        if let Some(id) = self.active_session_id() {
            return Some((id, self.active_thread(cx)?));
        }
        self.env()
            .sessions
            .iter()
            .filter(|s| s.live.is_some())
            .max_by_key(|s| s.updated)
            .and_then(|s| Some((s.id.clone(), s.live.as_ref()?.thread.clone())))
    }

    /// Nothing before a command has finished.
    pub(super) fn render_commands(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, thread) = self.commands_of(cx)?;
        let thread = thread.read(cx);
        let entries = thread.entries();
        let runs = command_runs(entries);
        if runs.is_empty() {
            return None;
        }
        let ends: Vec<CommandEnd> = runs.iter().map(|r| r.end).collect();
        let open = !self.panel.commands_folded;
        let cwd = &self.env().path;
        // What each row says, read before the rows are made: they need `cx` too.
        let lines: Vec<(CommandRun, String, String)> = runs
            .iter()
            .take(if open { MOST } else { 0 })
            .filter_map(|run| match &**entries.get(run.entry)? {
                Entry::Tool(tool) => Some((*run, first_line(tool), about(tool, run.end, cwd))),
                _ => None,
            })
            .collect();
        let title = t!("commands-title");
        let summary = summary(&ends);
        let header = div()
            .id("commands-fold")
            .map(|d| ui::labelled(d, gpui::Role::Button, format!("{title}, {summary}")))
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
            .child(div().flex_1().min_w_0().truncate().child(summary))
            // action: none, it folds a section of this panel.
            .on_click(cx.listener(|this, _, _, cx| {
                this.panel.commands_folded = !this.panel.commands_folded;
                cx.notify();
            }));
        let rows: Vec<AnyElement> = lines
            .into_iter()
            .map(|(run, line, about)| Self::command_row(run, &line, &about, &id, cx))
            .collect();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(header)
                .when(open, |d| {
                    d.child(
                        div()
                            .id("commands")
                            .flex()
                            .flex_col()
                            // About five rows: the files stay in view.
                            .max_h(px(230.))
                            .pb(crate::ui::sp(6.))
                            .overflow_y_scroll()
                            .children(rows),
                    )
                })
                .into_any_element(),
        )
    }

    fn command_row(
        run: CommandRun,
        line: &str,
        about: &str,
        session: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = run.entry;
        let line = crate::redact::text(line).into_owned();
        let about = crate::redact::text(about).into_owned();
        let (mark, color) = match run.end {
            CommandEnd::Failed => ("cancel01", theme::error().into()),
            CommandEnd::Unknown => ("help-circle", theme::text_subtle()),
            CommandEnd::Passed => ("tick02", theme::diff_add().into()),
        };
        let session = session.clone();
        div()
            .id(("command", entry))
            .map(|d| ui::labelled(d, gpui::Role::Button, format!("{line}, {about}")))
            .flex()
            .flex_none()
            .items_start()
            .gap(crate::ui::sp(8.))
            .mx(crate::ui::sp(6.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(4.))
            .rounded(crate::ui::rad(4.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::fill_hover()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(18.))
                    .child(icon(mark, 13.).text_color(color)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        ui::text(Type::Mono, theme::text_muted(), line)
                            .font_family(theme::FONT_MONO)
                            .truncate(),
                    )
                    .child(ui::text(Type::Caption, theme::text_subtle(), about).truncate()),
            )
            // action: none, it goes to one row of this list in the session.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_session(session.clone(), window, cx);
                if let Some(view) = this.active_thread_view() {
                    view.update(cx, |v, cx| v.show_entry(entry, window, cx));
                }
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    fn tool(exit_code: Option<i64>, elapsed_ms: Option<u64>, folder: &str) -> ToolCall {
        serde_json::from_value(json!({
            "id": "t", "title": "Run", "kind": "execute", "status": "completed",
            "raw_input": { "command": "npm test", "cwd": folder },
            "exit_code": exit_code, "elapsed_ms": elapsed_ms,
        }))
        .unwrap()
    }

    #[test]
    fn a_row_says_how_a_command_ended_and_where_when_elsewhere() {
        let here = Path::new("/w");
        let line = |end, t: &ToolCall| about(t, end, here);
        assert_eq!(
            line(CommandEnd::Failed, &tool(Some(101), Some(47_200), "/w")),
            "exit 101 · 47s"
        );
        assert_eq!(
            line(CommandEnd::Passed, &tool(Some(0), None, "/w/mobile")),
            "exit 0 · /w/mobile"
        );
        // Never a code it did not end with.
        for code in [None, Some(0)] {
            assert_eq!(line(CommandEnd::Failed, &tool(code, None, "")), "failed");
            assert_eq!(
                line(CommandEnd::Unknown, &tool(code, Some(300), "")),
                "no result from the agent"
            );
        }
    }

    #[test]
    fn the_count_names_what_needs_a_look() {
        use CommandEnd::{Failed, Passed, Unknown};
        assert_eq!(summary(&[Passed, Passed]), "2");
        assert_eq!(
            summary(&[Failed, Passed, Unknown, Unknown]),
            "4 · 1 failed · 2 unknown"
        );
    }
}
