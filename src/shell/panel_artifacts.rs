//! The Session tab's Artifacts section: the pages in `artifacts/` the
//! session's turns made or changed, each opening in the Artifacts viewer,
//! and a way to all of the project's pages.

use std::path::{Path, PathBuf};

use super::*;
use crate::t;
use crate::ui::{Type, Typography as _};

/// Rows the section shows before "Show all".
const FOLD: usize = 5;

/// The pages of `artifacts/` among the files a session edited, newest last,
/// leaving out any no longer there. `local` maps a path the agent named to
/// where the file is here (a server's session names its own paths).
fn session_pages(edited: &[PathBuf], cwd: &Path, local: impl Fn(&Path) -> PathBuf) -> Vec<PathBuf> {
    edited
        .iter()
        .filter(|p| crate::artifact::is_page(cwd, p))
        .map(|p| local(p))
        .filter(|p| p.is_file())
        .collect()
}

impl Shell {
    /// The Artifacts section's body for the session on screen; None when
    /// the session made no page.
    pub(super) fn render_artifacts_section(
        &self,
        thread: &Entity<crate::agent::Thread>,
        cx: &mut Context<Self>,
    ) -> Option<(usize, AnyElement)> {
        let env_path = self.env().path.clone();
        let remote = self.env().remote.is_some();
        let (edited, cwd) = {
            let t = thread.read(cx);
            (t.edited_files(), t.cwd().to_path_buf())
        };
        let pages = session_pages(&edited, &cwd, |p| self.artifact_in_tab(&env_path, p));
        if pages.is_empty() {
            return None;
        }
        let count = pages.len();
        let all = self.subagents.all_artifacts;
        let shown = if all { count } else { count.min(FOLD) };
        let rows = pages.iter().rev().take(shown).enumerate().map(|(i, page)| {
            let name = page
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let (env, file) = (env_path.clone(), page.clone());
            div()
                .id(("session-artifact", i))
                .map(|d| {
                    ui::labelled(
                        d,
                        gpui::Role::Link,
                        t!("session-artifact-open", name = name.clone()),
                    )
                })
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(4.))
                .rounded(crate::ui::rad(ui::RADIUS))
                .cursor_pointer()
                .hover(|d| d.bg(theme::fill_hover()))
                .child(icon("file01", 14.).text_color(theme::text_subtle()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text())
                        .child(name),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_artifact_beside(&env, &file, window, cx)
                }))
                .into_any_element()
        });
        let body = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(2.))
            .children(rows)
            .when(count > FOLD, |d| {
                d.child(
                    ui::button(
                        "session-artifacts-more",
                        if all {
                            t!("session-artifacts-fewer")
                        } else {
                            t!("session-artifacts-show-all", count = count)
                        },
                        ui::ButtonKind::Ghost,
                        true,
                    )
                    .h(px(24.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.subagents.all_artifacts = !this.subagents.all_artifacts;
                        cx.notify();
                    })),
                )
            })
            // A server's pages are copied here one by one: there is no
            // whole folder to show.
            .when(!remote, |d| {
                d.child(
                    ui::button(
                        "session-artifacts-all",
                        t!("session-artifacts-all"),
                        ui::ButtonKind::Ghost,
                        true,
                    )
                    .h(px(24.))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_artifacts_tab(window, cx)),
                    ),
                )
            })
            .into_any_element();
        Some((count, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_still_there_count() {
        let dir = std::env::temp_dir().join(format!("arakun-pages-{}", std::process::id()));
        let cwd = dir.as_path();
        std::fs::create_dir_all(cwd.join("artifacts")).unwrap();
        std::fs::write(cwd.join("artifacts/a.html"), "<p>").unwrap();
        std::fs::write(cwd.join("artifacts/b.html"), "<p>").unwrap();
        std::fs::write(cwd.join("src.rs"), "").unwrap();
        let edited = vec![
            cwd.join("artifacts/a.html"),
            cwd.join("src.rs"),
            cwd.join("artifacts/gone.html"),
            cwd.join("artifacts/b.html"),
        ];
        let pages = session_pages(&edited, cwd, Path::to_path_buf);
        assert_eq!(
            pages,
            [cwd.join("artifacts/a.html"), cwd.join("artifacts/b.html")]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_server_page_is_found_in_its_copy_here() {
        let dir = std::env::temp_dir().join(format!("arakun-pages-copy-{}", std::process::id()));
        let copy = dir.join("copy");
        std::fs::create_dir_all(copy.join("artifacts")).unwrap();
        std::fs::write(copy.join("artifacts/a.html"), "<p>").unwrap();
        let server = Path::new("/srv/p");
        let edited = vec![server.join("artifacts/a.html")];
        let pages = session_pages(&edited, server, |p| {
            copy.join(p.strip_prefix(server).unwrap())
        });
        assert_eq!(pages, [copy.join("artifacts/a.html")]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
