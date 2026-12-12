//! The image viewer: a session's images, one at a time, over the window.
//!
//! A click on an image in a session does what Settings › General › Open
//! images says: it opens the viewer, or the image beside the chat as a tab.
//! The command key (Ctrl, Cmd on macOS) with the click does the other one.
//! The shell draws the viewer in its dialog layer, so it arrives, leaves and
//! keeps the keyboard like the other dialogs.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _, px,
};

pub use crate::agent::markdown::ImageRef;
use crate::settings::OpenImages;
use crate::ui::Typography as _;
use crate::zoom::Zoom;
use crate::{theme, ui};

/// What a plain click on an image does now.
pub fn setting() -> OpenImages {
    crate::settings::read(|s| s.general.open_images)
}

pub fn set_setting(choice: OpenImages) -> crate::settings::Saving {
    crate::settings::change(|s| s.general.open_images = choice)
}

/// What a click with `modifiers` does: the setting, and the other one with
/// the command key held.
pub fn pick(setting: OpenImages, modifiers: &Modifiers) -> OpenImages {
    if crate::platform::command_key(modifiers) {
        setting.other()
    } else {
        setting
    }
}

/// One image the viewer can show.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerImage {
    pub source: ImageRef,
    /// The alt text the agent wrote for it, when it wrote one.
    pub caption: Option<SharedString>,
}

impl ViewerImage {
    pub fn new(source: ImageRef, caption: Option<&str>) -> Self {
        let caption = caption
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(|c| SharedString::from(c.to_string()));
        Self { source, caption }
    }

    pub fn file(path: PathBuf) -> Self {
        Self::new(ImageRef::File(path), None)
    }
}

/// Opens the viewer on `images` at `index`; the shell answers it.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = arakun, no_json)]
pub struct ViewImages {
    pub images: Vec<ViewerImage>,
    pub index: usize,
}

impl ViewImages {
    /// The viewer on `images`, at the first one that is `clicked`. When it is
    /// not among them, it shows alone.
    pub fn at(images: Vec<ViewerImage>, clicked: &ViewerImage) -> Self {
        match images.iter().position(|i| i.source == clicked.source) {
            Some(index) => Self { images, index },
            None => Self {
                images: vec![clicked.clone()],
                index: 0,
            },
        }
    }
}

/// The image `by` steps from `index` among `len`, stopping at either end.
pub fn stepped(index: usize, len: usize, by: isize) -> usize {
    if len == 0 {
        return 0;
    }
    (index as isize + by).clamp(0, len as isize - 1) as usize
}

pub enum ImageViewerEvent {
    Close,
    /// Close, and show the image beside the chat (a web one in a browser tab).
    OpenBeside(ImageRef),
}

/// What the line under the image says about it.
#[derive(Clone, Debug, PartialEq)]
struct About {
    name: String,
    /// Size on disk and in pixels, or the site.
    detail: Option<String>,
    /// A file that is not there (anymore).
    missing: bool,
    natural: Option<(f32, f32)>,
}

impl About {
    fn of(source: &ImageRef) -> Self {
        match source {
            ImageRef::File(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let meta = std::fs::metadata(path).ok().filter(|m| m.is_file());
                let natural = meta
                    .as_ref()
                    .and_then(|_| imagesize::size(path).ok())
                    .map(|s| (s.width as f32, s.height as f32));
                let detail = meta.as_ref().map(|m| {
                    let mut d = size_label(m.len());
                    if let Some((w, h)) = natural {
                        d.push_str(&format!(" · {w:.0} × {h:.0}"));
                    }
                    d
                });
                About {
                    name,
                    detail,
                    missing: meta.is_none(),
                    natural,
                }
            }
            ImageRef::Web(url) => {
                let (name, host) = web_name(url);
                About {
                    name,
                    detail: host,
                    missing: false,
                    natural: None,
                }
            }
        }
    }
}

/// A web image's file name, and the site it is on.
fn web_name(url: &str) -> (String, Option<String>) {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let host = rest.split('/').next().filter(|h| !h.is_empty());
    let name = rest
        .rsplit('/')
        .find(|s| !s.is_empty())
        .filter(|s| Some(*s) != host)
        .unwrap_or(url);
    (name.to_string(), host.map(str::to_string))
}

fn size_label(bytes: u64) -> String {
    const KB: f64 = 1024.;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{:.1} MB", b / KB / KB)
    }
}

pub struct ImageViewer {
    images: Vec<ViewerImage>,
    index: usize,
    focus: FocusHandle,
    /// Where focus was before the viewer opened, to give it back.
    restore: Option<FocusHandle>,
    zoom: Entity<Zoom>,
    about: About,
    /// A short notice in the toolbar, such as after copying.
    note: Option<SharedString>,
    _note_timer: Option<Task<()>>,
}

impl EventEmitter<ImageViewerEvent> for ImageViewer {}

impl Focusable for ImageViewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ImageViewer {
    pub fn new(
        images: Vec<ViewerImage>,
        index: usize,
        restore: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) -> Self {
        let index = index.min(images.len().saturating_sub(1));
        let about = images
            .get(index)
            .map(|i| About::of(&i.source))
            .unwrap_or(About {
                name: String::new(),
                detail: None,
                missing: true,
                natural: None,
            });
        Self {
            images,
            index,
            focus: cx.focus_handle(),
            restore,
            zoom: cx.new(|_| Zoom::fit()),
            about,
            note: None,
            _note_timer: None,
        }
    }

    /// Where focus goes back to when the viewer closes.
    pub fn restore_focus(&self) -> Option<FocusHandle> {
        self.restore.clone()
    }

    fn current(&self) -> Option<&ViewerImage> {
        self.images.get(self.index)
    }

    fn file(&self) -> Option<PathBuf> {
        match &self.current()?.source {
            ImageRef::File(p) if !self.about.missing => Some(p.clone()),
            _ => None,
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let next = stepped(self.index, self.images.len(), by);
        if next == self.index {
            return;
        }
        self.index = next;
        if let Some(image) = self.images.get(next) {
            self.about = About::of(&image.source);
        }
        // Each image starts fit to the window.
        self.zoom = cx.new(|_| Zoom::fit());
        self.note = None;
        cx.notify();
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.zoom.update(cx, |z, cx| {
            if factor == 0. {
                z.reset();
            } else {
                z.zoom_center(factor);
            }
            cx.notify();
        });
    }

    fn show_note(&mut self, note: SharedString, cx: &mut Context<Self>) {
        self.note = Some(note);
        self._note_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.note = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.file() else { return };
        let task = cx.background_spawn(crate::guard::task(async move {
            crate::platform::copy_image(&path)
        }));
        cx.spawn(async move |this, cx| {
            let ok = task.await.is_ok();
            let _ = this.update(cx, |v, cx| {
                v.show_note(
                    if ok {
                        crate::t!("zoom-image-copied")
                    } else {
                        crate::t!("zoom-image-not-copied")
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    fn save_as(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.file() else { return };
        let dir = save_dir();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let picked = cx.prompt_for_new_path(&dir, name.as_deref());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(to))) = picked.await else {
                return;
            };
            let copied = cx
                .background_spawn(async move { std::fs::copy(&path, &to) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.show_note(
                    if copied.is_ok() {
                        crate::t!("image-viewer-saved")
                    } else {
                        crate::t!("image-viewer-not-saved")
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    fn open_beside(&mut self, cx: &mut Context<Self>) {
        if let Some(image) = self.current() {
            cx.emit(ImageViewerEvent::OpenBeside(image.source.clone()));
        }
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.file() {
            cx.reveal_path(&path);
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        if crate::platform::command_key(m) && !m.shift {
            match k.key.as_str() {
                "c" => self.copy(cx),
                "s" => self.save_as(cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if m.modified() {
            return;
        }
        match k.key.as_str() {
            "escape" => cx.emit(ImageViewerEvent::Close),
            "left" => self.step(-1, cx),
            "right" => self.step(1, cx),
            "+" | "=" => self.zoom_by(1.25, cx),
            "-" => self.zoom_by(0.8, cx),
            "0" => self.zoom_by(0., cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// A click on the image area while it is not zoomed: one beside the
    /// image, where only the backdrop shows, closes the viewer.
    fn clicked_area(&mut self, ev: &ClickEvent, cx: &mut Context<Self>) {
        let rect = self.zoom.read(cx).image_rect();
        let at = ev.position();
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let inside =
            rect.is_none_or(|(fx, fy, fw, fh)| x >= fx && x <= fx + fw && y >= fy && y <= fy + fh);
        if !inside {
            cx.emit(ImageViewerEvent::Close);
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let file = self.file().is_some();
        let web = matches!(self.current().map(|i| &i.source), Some(ImageRef::Web(_)));
        let count = self.images.len();
        let button = |id: &'static str, icon: &str, label: SharedString| {
            ui::icon_button(id, icon, 14., label)
        };
        let beside_label = if web {
            crate::t!("image-viewer-open-in-browser")
        } else {
            crate::t!("image-viewer-open-beside")
        };
        let mut bar = div()
            .id("image-viewer-toolbar")
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(4.))
            .h(px(ui::TOOLBAR_H))
            .px(ui::sp(8.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border_subtle())
            .bg(theme::dialog())
            .shadow_lg();
        if count > 1 {
            bar = bar.child(
                div()
                    .px(ui::sp(6.))
                    .ty(ui::Type::Label)
                    .text_color(theme::text_muted())
                    .child(crate::t!(
                        "image-viewer-position",
                        n = (self.index + 1).to_string(),
                        count = count.to_string()
                    )),
            );
        }
        bar = bar
            .child(
                button(
                    "image-viewer-zoom-out",
                    "minus-sign",
                    crate::t!("image-viewer-zoom-out"),
                )
                // action: none, a control of the viewer window.
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(0.8, cx))),
            )
            .child(
                button(
                    "image-viewer-fit",
                    "fit-to-screen",
                    crate::t!("image-viewer-fit"),
                )
                // action: none, a control of the viewer window.
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(0., cx))),
            )
            .child(
                button(
                    "image-viewer-zoom-in",
                    "add01",
                    crate::t!("image-viewer-zoom-in"),
                )
                // action: none, a control of the viewer window.
                .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.25, cx))),
            );
        if file {
            bar = bar
                .child(
                    button(
                        "image-viewer-copy",
                        "copy01",
                        crate::t!("image-viewer-copy"),
                    )
                    // action: none, a control of the viewer window.
                    .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                )
                .child(
                    button(
                        "image-viewer-save",
                        "download04",
                        crate::t!("image-viewer-save-as"),
                    )
                    // action: none, a control of the viewer window.
                    .on_click(cx.listener(|this, _, _, cx| this.save_as(cx))),
                );
        }
        if file || web {
            bar = bar.child(
                button("image-viewer-beside", "layout-two-column", beside_label)
                    // action: none, a control of the viewer window.
                    .on_click(cx.listener(|this, _, _, cx| this.open_beside(cx))),
            );
        }
        if file {
            bar = bar.child(
                button(
                    "image-viewer-reveal",
                    "folder-open",
                    crate::t!("image-viewer-reveal"),
                )
                // action: none, a control of the viewer window.
                .on_click(cx.listener(|this, _, _, cx| this.reveal(cx))),
            );
        }
        bar.child(
            div()
                .w(px(1.))
                .h(px(16.))
                .mx(ui::sp(2.))
                .bg(theme::border()),
        )
        .child(
            button(
                "image-viewer-close",
                "cancel01",
                crate::t!("image-viewer-close"),
            )
            // action: none, a control of the viewer window.
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ImageViewerEvent::Close))),
        )
        .into_any_element()
    }

    fn step_button(&self, back: bool, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.images.len() > 1;
        let can = if back {
            self.index > 0
        } else {
            self.index + 1 < self.images.len()
        };
        let (id, icon, label, by) = if back {
            (
                "image-viewer-prev",
                "arrow-left01",
                crate::t!("image-viewer-previous"),
                -1,
            )
        } else {
            (
                "image-viewer-next",
                "arrow-right01",
                crate::t!("image-viewer-next"),
                1,
            )
        };
        div()
            .flex_none()
            .w(px(ui::BUTTON_H + 8.))
            .flex()
            .justify_center()
            .when(shown && can, |d| {
                d.child(
                    ui::icon_button(id, icon, 16., label)
                        .occlude()
                        .size(px(ui::BUTTON_H))
                        .rounded_full()
                        .border_1()
                        .border_color(theme::border_subtle())
                        .bg(theme::dialog())
                        .shadow_lg()
                        // action: none, a control of the viewer window.
                        .on_click(cx.listener(move |this, _, _, cx| this.step(by, cx))),
                )
            })
            .into_any_element()
    }

    fn picture(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(image) = self.current().cloned() else {
            return div().into_any_element();
        };
        if self.about.missing {
            return notice(crate::t!("image-viewer-missing")).into_any_element();
        }
        let file = match &image.source {
            ImageRef::File(p) => Some(p.clone()),
            ImageRef::Web(_) => None,
        };
        let this = cx.entity().downgrade();
        let natural = self.about.natural;
        self.zoom.update(cx, |z, _| z.set_natural(natural));
        crate::zoom::zoom_viewer(
            &self.zoom,
            image.source.clone(),
            file,
            std::rc::Rc::new(move |ev: &ClickEvent, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |v, cx| v.clicked_area(ev, cx));
            }),
            window,
            cx,
        )
    }
}

/// A short message where the image would be.
fn notice(text: SharedString) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .px(ui::sp(12.))
                .py(ui::sp(8.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border_subtle())
                .bg(theme::dialog())
                .ty(ui::Type::Body)
                .text_color(theme::text_muted())
                .child(text),
        )
}

/// The folder Save as… starts in: Downloads when there is one.
fn save_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

impl Render for ImageViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A web image, or a file imagesize can't read, has its size once gpui
        // has decoded it; a click beside it needs that to close the viewer.
        if self.about.natural.is_none()
            && let Some(image) = self.current()
            && let gpui::ImageSource::Resource(resource) =
                gpui::ImageSource::from(image.source.clone())
            && let Some(Ok(decoded)) = window.get_asset::<gpui::ImgResourceLoader>(&resource, cx)
        {
            let size = decoded.size(0);
            if size.width.0 > 0 && size.height.0 > 0 {
                self.about.natural = Some((size.width.0 as f32, size.height.0 as f32));
            }
        }
        let caption = self.current().and_then(|i| i.caption.clone());
        let name = if self.about.name.is_empty() {
            crate::t!("image-viewer-default-name").to_string()
        } else {
            self.about.name.clone()
        };
        let label = match &caption {
            Some(c) => crate::t!("image-viewer-label-named", name = c.to_string()),
            None => crate::t!("image-viewer-label-named", name = name.clone()),
        };
        let line = match &self.about.detail {
            Some(d) => format!("{name} · {d}"),
            None => name.clone(),
        };
        let toolbar = self.toolbar(cx);
        let prev = self.step_button(true, cx);
        let next = self.step_button(false, cx);
        let picture = self.picture(window, cx);
        div()
            .id("image-viewer")
            .role(gpui::Role::Dialog)
            .aria_label(label)
            .key_context(ui::MODAL_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .items_center()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(ui::sp(12.))
            .py(ui::sp(8.))
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .gap(ui::sp(12.))
                    .px(ui::sp(12.))
                    .child(prev)
                    .child(
                        div()
                            .id("image-viewer-picture")
                            .occlude()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .relative()
                            .overflow_hidden()
                            .child(div().absolute().top_0().left_0().size_full().child(picture)),
                    )
                    .child(next),
            )
            .child(
                div()
                    .id("image-viewer-about")
                    .occlude()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .max_w(px(720.))
                    .gap(ui::sp(2.))
                    .px(ui::sp(12.))
                    .py(ui::sp(6.))
                    .rounded(ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::dialog())
                    .when_some(caption, |d, c| {
                        d.child(
                            div()
                                .max_w_full()
                                .truncate()
                                .ty(ui::Type::Body)
                                .text_color(theme::text())
                                .child(c),
                        )
                    })
                    .child(
                        div()
                            .max_w_full()
                            .truncate()
                            .ty(ui::Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(line),
                    )
                    .when_some(self.note.clone(), |d, note| {
                        d.child(
                            div()
                                .ty(ui::Type::Caption)
                                .text_color(theme::success())
                                .child(note),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(p: &str) -> ViewerImage {
        ViewerImage::file(PathBuf::from(p))
    }

    #[test]
    fn the_command_key_does_the_other_one() {
        let plain = Modifiers::default();
        let command = if cfg!(target_os = "macos") {
            Modifiers {
                platform: true,
                ..Default::default()
            }
        } else {
            Modifiers {
                control: true,
                ..Default::default()
            }
        };
        assert_eq!(pick(OpenImages::Viewer, &plain), OpenImages::Viewer);
        assert_eq!(pick(OpenImages::Viewer, &command), OpenImages::Beside);
        assert_eq!(pick(OpenImages::Beside, &plain), OpenImages::Beside);
        assert_eq!(pick(OpenImages::Beside, &command), OpenImages::Viewer);
        // Shift alone changes nothing.
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(pick(OpenImages::Viewer, &shift), OpenImages::Viewer);
    }

    #[test]
    fn opens_at_the_clicked_image_or_alone() {
        let images = vec![file("/a.png"), file("/b.png"), file("/c.png")];
        let at = ViewImages::at(images.clone(), &file("/b.png"));
        assert_eq!(at.index, 1);
        assert_eq!(at.images, images);
        let alone = ViewImages::at(images, &file("/elsewhere.png"));
        assert_eq!(alone.index, 0);
        assert_eq!(alone.images, vec![file("/elsewhere.png")]);
    }

    #[test]
    fn steps_in_order_and_stops_at_the_ends() {
        assert_eq!(stepped(0, 3, 1), 1);
        assert_eq!(stepped(1, 3, 1), 2);
        assert_eq!(stepped(2, 3, 1), 2);
        assert_eq!(stepped(2, 3, -1), 1);
        assert_eq!(stepped(0, 3, -1), 0);
        assert_eq!(stepped(0, 0, 1), 0);
    }

    #[test]
    fn a_caption_is_only_what_was_written() {
        let src = ImageRef::File(PathBuf::from("/a.png"));
        assert_eq!(ViewerImage::new(src.clone(), Some("  ")).caption, None);
        assert_eq!(
            ViewerImage::new(src, Some(" A chart ")).caption.as_deref(),
            Some("A chart")
        );
    }

    #[test]
    fn says_what_a_web_image_is() {
        assert_eq!(
            web_name("https://example.com/img/chart.png?x=1"),
            ("chart.png".to_string(), Some("example.com".to_string()))
        );
        assert_eq!(
            web_name("https://example.com/"),
            (
                "https://example.com/".to_string(),
                Some("example.com".to_string())
            )
        );
    }

    #[test]
    fn a_missing_file_is_missing() {
        let about = About::of(&ImageRef::File(PathBuf::from("/no/such/image.png")));
        assert!(about.missing);
        assert_eq!(about.name, "image.png");
        assert_eq!(about.detail, None);
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_label(512), "512 B");
        assert_eq!(size_label(2048), "2 KB");
        assert_eq!(size_label(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}
