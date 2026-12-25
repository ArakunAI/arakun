//! The panel that floats on the left of the stage: the canvas's name and whether it is
//! live, a search over the frames, the pages, and the page's frames in the order
//! present shows them. With a frame entered it holds the frame's layers instead.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, img, px,
};

use super::CanvasView;
use crate::input::{InputEvent, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};
use arakun_canvas::live;
use arakun_canvas::raster::Raster;

/// The panel's width, and how far it and the bottom bar float from the sheet's edges.
pub(super) const PANEL_W: f32 = 248.;
pub(super) const EDGE: f32 = 8.;
/// The right panel's width with an element's fields or a frame's HTML in it.
const FIELDS_W: f32 = 340.;
/// A frame's picture in the list.
const THUMB: (f32, f32) = (28., 20.);
/// The panel's padding, on all four sides.
pub(super) const PAD: f32 = 8.;

#[derive(Default)]
pub(super) struct Side {
    search: Option<Entity<TextInput>>,
    /// What the search holds, lower case.
    query: String,
    _sub: Option<gpui::Subscription>,
}

/// The surface a panel floats over the stage on.
fn surface(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .rounded(ui::rad(ui::RADIUS_LG))
        .bg(theme::raised())
        .border_1()
        .border_color(theme::border_subtle())
        .occlude()
}

/// The panel on the left, over the stage's whole height.
fn float_panel(content: impl IntoElement) -> gpui::Stateful<gpui::Div> {
    surface("canvas-side")
        .absolute()
        .top(ui::sp(EDGE))
        .left(ui::sp(EDGE))
        .bottom(ui::sp(EDGE))
        .w(px(PANEL_W))
        .p(ui::sp(PAD))
        .overflow_hidden()
        .child(content)
}

/// The panel on the right, by what it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Right {
    /// The selected frames: as tall as what it says about them.
    Frames,
    /// An element's fields or a frame's HTML: the stage's whole height.
    Fields,
}

impl Right {
    /// What it covers of the stage's right side.
    pub(super) fn inset(self) -> f32 {
        EDGE + self.width()
    }

    fn width(self) -> f32 {
        match self {
            Right::Frames => PANEL_W,
            Right::Fields => FIELDS_W,
        }
    }
}

/// The panel on the right, over the stage. Its content scrolls when it is taller than
/// the stage.
pub(super) fn right_panel(id: &'static str, kind: Right, content: impl IntoElement) -> gpui::Div {
    // a strip as tall as the stage that takes no clicks: the panel in it hugs its content
    // and still can't outgrow it
    div()
        .absolute()
        .top(ui::sp(EDGE))
        .right(ui::sp(EDGE))
        .bottom(ui::sp(EDGE))
        .w(px(kind.width()))
        .flex()
        .flex_col()
        .child(
            surface(id)
                .min_h_0()
                .when(kind == Right::Fields, |d| d.flex_1())
                .overflow_y_scroll()
                .child(content),
        )
}

/// Whether a frame named `name` matches the search `query` (lower case).
pub(super) fn matches(name: &str, query: &str) -> bool {
    query.is_empty() || name.to_lowercase().contains(query)
}

/// Frame `i`'s picture: the top of its smallest render, or an empty box before it has
/// one.
fn thumb(raster: Option<&Arc<Raster>>) -> AnyElement {
    let frame = div()
        .flex()
        .flex_none()
        .justify_center()
        .w(px(THUMB.0))
        .h(px(THUMB.1))
        .rounded(ui::rad(ui::RADIUS_SM))
        .overflow_hidden()
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::fill_raised());
    let tile = raster
        .and_then(|r| r.levels.last())
        .filter(|l| l.tiles.len() == 1)
        .map(|l| l.tiles[0].clone());
    let Some(tile) = tile else {
        return frame.into_any_element();
    };
    let aspect = tile.outer.h as f32 / tile.outer.w.max(1) as f32;
    // a tall frame shows its top across the width; a wide one its middle, full height
    let (w, h) = if aspect >= THUMB.1 / THUMB.0 {
        (THUMB.0, THUMB.0 * aspect)
    } else {
        (THUMB.1 / aspect, THUMB.1)
    };
    frame
        .child(img(tile.image).flex_none().w(px(w)).h(px(h)))
        .into_any_element()
}

impl CanvasView {
    fn ensure_search(&mut self, cx: &mut Context<Self>) -> Entity<TextInput> {
        if let Some(s) = &self.side.search {
            return s.clone();
        }
        let input = cx.new(|cx| TextInput::new(t!("canvas-view-search-frames"), cx));
        let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
            match ev {
                InputEvent::Changed => {
                    this.side.query = input.read(cx).text().trim().to_lowercase();
                }
                InputEvent::Cancel => {
                    input.update(cx, |i, cx| i.clear(cx));
                    this.side.query.clear();
                }
                _ => return,
            }
            cx.notify();
        });
        self.side.search = Some(input.clone());
        self.side._sub = Some(sub);
        input
    }

    /// The panel on the left, floating over the stage, unless it is hidden.
    pub(super) fn side_panel(
        &mut self,
        order: &[usize],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.chrome.hidden || self.chrome.left_hidden {
            return None;
        }
        if let Some(layers) = self.layers_panel(cx) {
            return Some(float_panel(layers).into_any_element());
        }
        self.canvas.as_ref()?;
        let search = self.ensure_search(cx);
        Some(
            float_panel(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(12.))
                    .size_full()
                    .child(self.side_header(cx))
                    .child(
                        ui::field()
                            .flex_none()
                            .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
                            .bg(theme::fill_raised())
                            .border_color(theme::border_subtle())
                            .child(ui::icon("search01", 14.).text_color(theme::text_faint()))
                            .child(div().flex_1().min_w_0().child(search)),
                    )
                    .children(self.pages_section(cx))
                    .child(self.frames_section(order, cx)),
            )
            .into_any_element(),
        )
    }

    /// The canvas's name, its state, and the buttons that leave it or hide the panel.
    fn side_header(&self, cx: &mut Context<Self>) -> gpui::Div {
        let title = match (&self.doc, &self.canvas) {
            (Some(d), _) => d.name.clone(),
            (None, Some(c)) => c.name.clone(),
            (None, None) => String::new(),
        };
        let state = match &self.remote {
            Some(r) => {
                let live = matches!(r.status, live::Status::Connected);
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(6.))
                    .min_w_0()
                    .child(div().flex_none().size(px(6.)).rounded_full().bg(if live {
                        theme::active()
                    } else {
                        theme::text_faint()
                    }))
                    .child(
                        ui::text(Type::Caption, theme::text_subtle(), r.status_line())
                            .min_w_0()
                            .truncate(),
                    )
            }
            None => div().min_w_0().child(
                ui::text(
                    Type::Mono,
                    theme::text_faint(),
                    self.doc
                        .as_ref()
                        .map(|d| d.source.clone())
                        .unwrap_or_default(),
                )
                .truncate(),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .pl(ui::sp(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(4.))
                    .child(
                        ui::text(Type::Heading, theme::text(), title)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(self.remote.is_none(), |d| {
                        d.child(
                            ui::icon_button("canvas-open", "folder01", 14., t!("canvas-view-open"))
                                // action: none, opens the picker of canvases in this view.
                                .on_click(cx.listener(|this, _, _, cx| this.open_dialog(cx))),
                        )
                    })
                    .when(self.doc.is_some(), |d| {
                        d.child(
                            ui::icon_button("canvas-home", "home01", 14., t!("canvas-view-home"))
                                // action: none, shows the list of canvases in this view.
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.go_home(cx);
                                    this.focus(window, cx);
                                })),
                        )
                    })
                    .child(self.left_panel_button(cx)),
            )
            .child(state)
    }

    /// Pages: one row each, the one on the stage highlighted. None with one page that
    /// can't be edited.
    fn pages_section(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let editable = self.remote.is_some();
        let doc = self
            .doc
            .as_ref()
            .filter(|d| d.pages.len() > 1 || editable)?;
        let mut list = div()
            .id("canvas-pages")
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .max_h(px(ui::MENU_ROW_H * 6.))
            .overflow_y_scroll();
        for (i, page) in doc.pages.iter().enumerate() {
            let on = i == self.page;
            let name: SharedString = page.name.clone().into();
            if let Some(input) = self.page_rename_input(&page.id) {
                list = list.child(
                    ui::field()
                        .h(px(ui::MENU_ROW_H))
                        .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
                        .child(input),
                );
                continue;
            }
            let pid = page.id.clone();
            list = list.child(
                div()
                    .id(("canvas-page", i))
                    .map(|d| ui::labelled(d, gpui::Role::Tab, name.clone()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(ui::MENU_ROW_H))
                    .px(ui::sp(8.))
                    .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::fill_selected()))
                    .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
                    .child(
                        ui::text(
                            Type::Label,
                            if on {
                                theme::content()
                            } else {
                                theme::text_subtle()
                            },
                            name,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        page.frames.len().to_string(),
                    ))
                    // action: none, changes the pages of the canvas in this view.
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        this.set_page(i);
                        if ev.click_count() >= 2 && this.remote.is_some() {
                            this.start_page_rename(pid.clone(), cx);
                        } else {
                            this.focus(window, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        let mut heading = div()
            .flex()
            .items_center()
            .gap(ui::sp(2.))
            .h(px(ui::ICON_BUTTON))
            .pl(ui::sp(8.))
            .child(ui::overline(&t!("canvas-view-pages-title")))
            .child(div().flex_1());
        if let Some(p) = doc.pages.get(self.page).filter(|_| editable) {
            let (a, b, c, d) = (p.id.clone(), p.id.clone(), p.id.clone(), p.id.clone());
            let empty = p.frames.is_empty() && doc.pages.len() > 1;
            heading = heading
                .child(
                    ui::icon_button(
                        "canvas-page-rename",
                        "pencil-edit01",
                        12.,
                        t!("canvas-view-page-rename"),
                    )
                    // action: none, changes the pages of the canvas in this view.
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.start_page_rename(a.clone(), cx)),
                    ),
                )
                .child(
                    ui::icon_button(
                        "canvas-page-up",
                        "arrow-up01",
                        12.,
                        t!("canvas-view-page-up"),
                    )
                    // action: none, changes the pages of the canvas in this view.
                    .on_click(cx.listener(move |this, _, _, cx| this.move_page(&b, -1, cx))),
                )
                .child(
                    ui::icon_button(
                        "canvas-page-down",
                        "arrow-down01",
                        12.,
                        t!("canvas-view-page-down"),
                    )
                    // action: none, changes the pages of the canvas in this view.
                    .on_click(cx.listener(move |this, _, _, cx| this.move_page(&c, 1, cx))),
                )
                .when(empty, |row| {
                    row.child(
                        ui::icon_button(
                            "canvas-page-delete",
                            "delete02",
                            12.,
                            t!("canvas-view-page-delete"),
                        )
                        // action: none, changes the pages of the canvas in this view.
                        .on_click(cx.listener(move |this, _, _, cx| this.delete_page(&d, cx))),
                    )
                })
                .child(
                    ui::icon_button("canvas-page-add", "add01", 12., t!("canvas-view-page-new"))
                        // action: none, changes the pages of the canvas in this view.
                        .on_click(cx.listener(|this, _, _, cx| this.add_page(cx))),
                );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(ui::sp(2.))
                .child(heading)
                .child(list),
        )
    }

    /// The page's frames in present order, numbered, those the search leaves.
    fn frames_section(&self, order: &[usize], cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div()
            .id("canvas-frames")
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(c) = &self.canvas {
            for (n, &i) in order.iter().enumerate() {
                let Some(f) = c.frames.get(i) else { continue };
                if !matches(&f.name, &self.side.query) {
                    continue;
                }
                let on = self.selection.contains(&f.id);
                let name: SharedString = f.name.clone().into();
                let id = f.id.clone();
                list = list.child(
                    div()
                        .id(("canvas-frame-row", i))
                        .map(|d| ui::labelled(d, gpui::Role::ListItem, name.clone()))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(ui::sp(8.))
                        .h(px(ui::MENU_ROW_H))
                        .px(ui::sp(8.))
                        .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(theme::fill_selected()))
                        .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
                        .child(
                            ui::text(Type::Mono, theme::text_faint(), (n + 1).to_string())
                                .flex_none()
                                .w(px(16.))
                                .text_right(),
                        )
                        .child(thumb(self.rasters.get(i).and_then(|r| r.as_ref())))
                        .child(
                            ui::text(
                                Type::Label,
                                if on {
                                    theme::content()
                                } else {
                                    theme::text_subtle()
                                },
                                name,
                            )
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                        )
                        // action: none, selects a frame in this view.
                        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                            this.pick_frame(&id, ev.click_count() >= 2, cx);
                            this.focus(window, cx);
                        })),
                );
            }
        }
        let count = self.canvas.as_ref().map_or(0, |c| c.frames.len());
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(2.))
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(ui::ICON_BUTTON))
                    .px(ui::sp(8.))
                    .child(ui::overline(&t!("canvas-view-frames-title")))
                    .child(div().flex_1())
                    .child(ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        self.render_state(),
                    )),
            )
            .when(count == 0, |d| {
                d.child(div().p(ui::sp(8.)).child(ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    t!("canvas-view-frames-empty"),
                )))
            })
            .child(list)
    }

    /// A frame picked in the list: selected and zoomed to, or entered on a double click.
    fn pick_frame(&mut self, id: &str, enter: bool, cx: &mut Context<Self>) {
        let Some(f) = self
            .canvas
            .as_ref()
            .and_then(|c| c.frames.iter().find(|f| f.id == id).cloned())
        else {
            return;
        };
        if self.elements.frame.is_some() {
            self.leave_frame();
        }
        self.selection = vec![f.id.clone()];
        self.send_presence(true);
        // the stage narrows for the Frame panel on the next paint: zoom there
        self.zoom_pending = true;
        if enter && f.loaded && !f.scene {
            self.enter_frame(&f);
        }
        cx.notify();
    }

    /// "Rendering 3 of 7", "7 frames", with what failed and what plays.
    fn render_state(&self) -> String {
        let Some(c) = &self.canvas else {
            return String::new();
        };
        let total = c.frames.len();
        // scene frames play without a lienzo render
        let scenes = c.frames.iter().filter(|f| f.scene).count();
        let done = self.rendered_count();
        // frames with nothing to show: a lower scale that worked is shown
        let failed = (self.fails.iter().zip(&self.rasters))
            .filter(|(f, r)| f.dead && r.is_none())
            .count();
        let mut state = if done + failed + scenes < total {
            t!("canvas-view-rendering", done = done, total = total - scenes).to_string()
        } else {
            total.to_string()
        };
        if failed > 0 {
            state += &t!("canvas-view-failed", count = failed);
        }
        let playing = self
            .anims
            .iter()
            .flatten()
            .filter(|a| a.next_ms.is_some())
            .count();
        if playing > 0 {
            state += &if self.paused {
                t!("canvas-view-animated-paused", count = playing)
            } else {
                t!("canvas-view-animated", count = playing)
            };
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_finds_frames_by_part_of_the_name_in_any_case() {
        assert!(matches("Landing · inicio", ""));
        assert!(matches("Landing · inicio", "inic"));
        assert!(matches("Instagram · Sculpt", "sculpt"));
        assert!(!matches("Email · volviste", "landing"));
    }
}
