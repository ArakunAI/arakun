//! A card at the end of a turn for each artifact it made or changed, so a
//! page the agent wrote shows in the chat and not only in the Artifacts tab.

use super::*;
use std::time::SystemTime;

/// A page of `artifacts/` that a turn wrote.
#[derive(Debug, PartialEq)]
pub(super) struct TurnArtifact {
    pub(super) path: PathBuf,
    /// The turn created the file, rather than changed one already there.
    pub(super) new: bool,
}

/// The title and description a page gives itself, read again only when the
/// file changes: the card is drawn on every frame of the turn.
pub(super) type PageMeta = (Option<SystemTime>, Option<String>, Option<String>);

/// The artifacts a turn's finished writes touched, in the order first
/// written, each once. `shell` holds the files its commands changed. A page
/// the turn deleted again has no card.
pub(super) fn turn_artifacts(
    shell: &[ShellChange],
    content: &[Arc<Entry>],
    cwd: &Path,
) -> Vec<TurnArtifact> {
    let mut out: Vec<TurnArtifact> = Vec::new();
    let mut note = |path: PathBuf, new: bool, gone: bool| {
        let path = if path.is_relative() {
            cwd.join(path)
        } else {
            path
        };
        if !crate::artifact::is_page(cwd, &path) {
            return;
        }
        let at = out.iter().position(|a| a.path == path);
        match (at, gone) {
            (Some(i), true) => {
                out.remove(i);
            }
            (None, true) => {}
            (Some(i), false) => out[i].new |= new,
            (None, false) => out.push(TurnArtifact { path, new }),
        }
    };
    for e in content {
        let Entry::Tool(t) = &**e else { continue };
        if t.kind != "edit" || t.status != ToolStatus::Completed {
            continue;
        }
        let mut any = false;
        for c in &t.content {
            if let ToolContent::Diff { path, old_text, .. } = c {
                any = true;
                note(
                    path.clone(),
                    old_text.as_deref().is_none_or(str::is_empty),
                    false,
                );
            }
        }
        // Some agents name the file they wrote only as the call's location,
        // and not always as the first one.
        if !any {
            let new = t.title.trim().to_lowercase().starts_with("write");
            for path in &t.locations {
                note(path.clone(), new, false);
            }
        }
    }
    // Shell changes cover the whole checkout over the turn, so they also hold
    // what another chat or the person changed meanwhile. A page counts as
    // the turn's only when one of its commands names the file.
    let commands: Vec<String> = content
        .iter()
        .filter_map(|e| match &**e {
            Entry::Tool(t) if t.kind == "execute" => Some(format!(
                "{} {}",
                t.title,
                t.raw_input
                    .as_ref()
                    .map(serde_json::Value::to_string)
                    .unwrap_or_default()
            )),
            _ => None,
        })
        .collect();
    for c in shell {
        let gone = c.new.is_empty();
        let named = c
            .path
            .file_name()
            .map(|n| n.to_string_lossy())
            .is_some_and(|n| commands.iter().any(|cmd| cmd.contains(&*n)));
        if named || gone {
            note(c.path.clone(), c.old.is_none(), gone);
        }
    }
    out
}

impl ThreadView {
    /// The cards for `pages`, one under another.
    pub(super) fn artifact_cards(
        &self,
        turn: usize,
        pages: Vec<TurnArtifact>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let remote = self.thread.read(cx).is_remote();
        // A local page deleted since has nothing left to open. A server's
        // page is not on this machine, and the app opens it from a copy.
        let pages: Vec<TurnArtifact> = pages
            .into_iter()
            .filter(|p| remote || p.path.is_file())
            .collect();
        if pages.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(16.))
                .py(crate::ui::sp(4.))
                .children(
                    pages
                        .into_iter()
                        .enumerate()
                        .map(|(k, page)| self.artifact_card((turn, k), page, remote, cx)),
                )
                .into_any_element(),
        )
    }

    fn artifact_card(
        &self,
        (turn, k): (usize, usize),
        page: TurnArtifact,
        remote: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (title, about) = if remote {
            (None, None)
        } else {
            self.page_meta(&page.path)
        };
        let file = page
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kind = if page.new {
            t!("agent-view-artifact-cards-new")
        } else {
            t!("agent-view-artifact-cards-changed")
        };
        let name = title.clone().unwrap_or_else(|| file.clone());
        let id = SharedString::from(format!("artifact-{turn}-{k}"));
        let path = page.path;
        crate::ui::article(div().id(id), kind.clone(), name.clone())
            .flex()
            .items_center()
            .gap(crate::ui::sp(10.))
            .p(crate::ui::sp(10.))
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .bg(theme::raised())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(crate::ui::rad(8.))
                    .bg(theme::fill_hover())
                    .child(icon("artboard", 16.).text_color(theme::text_muted())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(2.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(crate::ui::TEXT_LG))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::content())
                            .child(name),
                    )
                    .when_some(about, |d, about| {
                        d.child(
                            div()
                                .min_w_0()
                                .line_clamp(2)
                                .text_ellipsis()
                                .text_size(px(crate::ui::TEXT_MD))
                                .text_color(theme::text_muted())
                                .child(about),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .min_w_0()
                            .text_size(px(crate::ui::TEXT_SM))
                            .text_color(theme::text_subtle())
                            .child(div().flex_none().child(kind))
                            .when(title.is_some(), |d| {
                                d.child(div().flex_none().child("·")).child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::FONT_MONO)
                                        .child(file),
                                )
                            }),
                    ),
            )
            .child(
                crate::ui::labelled(
                    div().id(SharedString::from(format!("artifact-open-{turn}-{k}"))),
                    gpui::Role::Button,
                    t!("agent-view-artifact-cards-open"),
                )
                .flex()
                .flex_none()
                .items_center()
                .h(px(24.))
                .px(crate::ui::sp(10.))
                .rounded(crate::ui::rad(8.))
                .text_size(px(crate::ui::TEXT_SM))
                .bg(theme::fill_selected())
                .text_color(theme::content())
                .cursor_pointer()
                .hover(|s| s.bg(theme::mix(0.18)))
                .child("Open")
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ThreadViewEvent::OpenArtifact(path.clone()));
                })),
            )
            .into_any_element()
    }

    /// The title and description of the page at `path`, from the cache while
    /// the file is unchanged.
    fn page_meta(&self, path: &Path) -> (Option<String>, Option<String>) {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let mut cache = self.artifact_meta.borrow_mut();
        if let Some((at, title, about)) = cache.get(path)
            && *at == modified
        {
            return (title.clone(), about.clone());
        }
        let (title, about) = std::fs::read_to_string(path)
            .map(|html| crate::artifact::meta(&html))
            .unwrap_or_default();
        cache.insert(path.to_path_buf(), (modified, title.clone(), about.clone()));
        (title, about)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &str, old: Option<&str>, status: &str) -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "type": "tool", "id": path, "title": "Write", "kind": "edit", "status": status,
                "content": [{"type": "diff", "path": path, "old_text": old, "new_text": "<p>"}],
            }))
            .unwrap(),
        )
    }

    #[test]
    fn a_page_named_by_any_location_counts() {
        let cwd = Path::new("/w");
        let call: Arc<Entry> = Arc::new(
            serde_json::from_value(serde_json::json!({
                "type": "tool", "id": "w", "title": "Write", "kind": "edit",
                "status": "completed",
                "locations": ["/w/notes.md", "/w/artifacts/map.html"],
            }))
            .unwrap(),
        );
        assert_eq!(
            turn_artifacts(&[], &[call], cwd),
            [TurnArtifact {
                path: "/w/artifacts/map.html".into(),
                new: true
            }]
        );
    }

    fn shell(path: &str, old: Option<&str>, new: &str) -> ShellChange {
        ShellChange {
            path: path.into(),
            old: old.map(Into::into),
            new: new.into(),
            added: 1,
            removed: 0,
        }
    }

    #[test]
    fn a_turn_lists_each_page_it_wrote_once() {
        let cwd = Path::new("/w");
        let content = [
            write("/w/artifacts/flow.html", None, "completed"),
            write("/w/src/main.rs", None, "completed"),
            write("artifacts/old.html", Some("<p>"), "completed"),
            write("/w/artifacts/flow.html", Some("<p>"), "completed"),
            write("/w/artifacts/failed.html", None, "failed"),
            write("/w/artifacts/deep/no.html", None, "completed"),
        ];
        let pages = turn_artifacts(&[], &content, cwd);
        assert_eq!(
            pages,
            [
                TurnArtifact {
                    path: "/w/artifacts/flow.html".into(),
                    new: true
                },
                TurnArtifact {
                    path: "/w/artifacts/old.html".into(),
                    new: false
                },
            ]
        );
    }

    fn run(command: &str) -> Arc<Entry> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "type": "tool", "id": command, "title": "Bash", "kind": "execute",
                "status": "completed", "raw_input": {"command": command},
            }))
            .unwrap(),
        )
    }

    #[test]
    fn pages_written_by_commands_count_until_deleted() {
        let cwd = Path::new("/w");
        let content = [
            write("/w/artifacts/a.html", None, "completed"),
            run("cat > artifacts/b.html <<EOF"),
        ];
        let changes = [
            shell("/w/artifacts/b.html", None, "<p>"),
            shell("/w/artifacts/a.html", Some("<p>"), ""),
            shell("/w/notes.txt", None, "x"),
        ];
        let pages = turn_artifacts(&changes, &content, cwd);
        assert_eq!(
            pages,
            [TurnArtifact {
                path: "/w/artifacts/b.html".into(),
                new: true
            }]
        );
    }

    #[test]
    fn a_page_no_command_names_is_not_the_turns() {
        // The checkout is diffed as a whole, so a page another chat wrote
        // during this turn shows up among its shell changes too.
        let cwd = Path::new("/w");
        let content = [run("cargo test"), run("ls artifacts/")];
        let changes = [shell("/w/artifacts/other.html", Some("<p>"), "<h1>")];
        assert_eq!(turn_artifacts(&changes, &content, cwd), []);
    }
}
