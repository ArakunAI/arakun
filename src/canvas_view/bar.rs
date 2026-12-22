//! The bar that floats at the bottom of the stage: the tools, new frames, undo and redo,
//! the zoom and its menu, hiding the interface, and Present.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::side::EDGE;
use super::{CanvasView, Tool};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};

/// The bar's padding: with its border and `CONTROL_H` controls it is `TOOLBAR_H` tall.
pub(super) const PAD: f32 = 4.;
const MENU_W: f32 = 220.;

/// A thin line between groups of the bar.
fn divider() -> gpui::Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(16.))
        .bg(theme::border_subtle())
}

/// A control of the bar: `CONTROL_H` tall, its corner inside the bar's.
pub(super) fn control(
    id: impl Into<gpui::ElementId>,
    label: gpui::SharedString,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .map(|d| ui::labelled(d, gpui::Role::Button, label.clone()))
        .tooltip(ui::tip_text(crate::platform::shortcut_label(&label)))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(ui::sp(6.))
        .h(px(ui::CONTROL_H))
        .min_w(px(ui::CONTROL_H))
        .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::fill_hover()))
}

/// An icon-only control of the bar.
fn icon_control(
    id: &'static str,
    icon: &str,
    label: gpui::SharedString,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    control(id, label).child(ui::icon(icon, 14.).text_color(if on {
        theme::text_subtle()
    } else {
        theme::text_faint()
    }))
}

/// A shortcut at the end of a menu row, in mono.
pub(super) fn key(keys: &str) -> gpui::Div {
    ui::text(
        Type::Mono,
        theme::text_faint(),
        crate::platform::shortcut_label(keys),
    )
    .flex_none()
}

/// Below this much stage between the panels, the bar drops its labels.
const COMPACT_BELOW: f32 = 560.;

impl CanvasView {
    /// Whether the stage between the panels is too narrow for the bar's labels.
    pub(super) fn bar_compact(&self) -> bool {
        let (left, right) = self.bar_inset();
        self.stage
            .get()
            .is_some_and(|b| b.size.width.as_f32() - left - right < COMPACT_BELOW)
    }

    /// A tool's button: the one in use filled, its icon in the accent.
    fn tool_button(
        &self,
        i: usize,
        tool: Tool,
        icon: &str,
        label: gpui::SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let on = self.tool == tool;
        div()
            .id(("canvas-tool", i))
            .map(|d| ui::labelled(d, gpui::Role::RadioButton, label.clone()))
            .aria_toggled(ui::toggled(on))
            .tooltip(ui::tip_text(crate::platform::shortcut_label(&label)))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(ui::CONTROL_H))
            .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::fill_selected()))
            .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
            .child(ui::icon(icon, 14.).text_color(if on {
                theme::active()
            } else {
                theme::text_subtle()
            }))
            // action: none, picks the tool of this view.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tool = tool;
                cx.notify();
            }))
    }

    /// The bar at the bottom of the stage, with the zoom menu over it while open.
    pub(super) fn bottom_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.chrome.hidden {
            return None;
        }
        let canvas = self.canvas.as_ref()?;
        let editable = self.remote.is_some();
        let (can_undo, can_redo) = self.remote.as_ref().map_or((false, false), |r| {
            (r.history.can_undo(), r.history.can_redo())
        });
        let zoom = self.camera.get().zoom;
        let compact = self.bar_compact();
        let zoom_button = div()
            .relative()
            .child(
                div()
                    .id("canvas-zoom")
                    .map(|d| ui::labelled(d, gpui::Role::Button, t!("canvas-view-zoom-menu")))
                    .aria_expanded(self.zoom_menu)
                    .flex()
                    .items_center()
                    .gap(ui::sp(4.))
                    .h(px(ui::CONTROL_H))
                    .px(ui::sp(6.))
                    .rounded(ui::nested(ui::RADIUS_LG, PAD + 1.))
                    .cursor_pointer()
                    .when(self.zoom_menu, |d| d.bg(theme::fill_selected()))
                    .hover(|s| s.bg(theme::fill_hover()))
                    .child(
                        ui::text(Type::Mono, theme::text(), format!("{:.0} %", zoom * 100.))
                            .min_w(px(40.))
                            .text_right(),
                    )
                    .child(ui::icon("arrow-down01", 12.).text_color(theme::text_faint()))
                    // action: none, opens a menu of this view.
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.zoom_menu = !this.zoom_menu;
                        this.device.open = false;
                        cx.notify();
                    })),
            )
            .when(self.zoom_menu, |d| d.child(self.zoom_menu_panel(cx)));
        let bar = div()
            .id("canvas-bar")
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(PAD))
            .p(ui::sp(PAD))
            .rounded(ui::rad(ui::RADIUS_LG))
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border_subtle())
            .when(self.chrome.left_hidden, |d| {
                d.child(
                    icon_control(
                        "canvas-left-panel",
                        "sidebar-left01",
                        t!("canvas-view-panel-show"),
                        true,
                    )
                    // action: none, shows a panel of this view, which is not saved.
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_left_panel(cx))),
                )
                .child(divider())
            })
            .child(self.tool_button(
                0,
                Tool::Select,
                "cursor01",
                t!("canvas-view-tool-select"),
                cx,
            ))
            .child(self.tool_button(1, Tool::Hand, "hand", t!("canvas-view-tool-hand"), cx))
            // on a narrow canvas new frames come from N, Shift+N and the right-click menu
            .when(editable && !compact, |d| {
                d.child(
                    icon_control(
                        "canvas-new-frame",
                        "add-square",
                        t!("canvas-view-new-frame"),
                        true,
                    )
                    // action: none, adds a frame to the canvas of this view.
                    .on_click(cx.listener(|this, _, _, cx| this.new_frame(None, cx))),
                )
                .child(
                    icon_control(
                        "canvas-new-scene",
                        "cube",
                        t!("canvas-view-new-scene"),
                        true,
                    )
                    // action: none, adds a frame to the canvas of this view.
                    .on_click(cx.listener(|this, _, _, cx| this.new_scene_frame(cx))),
                )
                .child(divider())
            })
            .when(editable, |d| {
                d.child(
                    icon_control("canvas-undo", "undo", t!("canvas-view-undo"), can_undo)
                        // action: none, goes through this view's own edits.
                        .on_click(cx.listener(|this, _, _, cx| this.undo(false, cx))),
                )
                .child(
                    icon_control(
                        "canvas-redo",
                        "arrow-turn-forward",
                        t!("canvas-view-redo"),
                        can_redo,
                    )
                    // action: none, goes through this view's own edits.
                    .on_click(cx.listener(|this, _, _, cx| this.undo(true, cx))),
                )
            })
            .child(divider())
            .child(zoom_button)
            .when_some(self.device_button(cx), |d, b| {
                d.child(b.children(self.device_popover(cx)))
            })
            .child(divider())
            .child(
                icon_control(
                    "canvas-hide-ui",
                    "view-off",
                    t!("canvas-view-chrome-hide"),
                    true,
                )
                // action: none, hides the chrome of this view, which is not saved.
                .on_click(cx.listener(|this, _, _, cx| this.toggle_chrome(cx))),
            )
            .when(!canvas.frames.is_empty(), |d| {
                d.child(
                    control("canvas-present", t!("canvas-view-present"))
                        .child(ui::icon("play", 14.).text_color(theme::text_muted()))
                        .when(!compact, |d| {
                            d.px(ui::sp(8.)).child(ui::text(
                                Type::Label,
                                theme::text(),
                                t!("canvas-view-present-label"),
                            ))
                        })
                        // action: none, presents the canvas of this view.
                        .on_click(
                            cx.listener(|this, _, window, cx| this.start_present(window, cx)),
                        ),
                )
            });
        let (left, right) = self.bar_inset();
        Some(
            // centred on what the panels leave of the stage
            div()
                .absolute()
                .left(px(left))
                .right(px(right))
                .bottom(ui::sp(12.))
                .flex()
                .justify_center()
                .child(bar)
                .into_any_element(),
        )
    }

    /// The zoom menu, over its button: zoom in and out, fit, 100 %, the selection.
    fn zoom_menu_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let zoom = self.camera.get().zoom;
        let selected = !self.selection.is_empty();
        let row =
            |id: &'static str, icon: &str, label: gpui::SharedString, keys: &str, on: bool| {
                ui::menu_item(id, icon, label, false, on).child(key(keys))
            };
        let panel = ui::menu_panel("canvas-zoom-menu", MENU_W)
            .child(
                row(
                    "canvas-zoom-in",
                    "add01",
                    t!("canvas-view-zoom-in"),
                    "+",
                    true,
                )
                // action: none, moves the camera of this view.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.zoom_menu = false;
                    this.set_zoom(zoom * 1.25, cx);
                })),
            )
            .child(
                row(
                    "canvas-zoom-out",
                    "minus-sign",
                    t!("canvas-view-zoom-out"),
                    "-",
                    true,
                )
                // action: none, moves the camera of this view.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.zoom_menu = false;
                    this.set_zoom(zoom / 1.25, cx);
                })),
            )
            .child(ui::menu_divider())
            .child(
                row(
                    "canvas-zoom-fit",
                    "fit-to-screen",
                    t!("canvas-view-zoom-fit"),
                    "Shift+1",
                    true,
                )
                // action: none, moves the camera of this view.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_menu = false;
                    this.fit(cx);
                })),
            )
            .child(
                row(
                    "canvas-zoom-100",
                    "square",
                    t!("canvas-view-zoom-100"),
                    "Shift+0",
                    true,
                )
                // action: none, moves the camera of this view.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_menu = false;
                    this.set_zoom(1., cx);
                })),
            )
            .child(
                row(
                    "canvas-zoom-selection",
                    "cursor01",
                    t!("canvas-view-zoom-selection"),
                    "Shift+2",
                    selected,
                )
                .when(selected, |d| {
                    // action: none, moves the camera of this view.
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.zoom_menu = false;
                        this.zoom_to_selection(cx);
                    }))
                }),
            );
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(gpui::deferred(
                gpui::anchored()
                    .anchor(gpui::Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(EDGE))
                    .child(div().pb(ui::sp(8.)).child(panel)),
            ))
            .into_any_element()
    }
}
