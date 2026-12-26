//! The menu a right click opens on the stage. On a frame: copy, duplicate, rename,
//! present from it, copy its ID, export it (PNG at 1x or 2x, its HTML, or a PNG on the
//! clipboard), lock it and delete it. On the empty stage: paste, add a frame, zoom to
//! fit and present. Export opens beside the menu, on the side with room; the pointer can
//! cross other rows on its way there without closing it.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, canvas, div, point, px,
};

use super::CanvasView;
use super::bar::key;
use crate::t;
use crate::theme;
use crate::ui::{self, Type};
use arakun_canvas::model::Op;
use arakun_canvas::raster;

const MENU_W: f32 = 264.;
const SUB_W: f32 = 236.;
/// How long a "saved" or "copied" line stays over the stage.
const FLASH_FOR: Duration = Duration::from_secs(3);

/// Where each part of the open menu was drawn, for the pointer to be read against.
#[derive(Default)]
struct Boxes {
    menu: Cell<Option<Bounds<Pixels>>>,
    export: Cell<Option<Bounds<Pixels>>>,
    sub: Cell<Option<Bounds<Pixels>>>,
}

pub(super) struct Menu {
    /// Where it opened, in the window.
    at: Point<Pixels>,
    /// The frame it is for, or None on the empty stage.
    frame: Option<String>,
    /// Export's menu is open.
    sub: bool,
    /// Where the pointer last was over the Export row: from there to the submenu's
    /// near edge it may cross other rows.
    aim: Option<Point<Pixels>>,
    boxes: Rc<Boxes>,
}

/// An export's frame name, and the file it wrote or the PNG it made for the clipboard.
type Exported = (String, Option<PathBuf>, Option<Vec<u8>>);

/// What Export makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Export {
    Png(f32),
    Html,
    CopyPng,
}

/// Whether `p` is in the triangle from `from` to the near edge of `target`: the way
/// from a row to the menu beside it.
fn toward(from: Point<Pixels>, target: Bounds<Pixels>, p: Point<Pixels>) -> bool {
    let f = |v: Pixels| v.as_f32();
    let x = if f(target.left()) >= f(from.x) {
        f(target.left())
    } else {
        f(target.right())
    };
    let (a, b, c) = (
        (f(from.x), f(from.y)),
        (x, f(target.top())),
        (x, f(target.bottom())),
    );
    let p = (f(p.x), f(p.y));
    let side = |u: (f32, f32), v: (f32, f32)| (v.0 - u.0) * (p.1 - u.1) - (v.1 - u.1) * (p.0 - u.0);
    let (d1, d2, d3) = (side(a, b), side(b, c), side(c, a));
    let neg = d1 < 0. || d2 < 0. || d3 < 0.;
    let pos = d1 > 0. || d2 > 0. || d3 > 0.;
    !(neg && pos)
}

/// The folder downloads go to: the system's (`XDG_DOWNLOAD_DIR` on Linux, so
/// `~/Descargas` on a Spanish desktop), else `~/Downloads`.
pub(super) fn downloads_dir() -> PathBuf {
    let home = crate::platform::home();
    if cfg!(target_os = "linux") {
        let from_env = std::env::var("XDG_DOWNLOAD_DIR").ok();
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let from_file = std::fs::read_to_string(config.join("user-dirs.dirs")).ok();
        let found = from_env
            .map(|v| expand_home(&v, &home))
            .or_else(|| user_dirs_download(from_file.as_deref()?, &home));
        if let Some(dir) = found.filter(|d| *d != home) {
            return dir;
        }
    }
    home.join("Downloads")
}

fn expand_home(v: &str, home: &Path) -> PathBuf {
    match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    }
}

/// `XDG_DOWNLOAD_DIR` from a `user-dirs.dirs` file.
fn user_dirs_download(text: &str, home: &Path) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let v = line.trim().strip_prefix("XDG_DOWNLOAD_DIR=")?;
        Some(expand_home(v.trim_matches('"'), home))
    })
}

/// `dir` as a person reads it: `~/Descargas`.
fn shown_dir(dir: &Path) -> String {
    let home = crate::platform::home();
    match dir.strip_prefix(&home) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => dir.display().to_string(),
    }
}

/// A file name from a frame's name: no slashes or other characters file systems refuse.
fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let stem = stem.trim().trim_matches('.').to_string();
    if stem.is_empty() {
        "frame".to_string()
    } else {
        stem
    }
}

/// `dir/stem.ext`, or `stem 2.ext` and on when it is taken.
fn free_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} {n}.{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// A frame rendered at `scale` as PNG bytes.
fn png(html: &str, w: u32, h: u32, scale: f32, base: Option<&str>) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;
    let opts = raster::options(base, scale);
    // lienzo is young: a page it chokes on must end in an error, not a crash.
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lienzo::embed::render_html_at(html, w, h, &opts, lienzo::embed::SETTLED)
    }))
    .map_err(|_| "lienzo could not render this frame".to_string())?; // l10n: lienzo's failure, shown as {error}
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            &r.rgba(),
            r.width,
            r.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Draws nothing; tells `f` where its parent was laid out.
fn measure(f: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |b, _, _| f(b), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

impl CanvasView {
    /// A right click at `at` (in the window): the menu for the frame there, or for the
    /// stage.
    pub(super) fn open_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.zoom_menu = false;
        self.device.open = false;
        let Some(b) = self.stage.get() else { return };
        let local = at - b.origin;
        let under = self.frame_at(point(local.x.as_f32(), local.y.as_f32()));
        let frame = under.and_then(|i| Some(self.canvas.as_ref()?.frames.get(i)?.id.clone()));
        if self.elements.frame.is_some() && self.elements.frame != frame {
            self.leave_frame();
        }
        match &frame {
            Some(id) if !self.selection.contains(id) => {
                self.selection = vec![id.clone()];
                self.send_presence(true);
            }
            _ => {}
        }
        self.menu = Some(Menu {
            at,
            frame,
            sub: false,
            aim: None,
            boxes: Rc::default(),
        });
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        let open = self.menu.take().is_some()
            | std::mem::take(&mut self.zoom_menu)
            | std::mem::take(&mut self.device.open);
        if open {
            cx.notify();
        }
    }

    /// The pointer moved to `p` while the menu is open: Export's menu opens over its
    /// row and closes once the pointer leaves for anywhere but the way to it.
    fn menu_pointer(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(m) = &mut self.menu else { return };
        let over = |b: Option<Bounds<Pixels>>| b.is_some_and(|b| b.contains(&p));
        if over(m.boxes.export.get()) {
            m.aim = Some(p);
            if !m.sub {
                m.sub = true;
                cx.notify();
            }
            return;
        }
        if !m.sub || over(m.boxes.sub.get()) {
            return;
        }
        if let (Some(a), Some(sub)) = (m.aim, m.boxes.sub.get())
            && toward(a, sub, p)
        {
            return;
        }
        m.sub = false;
        m.aim = None;
        cx.notify();
    }

    /// Runs a row's action after closing the menu.
    fn act(
        &self,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(move |this, _, window, cx| {
            this.menu = None;
            f(this, window, cx);
            cx.notify();
        })
    }

    /// The open menu over everything, with what closes it.
    pub(super) fn menu_layer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let frame = m.frame.as_ref().and_then(|id| {
            let c = self.canvas.as_ref()?;
            c.frames.iter().find(|f| &f.id == id).cloned()
        });
        let editable = self.remote.is_some();
        let boxes = m.boxes.clone();
        let mut panel = ui::menu_panel("canvas-menu", MENU_W)
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                this.menu_pointer(e.position, cx);
            }))
            .child(measure({
                let boxes = boxes.clone();
                move |b| boxes.menu.set(Some(b))
            }));
        let row =
            |id: &'static str, icon: &str, label: SharedString, keys: Option<&str>, on: bool| {
                ui::menu_item(id, icon, label, false, on).when_some(keys, |d, k| d.child(key(k)))
            };
        match &frame {
            Some(f) => {
                let id = f.id.clone();
                let locked = f.locked;
                panel = panel
                    // The heading is set in capitals, so it names the kind of thing, not
                    // the frame: a name someone typed would come out changed.
                    .child(ui::menu_heading(&t!("canvas-menu-frame-heading")))
                    .when(editable, |d| {
                        d.child(
                            row(
                                "canvas-menu-ask",
                                "sparkles",
                                t!("canvas-menu-ask"),
                                Some("A"),
                                true,
                            )
                            // action: none, fills this view's request field.
                            .on_click(self.act(|this, _, cx| this.focus_ask(cx), cx)),
                        )
                        .child(ui::menu_divider())
                    })
                    .child(
                        row(
                            "canvas-menu-copy",
                            "copy01",
                            t!("canvas-menu-copy"),
                            Some("Ctrl+C"),
                            true,
                        )
                        // action: none, copies this view's selected frames.
                        .on_click(self.act(|this, _, cx| this.copy_selected(cx), cx)),
                    )
                    .when(editable, |d| {
                        d.child(
                            row(
                                "canvas-menu-duplicate",
                                "copy01",
                                t!("canvas-menu-duplicate"),
                                Some("Ctrl+D"),
                                true,
                            )
                            // action: none, changes this view's selected frame.
                            .on_click(self.act(|this, _, cx| this.duplicate_selected(cx), cx)),
                        )
                        .child(
                            row(
                                "canvas-menu-rename",
                                "pencil-edit01",
                                t!("canvas-menu-rename"),
                                Some("F2"),
                                true,
                            )
                            // action: none, changes this view's selected frame.
                            .on_click(self.act(|this, _, cx| this.rename_selected(cx), cx)),
                        )
                        .child(
                            row(
                                "canvas-menu-past",
                                "clock01",
                                t!("canvas-past-open"),
                                None,
                                true,
                            )
                            // action: none, shows the history of this view's frames.
                            .on_click(self.act(|this, _, cx| this.open_past(cx), cx)),
                        )
                    })
                    .child(ui::menu_divider())
                    .child(
                        row(
                            "canvas-menu-present",
                            "play",
                            t!("canvas-menu-present-here"),
                            Some("Shift+Space"),
                            true,
                        )
                        // action: none, presents the canvas of this view.
                        .on_click(self.act(|this, window, cx| this.start_present(window, cx), cx)),
                    )
                    .child({
                        let id = id.clone();
                        row(
                            "canvas-menu-copy-id",
                            "link01",
                            t!("canvas-menu-copy-id"),
                            None,
                            true,
                        )
                        // action: none, copies the id of this view's selected frame.
                        .on_click(self.act(
                            move |this, _, cx| {
                                cx.write_clipboard(
                                    gpui::ClipboardKind::Standard,
                                    ClipboardItem::new_string(id.clone()),
                                );
                                this.flash(
                                    t!("canvas-menu-copied-id", id = id.as_str()).into(),
                                    cx,
                                );
                            },
                            cx,
                        ))
                    })
                    .child(
                        ui::menu_item(
                            "canvas-menu-export",
                            "download04",
                            t!("canvas-menu-export"),
                            false,
                            true,
                        )
                        .relative()
                        .aria_expanded(m.sub)
                        .when(m.sub, |d| {
                            d.bg(theme::selection_hover())
                                .rounded(ui::menu_row_radius())
                        })
                        .child(ui::icon("arrow-right01", 12.).text_color(theme::text_faint()))
                        .child(measure({
                            let boxes = boxes.clone();
                            move |b| boxes.export.set(Some(b))
                        }))
                        // action: none, opens a submenu of this view's menu.
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = &mut this.menu {
                                m.sub = !m.sub;
                            }
                            cx.notify();
                        })),
                    )
                    .when(editable, |d| {
                        let lock_id = id.clone();
                        d.child(ui::menu_divider())
                            .child(
                                row(
                                    "canvas-menu-lock",
                                    "square-lock02",
                                    if locked {
                                        t!("canvas-menu-unlock")
                                    } else {
                                        t!("canvas-menu-lock")
                                    },
                                    None,
                                    true,
                                )
                                // action: none, changes this view's selected frame.
                                .on_click(self.act(
                                    move |this, _, cx| {
                                        this.commit(
                                            vec![Op::Lock {
                                                frame: lock_id.clone(),
                                                locked: !locked,
                                            }],
                                            cx,
                                        );
                                    },
                                    cx,
                                )),
                            )
                            .child(
                                ui::menu_item(
                                    "canvas-menu-delete",
                                    "delete02",
                                    t!("canvas-menu-delete"),
                                    true,
                                    !locked,
                                )
                                .child(key("Delete"))
                                .when(!locked, |d| {
                                    // action: none, changes this view's selected frame.
                                    d.on_click(self.act(|this, _, cx| this.delete_selected(cx), cx))
                                }),
                            )
                    });
            }
            None => {
                let any = self.canvas.as_ref().is_some_and(|c| !c.frames.is_empty());
                panel = panel
                    .when(editable, |d| {
                        d.child(
                            row(
                                "canvas-menu-paste",
                                "file-add",
                                t!("canvas-menu-paste"),
                                Some("Ctrl+V"),
                                true,
                            )
                            // action: none, pastes into the canvas of this view.
                            .on_click(self.act(|this, _, cx| this.paste(cx), cx)),
                        )
                        .child(
                            row(
                                "canvas-menu-add",
                                "add-square",
                                t!("canvas-menu-add-frame"),
                                Some("N"),
                                true,
                            )
                            // action: none, adds a frame to the canvas of this view.
                            .on_click(self.act(|this, _, cx| this.new_frame(None, cx), cx)),
                        )
                        .child(ui::menu_divider())
                    })
                    .child(
                        row(
                            "canvas-menu-fit",
                            "fit-to-screen",
                            t!("canvas-view-zoom-fit"),
                            Some("Shift+1"),
                            true,
                        )
                        // action: none, moves the camera of this view.
                        .on_click(self.act(|this, _, cx| this.fit(cx), cx)),
                    )
                    .child(
                        row(
                            "canvas-menu-present",
                            "play",
                            t!("canvas-view-present-label"),
                            Some("Shift+Space"),
                            any,
                        )
                        .when(any, |d| {
                            // action: none, presents the canvas of this view.
                            d.on_click(
                                self.act(|this, window, cx| this.start_present(window, cx), cx),
                            )
                        }),
                    );
            }
        }
        let sub = m.sub.then(|| self.export_menu(m, window, cx)).flatten();
        Some(
            div()
                .id("canvas-menu-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                    this.menu_pointer(e.position, cx);
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close_menu(cx)),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(|this, _, _, cx| this.close_menu(cx)),
                )
                // a right click elsewhere opens the menu there
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                        this.open_menu(e.position, cx);
                    }),
                )
                .child(gpui::deferred(
                    gpui::anchored()
                        .position(m.at)
                        .snap_to_window_with_margin(px(8.))
                        .child(ui::motion::enter(
                            div().child(panel),
                            (
                                "canvas-menu-in",
                                ((m.at.x.as_f32() as usize) << 16) ^ m.at.y.as_f32() as usize,
                            ),
                            ui::motion::From::Above,
                            4.,
                            ui::motion::FAST,
                        )),
                ))
                .children(sub)
                .into_any_element(),
        )
    }

    /// Export's menu, beside the main one on the side with room.
    fn export_menu(
        &self,
        m: &Menu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (menu, row) = (m.boxes.menu.get()?, m.boxes.export.get()?);
        let room = window.viewport_size().width.as_f32() - 8.;
        let right = menu.right().as_f32() + 4. + SUB_W <= room;
        let (x, anchor) = if right {
            (menu.right() + px(4.), gpui::Anchor::TopLeft)
        } else {
            (menu.left() - px(4.), gpui::Anchor::TopRight)
        };
        let boxes = m.boxes.clone();
        let panel = ui::menu_panel("canvas-menu-export-as", SUB_W)
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                this.menu_pointer(e.position, cx);
            }))
            .child(measure(move |b| boxes.sub.set(Some(b))))
            .child(ui::menu_heading(&t!("canvas-menu-export-as")))
            .child(self.export_item(
                "canvas-export-png1",
                "image01",
                t!("canvas-menu-export-png", scale = 1),
                Export::Png(1.),
                cx,
            ))
            .child(self.export_item(
                "canvas-export-png2",
                "image01",
                t!("canvas-menu-export-png", scale = 2),
                Export::Png(2.),
                cx,
            ))
            .child(self.export_item(
                "canvas-export-html",
                "file-code",
                t!("canvas-menu-export-html"),
                Export::Html,
                cx,
            ))
            .child(ui::menu_divider())
            .child(self.export_item(
                "canvas-export-copy",
                "copy01",
                t!("canvas-menu-copy-png"),
                Export::CopyPng,
                cx,
            ))
            .child(div().p(ui::sp(8.)).child(ui::text(
                Type::Caption,
                theme::text_faint(),
                t!("canvas-menu-saved-to", dir = shown_dir(&downloads_dir())),
            )));
        Some(
            gpui::deferred(
                gpui::anchored()
                    .position(point(x, row.top() - px(5.)))
                    .anchor(anchor)
                    .snap_to_window_with_margin(px(8.))
                    .child(panel),
            )
            .into_any_element(),
        )
    }

    fn export_item(
        &self,
        id: &'static str,
        icon: &str,
        label: SharedString,
        what: Export,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        ui::menu_item(id, icon, label, false, true)
            // action: none, saves this view's selected frame.
            .on_click(self.act(move |this, _, cx| this.export_selected(what, cx), cx))
    }

    /// A short line over the stage that something was saved or copied.
    pub(super) fn flash(&mut self, text: String, cx: &mut Context<Self>) {
        self.flash = Some((text, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH_FOR).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// The flash line, above the bottom bar, while it is up.
    pub(super) fn flash_line(&mut self) -> Option<AnyElement> {
        let (text, at) = self.flash.as_ref()?;
        if at.elapsed() >= FLASH_FOR {
            self.flash = None;
            return None;
        }
        let (left, right) = self.bar_inset();
        Some(
            div()
                .absolute()
                .left(px(left))
                .right(px(right))
                .bottom(ui::sp(12. + ui::TOOLBAR_H + 8.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .p(ui::sp(8.))
                        .rounded(ui::rad(ui::RADIUS_LG))
                        .bg(theme::raised())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .child(ui::text(Type::Caption, theme::text_muted(), text.clone())),
                )
                .into_any_element(),
        )
    }

    /// Ctrl+C: the selected frame's HTML on the clipboard, which Ctrl+V pastes as a new
    /// frame.
    pub(super) fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        if ids.len() != 1 {
            return;
        }
        if self.remote.is_some() {
            self.with_sources(ids, Self::copy_now, cx);
        } else {
            self.copy_now(ids, cx);
        }
    }

    fn copy_now(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some((html, name, ..)) = ids.first().and_then(|id| self.frame_html(id)) else {
            return;
        };
        cx.write_clipboard(
            gpui::ClipboardKind::Standard,
            ClipboardItem::new_string(html),
        );
        self.flash(t!("canvas-menu-copied", name = name.as_str()).into(), cx);
    }

    /// Frame `id`'s HTML, name, size and base URL, when it is here.
    fn frame_html(&self, id: &str) -> Option<(String, String, u32, u32, Option<String>)> {
        let c = self.canvas.as_ref()?;
        let f = c.frames.iter().find(|f| f.id == id)?;
        let html = f.loaded.then(|| f.html.clone())?;
        let base = f.base_url.clone().or_else(|| c.base_url.clone());
        Some((html.to_string(), f.name.clone(), f.w, f.h, base))
    }

    /// Exports the selected frame.
    fn export_selected(&mut self, what: Export, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        if ids.len() != 1 {
            return;
        }
        self.export = Some(what);
        if self.remote.is_some() {
            self.with_sources(ids, Self::export_now, cx);
        } else {
            self.export_now(ids, cx);
        }
    }

    fn export_now(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some(what) = self.export.take() else {
            return;
        };
        let Some((html, name, w, h, base)) = ids.first().and_then(|id| self.frame_html(id)) else {
            return;
        };
        let dir = downloads_dir();
        let task = cx.background_executor().spawn(async move {
            let stem = file_stem(&name);
            match what {
                Export::Html => {
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let path = free_path(&dir, &stem, "html");
                    std::fs::write(&path, html.as_bytes()).map_err(|e| e.to_string())?;
                    Ok((name, Some(path), None))
                }
                Export::Png(scale) => {
                    let bytes = png(&html, w, h, scale, base.as_deref())?;
                    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    let path = free_path(&dir, &format!("{stem}@{scale}x"), "png");
                    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
                    Ok((name, Some(path), None))
                }
                Export::CopyPng => {
                    let bytes = png(&html, w, h, 2., base.as_deref())?;
                    Ok((name, None, Some(bytes)))
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let res: Result<Exported, String> = task.await;
            let _ = this.update(cx, |v, cx| match res {
                Ok((_, Some(path), _)) => {
                    let file = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let dir = path.parent().map(shown_dir).unwrap_or_default();
                    v.flash(t!("canvas-menu-saved", file = file, dir = dir).into(), cx);
                }
                Ok((name, None, Some(bytes))) => {
                    let image = gpui::Image::from_bytes(gpui::ImageFormat::PNG, bytes);
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        ClipboardItem::new_image(&image),
                    );
                    v.flash(
                        t!("canvas-menu-copied-png", name = name.as_str()).into(),
                        cx,
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    v.notice = Some(t!("canvas-menu-export-failed", error = e).into());
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn the_way_to_the_submenu_keeps_it_open() {
        let sub = Bounds::new(point(px(300.), px(100.)), size(px(200.), px(240.)));
        let from = point(px(250.), px(150.));
        // straight across and slanting down to its bottom corner
        assert!(toward(from, sub, point(px(280.), px(150.))));
        assert!(toward(from, sub, point(px(290.), px(300.))));
        // straight down the menu, away from it
        assert!(!toward(from, sub, point(px(252.), px(200.))));
        assert!(!toward(from, sub, point(px(200.), px(150.))));
        // flipped to the left of the menu
        let left = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(240.)));
        assert!(toward(from, left, point(px(220.), px(160.))));
        assert!(!toward(from, left, point(px(260.), px(160.))));
    }

    #[test]
    fn downloads_follow_the_desktop_language() {
        let home = Path::new("/home/k");
        let dirs = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\nXDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\n";
        assert_eq!(
            user_dirs_download(dirs, home),
            Some(PathBuf::from("/home/k/Descargas"))
        );
        assert_eq!(
            user_dirs_download("XDG_DOWNLOAD_DIR=\"/data/dl\"", home),
            Some(PathBuf::from("/data/dl"))
        );
        assert_eq!(user_dirs_download("", home), None);
    }

    #[test]
    fn file_names_drop_what_file_systems_refuse() {
        assert_eq!(file_stem("Landing · inicio"), "Landing · inicio");
        assert_eq!(file_stem("a/b: c?"), "a-b- c-");
        assert_eq!(file_stem("  ..  "), "frame");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("canvas-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "a", "png"), dir.join("a.png"));
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a", "png"), dir.join("a 2.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
