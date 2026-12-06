//! The project icon editor: show the project's favicon or an image picked
//! for it, or draw the 8×8 pixel-art icon by hand, draw a new one at random,
//! start from one of the classic drawings, and pick its color. The pixel art
//! is also what shows when the image can't load.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::{Modal, Shell};
use crate::model;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type};

/// One pixel of the editor's grid, in pixels.
const CELL: f32 = 26.;

pub enum IconEvent {
    Save {
        icon: u64,
        logo: u32,
        /// The picked image, already copied into `paths::PROJECT_ICONS`.
        image: Option<PathBuf>,
        /// The pixel art was chosen over the folder's favicon.
        pixel: bool,
    },
    Dismissed,
}

/// What the icon shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Pixel,
    Favicon,
    Image,
}

pub struct IconEditor {
    name: SharedString,
    icon: u64,
    logo: u32,
    /// What the path gives this project, for Reset.
    drawn: u64,
    /// Edits also land on the other half, so the icon stays symmetric.
    mirror: bool,
    /// While the button is held on the grid: whether the drag lights pixels
    /// or clears them, set by the first pixel it pressed.
    painting: Option<bool>,
    /// Advances on each Shuffle, so every press gives a new icon.
    shuffles: u64,
    source: Source,
    favicon: Option<PathBuf>,
    /// The last image picked, kept while another choice is on.
    image: Option<PathBuf>,
    /// The last file picked could not be used.
    choose_failed: bool,
    focus: FocusHandle,
}

/// The project's icon as the editor opens it.
struct Current {
    name: SharedString,
    icon: u64,
    logo: u32,
    image: Option<PathBuf>,
    pixel: bool,
    favicon: Option<PathBuf>,
}

impl EventEmitter<IconEvent> for IconEditor {}

impl IconEditor {
    fn new(current: Current, drawn: u64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Current {
            name,
            icon,
            logo,
            image,
            pixel,
            favicon,
        } = current;
        let source = match (&image, &favicon) {
            (Some(_), _) => Source::Image,
            (None, Some(_)) if !pixel => Source::Favicon,
            _ => Source::Pixel,
        };
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Mirror stays on only for an icon that is already symmetric.
        let mirror = (0..8).all(|y| {
            let row = (icon >> (y * 8)) as u8;
            row == row.reverse_bits()
        });
        Self {
            name,
            icon,
            logo,
            drawn,
            mirror,
            painting: None,
            shuffles: 0,
            source,
            favicon,
            image,
            choose_failed: false,
            focus,
        }
    }

    /// The image the icon shows, if it shows one.
    fn file(&self) -> Option<&Path> {
        match self.source {
            Source::Pixel => None,
            Source::Favicon => self.favicon.as_deref(),
            Source::Image => self.image.as_deref(),
        }
    }

    /// Editing the drawing means the drawing is what should show.
    fn draw(&mut self) {
        self.source = Source::Pixel;
    }

    /// The system's file dialog; the image picked is copied in and shown.
    fn choose_image(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("project-icon-choose-prompt")),
        });
        cx.spawn(async move |this, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            let Some(from) = picked.and_then(|p| p.into_iter().next()) else {
                return;
            };
            let dir = crate::paths::store(crate::paths::PROJECT_ICONS);
            let stored = cx
                .background_spawn(async move { model::store_icon_image(&from, &dir) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match stored {
                    Ok(path) => {
                        this.image = Some(path);
                        this.source = Source::Image;
                        this.choose_failed = false;
                    }
                    Err(_) => this.choose_failed = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set(&mut self, i: usize, on: bool, cx: &mut Context<Self>) {
        self.draw();
        let (x, y) = (i % 8, i / 8);
        let mut cells = vec![i];
        if self.mirror {
            cells.push(y * 8 + 7 - x);
        }
        for c in cells {
            if on {
                self.icon |= 1 << c;
            } else {
                self.icon &= !(1 << c);
            }
        }
        cx.notify();
    }

    fn shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffles += 1;
        let seed = model::unix_now()
            .wrapping_mul(0x9e3779b97f4a7c15)
            .wrapping_add(self.shuffles)
            ^ self.icon;
        self.icon = model::icon_from_seed(seed);
        self.mirror = true;
        self.draw();
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        // An empty icon can't be saved; Enter on it keeps the draft open.
        if self.icon == 0 {
            return;
        }
        let source = self.source;
        cx.emit(IconEvent::Save {
            icon: self.icon,
            logo: self.logo,
            image: self.image.clone().filter(|_| source == Source::Image),
            // Without a favicon there was nothing to choose the drawing over.
            pixel: source == Source::Pixel && self.favicon.is_some(),
        });
    }

    /// The choice of what the icon shows, and the button to pick an image.
    fn render_source(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let options = [
            (
                Source::Pixel,
                "icon-show-pixel",
                t!("project-icon-pixel"),
                true,
            ),
            (
                Source::Favicon,
                "icon-show-favicon",
                t!("project-icon-favicon"),
                self.favicon.is_some(),
            ),
            (
                Source::Image,
                "icon-show-image",
                t!("project-icon-image"),
                self.image.is_some(),
            ),
        ];
        let mut choice = ui::segmented().self_start();
        for (source, id, label, offered) in options {
            if !offered {
                continue;
            }
            choice = choice.child(
                // action: none, a choice in this dialog's draft.
                ui::segment(id, None, label, self.source == source).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.source = source;
                        cx.notify();
                    },
                )),
            );
        }
        let note: Option<(Hsla, String)> = if self.choose_failed {
            Some((
                theme::error().into(),
                t!("project-icon-choose-failed").into(),
            ))
        } else if self.source != Source::Pixel {
            Some((theme::text_subtle(), t!("project-icon-fallback").into()))
        } else {
            None
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .child(ui::overline(&t!("project-icon-show")))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(ui::sp(8.))
                    .child(choice)
                    .child(
                        ui::button(
                            "icon-choose",
                            t!("project-icon-choose"),
                            ButtonKind::Outline,
                            true,
                        )
                        // action: none, fills this dialog's draft from a file.
                        .on_click(cx.listener(|this, _, _, cx| this.choose_image(cx))),
                    ),
            )
            .children(note.map(|(color, text)| ui::text(Type::Caption, color, text)))
    }

    fn render_grid(&self, color: Hsla, cx: &mut Context<Self>) -> impl IntoElement {
        let mut grid = div().flex().flex_col().gap(ui::sp(2.));
        for y in 0..8 {
            let mut row = div().flex().gap(ui::sp(2.));
            for x in 0..8 {
                let i = y * 8 + x;
                let lit = self.icon & (1 << i) != 0;
                row = row.child(
                    div()
                        .id(("icon-cell", i))
                        .size(px(CELL))
                        .rounded(ui::rad(3.))
                        .cursor_pointer()
                        .bg(if lit { color } else { theme::fill_hover() })
                        .when(!lit, |d| d.hover(|s| s.bg(theme::fill_selected())))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                let on = this.icon & (1 << i) == 0;
                                this.painting = Some(on);
                                this.set(i, on, cx);
                            }),
                        )
                        .on_mouse_move(cx.listener(
                            move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                                if ev.pressed_button != Some(MouseButton::Left) {
                                    this.painting = None;
                                    return;
                                }
                                if let Some(on) = this.painting
                                    && (this.icon & (1 << i) != 0) != on
                                {
                                    this.set(i, on, cx);
                                }
                            },
                        )),
                );
            }
            grid = grid.child(row);
        }
        grid
    }
}

impl Focusable for IconEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for IconEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color: Hsla = gpui::rgb(self.logo).into();
        let side = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ui::sp(16.))
            // How it looks in the sidebar.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(6.))
                    .child(ui::overline(&t!("project-icon-preview")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .h(px(32.))
                            .px(ui::sp(8.))
                            .rounded(ui::rad(ui::RADIUS))
                            .bg(theme::selection_strong())
                            .child(ui::project_badge(self.file(), self.icon, 1.5, color))
                            .child(
                                ui::text(Type::Body, theme::content(), self.name.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(ui::sp(12.))
                            .pt(ui::sp(4.))
                            .child(ui::project_badge(self.file(), self.icon, 4., color))
                            .child(ui::project_badge(self.file(), self.icon, 2., color))
                            .child(ui::project_badge(self.file(), self.icon, 1., color)),
                    ),
            )
            .child(self.render_source(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(6.))
                    .child(ui::overline(&t!("project-icon-color")))
                    .child(div().flex().flex_wrap().gap(ui::sp(6.)).children(
                        model::LOGO_COLORS.iter().enumerate().map(|(n, &c)| {
                            ui::swatch(
                                ("icon-color", n),
                                format!("#{c:06x}"),
                                gpui::rgb(c),
                                c == self.logo,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.logo = c;
                                    cx.notify();
                                },
                            ))
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(6.))
                    .child(ui::overline(&t!("project-icon-start-from")))
                    .child(div().flex().flex_wrap().gap(ui::sp(4.)).children(
                        ui::PROJECT_ART.iter().enumerate().map(|(n, rows)| {
                            let bits = ui::rows_to_bits(rows);
                            div()
                                .id(("icon-preset", n))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(ui::INPUT_H))
                                .rounded(ui::rad(ui::RADIUS))
                                .cursor_pointer()
                                .map(ui::focusable)
                                .border_1()
                                .border_color(theme::border())
                                .hover(|s| s.bg(theme::fill_hover()))
                                .child(ui::project_icon(bits, 2., theme::text_muted()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.icon = bits;
                                    this.mirror = false;
                                    this.draw();
                                    cx.notify();
                                }))
                        }),
                    )),
            )
            .child(
                ui::switch_row("icon-mirror", &t!("project-icon-mirror"), self.mirror).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.mirror = !this.mirror;
                        cx.notify();
                    }),
                ),
            );

        ui::modal_panel("project-icon", 540., t!("project-icon-title"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => cx.emit(IconEvent::Dismissed),
                    "enter" => this.save(cx),
                    _ => {}
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.painting = None),
            )
            .child(ui::modal_header(
                t!("project-icon-title"),
                None,
                ui::close_button("project-icon-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(IconEvent::Dismissed))),
            ))
            .child(
                div()
                    .flex()
                    .gap(ui::sp(24.))
                    .p(ui::sp(16.))
                    // Dimmed while an image shows: the drawing is only its fallback.
                    .child(
                        div()
                            .when(self.source != Source::Pixel, |d| d.opacity(0.5))
                            .child(self.render_grid(color, cx)),
                    )
                    .child(side),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .px(ui::sp(16.))
                    .pb(ui::sp(16.))
                    .child(
                        ui::button_with(
                            "icon-shuffle",
                            Some("refresh01"),
                            t!("project-icon-shuffle"),
                            ButtonKind::Outline,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.shuffle(cx))),
                    )
                    .child(
                        ui::button(
                            "icon-clear",
                            t!("project-icon-clear"),
                            ButtonKind::Ghost,
                            self.icon != 0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.icon = 0;
                            this.draw();
                            cx.notify();
                        })),
                    )
                    .child(
                        ui::button(
                            "icon-reset",
                            t!("project-icon-reset"),
                            ButtonKind::Ghost,
                            self.icon != self.drawn,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.icon = this.drawn;
                            this.mirror = true;
                            this.draw();
                            cx.notify();
                        })),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::button(
                            "icon-cancel",
                            t!("project-icon-cancel"),
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(IconEvent::Dismissed))),
                    )
                    .child(
                        ui::button(
                            "icon-save",
                            t!("project-icon-save"),
                            ButtonKind::Primary,
                            self.icon != 0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}

impl Shell {
    pub(super) fn open_icon_editor(
        &mut self,
        pi: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let Some(p) = self.projects.get(pi) else {
            return;
        };
        let path = p.path.clone();
        let current = Current {
            name: p.name.clone(),
            icon: p.icon,
            logo: p.logo,
            image: p.icon_image.clone(),
            pixel: p.icon_pixel,
            // Looked up again: it may have been added since the project loaded.
            favicon: model::find_favicon(&path),
        };
        let drawn = model::logo_for(&path).1;
        let dialog = cx.new(|cx| IconEditor::new(current, drawn, window, cx));
        let sub = cx.subscribe_in(
            &dialog,
            window,
            move |this, _, ev: &IconEvent, window, cx| {
                if let IconEvent::Save {
                    icon,
                    logo,
                    image,
                    pixel,
                } = ev
                && *icon != 0
                // The list may have changed under the dialog; find it again.
                && let Some(p) = this.projects.iter_mut().find(|p| p.path == path)
                {
                    p.icon = *icon;
                    p.logo = *logo;
                    p.icon_image = image.clone();
                    p.icon_pixel = *pixel;
                    p.favicon = model::find_favicon(&p.path);
                    this.save(cx);
                }
                this.close_modal(window, cx);
            },
        );
        self.modal = Some((Modal::Session(dialog.into()), sub));
        cx.notify();
    }
}
