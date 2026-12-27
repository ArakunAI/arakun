//! A click on an image in the transcript: the viewer on every image of the
//! session, or the image beside the chat (see `crate::image_viewer`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{Context, Modifiers, Window};

use super::super::markdown::{self, Block, ImageRef};
use super::super::thread::{Entry, ToolCall};
use super::{ThreadView, ThreadViewEvent};
use crate::image_viewer::{self, ViewImages, ViewerImage};
use crate::settings::OpenImages;

/// Every image the transcript shows, top to bottom: the ones a prompt
/// carries, the ones a tool returned and the ones a reply draws. A session on
/// a server shows the copies in `fetched`, by the path the server named.
/// The pictures of a call `hidden` says are hidden (a secret file's, until
/// shown) are left out, as the transcript leaves them out. An image shown
/// twice is in the list once, where it first shows, so a click on either
/// lands on it.
pub(super) fn session_images(
    entries: &[Arc<Entry>],
    cwd: &Path,
    fetched: Option<&HashMap<String, PathBuf>>,
    hidden: impl Fn(&ToolCall) -> bool,
) -> Vec<ViewerImage> {
    let mut out = Vec::new();
    for entry in entries {
        match entry.as_ref() {
            Entry::User { text, .. } => {
                // A worker's report draws as a reply; one that failed, as it is.
                let reports = crate::agent::swarm::reports(text);
                if !reports.is_empty() {
                    for r in reports.iter().filter(|r| !r.failed) {
                        reply_images(&markdown::parse(r.message), cwd, fetched, &mut out);
                    }
                    continue;
                }
                let (typed, _) = super::super::attach::split_pastes(text);
                let images = match fetched {
                    Some(fetched) => {
                        super::super::attach::split_mentions(&typed, |m| fetched.get(m).cloned()).1
                    }
                    None => super::super::attach::split_images(&typed, cwd).1,
                };
                out.extend(images.into_iter().map(ViewerImage::file));
            }
            Entry::Tool(tool) if hidden(tool) => {}
            Entry::Tool(tool) => out.extend(
                tool.images
                    .iter()
                    .filter_map(|p| match fetched {
                        Some(fetched) => fetched.get(p.to_string_lossy().as_ref()).cloned(),
                        None => Some(p.clone()),
                    })
                    .map(ViewerImage::file),
            ),
            Entry::Agent { text } => {
                reply_images(&markdown::parse(text), cwd, fetched, &mut out);
            }
            _ => {}
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|i| seen.insert(i.source.clone()));
    out
}

/// The images a reply draws, in the order it draws them.
fn reply_images(
    blocks: &[Block],
    cwd: &Path,
    fetched: Option<&HashMap<String, PathBuf>>,
    out: &mut Vec<ViewerImage>,
) {
    for block in blocks {
        match block {
            Block::Image { url, alt } => {
                if let Some(source) = markdown::image_source(url, Some(cwd), fetched) {
                    out.push(ViewerImage::new(source, Some(alt)));
                }
            }
            Block::List { items, .. } => {
                for item in items {
                    reply_images(item, cwd, fetched, out);
                }
            }
            Block::Quote(inner) => reply_images(inner, cwd, fetched, out),
            _ => {}
        }
    }
}

impl ThreadView {
    /// A click on `image` with `modifiers` held: what Settings › General ›
    /// Open images says, or the other one with the command key.
    pub(super) fn click_image(
        &mut self,
        image: ViewerImage,
        modifiers: &Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match image_viewer::pick(image_viewer::setting(), modifiers) {
            OpenImages::Viewer => {
                let thread = self.thread.read(cx);
                let fetched = Some(thread)
                    .filter(|t| t.is_remote())
                    .map(|t| t.fetched_images());
                let revealed = &self.revealed;
                let all = session_images(thread.entries(), thread.cwd(), fetched, |t| {
                    t.secret.is_some() && !revealed.contains(&t.id)
                });
                window.dispatch_action(Box::new(ViewImages::at(all, &image)), cx);
            }
            OpenImages::Beside => match image.source {
                ImageRef::File(path) => cx.emit(ThreadViewEvent::OpenFile(path, None)),
                ImageRef::Web(url) => markdown::open_link(&url, window, cx),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        for f in ["pasted.png", "docs/chart.png", "docs/errors.png"] {
            std::fs::write(dir.join(f), b"not really a png").unwrap();
        }
        dir
    }

    fn user(text: &str) -> Arc<Entry> {
        Arc::new(Entry::User {
            text: text.to_string(),
            at: 0,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        })
    }

    fn agent(text: &str) -> Arc<Entry> {
        Arc::new(Entry::Agent {
            text: text.to_string(),
        })
    }

    #[test]
    fn the_session_images_come_in_reading_order() {
        let dir = scratch("session-images");
        let tool_shot = dir.join("tool.png");
        let tool: crate::agent::thread::ToolCall = serde_json::from_value(serde_json::json!({
            "id": "toolu_01", "title": "Screenshot", "kind": "other", "status": "completed",
            "content": [], "locations": [], "raw_input": null, "raw_output": null,
            "images": [tool_shot],
        }))
        .unwrap();
        let entries = vec![
            user("look @pasted.png please"),
            Arc::new(Entry::Tool(tool)),
            agent(
                "Here:\n\n![The chart](docs/chart.png)\n\n- ![errors](docs/errors.png)\n\n\
                 ![gone](docs/missing.png) ![web](https://example.com/a.png)",
            ),
        ];
        let got = session_images(&entries, &dir, None, |_| false);
        let sources: Vec<ImageRef> = got.iter().map(|i| i.source.clone()).collect();
        assert_eq!(
            sources,
            vec![
                ImageRef::File(dir.join("pasted.png")),
                ImageRef::File(tool_shot),
                ImageRef::File(dir.join("docs/chart.png")),
                ImageRef::File(dir.join("docs/errors.png")),
                ImageRef::Web("https://example.com/a.png".into()),
            ]
        );
        assert_eq!(got[2].caption.as_deref(), Some("The chart"));
        assert_eq!(got[0].caption, None);
        // A secret file's call keeps its pictures out until shown.
        let hidden = session_images(&entries, &dir, None, |t| t.id == "toolu_01");
        assert!(
            hidden
                .iter()
                .all(|i| i.source != ImageRef::File(dir.join("tool.png")))
        );
        assert_eq!(hidden.len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_workers_report_shows_its_images_as_a_reply_does() {
        let dir = scratch("session-images-report");
        let says = "See ![the chart](docs/chart.png)";
        let of = |end| crate::agent::swarm::report_text("w1", "Charts", end);
        let entries = vec![user(&of(Ok(says)))];
        let got = session_images(&entries, &dir, None, |_| false);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].source, ImageRef::File(dir.join("docs/chart.png")));
        // An error is not read as Markdown.
        let failed = vec![user(&of(Err(says)))];
        assert!(session_images(&failed, &dir, None, |_| false).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_server_session_shows_the_copies_that_came() {
        let dir = scratch("session-images-remote");
        let copy = dir.join("pasted.png");
        let chart = dir.join("docs/chart.png");
        let fetched = HashMap::from([
            ("shot.png".to_string(), copy.clone()),
            ("docs/chart.png".to_string(), chart.clone()),
        ]);
        let entries = vec![
            user("see @shot.png and @other.png"),
            // The pasted image again: it stays where it first showed.
            agent("![chart](docs/chart.png) ![again](shot.png)"),
        ];
        let got = session_images(&entries, Path::new("/srv/repo"), Some(&fetched), |_| false);
        assert_eq!(
            got.iter().map(|i| i.source.clone()).collect::<Vec<_>>(),
            vec![ImageRef::File(copy), ImageRef::File(chart)]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
