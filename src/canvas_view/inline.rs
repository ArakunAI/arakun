//! Editing an element's text where it is drawn: a double-click on a text element of the
//! entered frame opens an editor over its content box, in its font size at the zoom and
//! its colors. Enter (or clicking away) applies it, Shift+Enter breaks the line (a
//! `<br>`), Esc leaves it as it was.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, Window, div, px,
};

use lienzo::embed::{NodeRef, Page};

use super::CanvasView;
use super::elements::Cmd;
use crate::canvas::{element, props};
use crate::input::{self, InputEvent, TextInput};
use crate::t;
use crate::theme;

/// The text editor over an element.
pub(super) struct Inline {
    /// The element, and the text it had.
    path: Vec<u32>,
    original: String,
    input: Entity<TextInput>,
    /// It has had the focus: losing it applies the text.
    had_focus: bool,
    _sub: gpui::Subscription,
}

/// The color `n`'s text is drawn in.
fn text_color(page: &Page, n: NodeRef) -> [u8; 4] {
    page.computed_value(n, "color")
        .and_then(|v| props::parse_color(&v))
        .unwrap_or([0, 0, 0, 255])
}

fn rgba(c: [u8; 4]) -> gpui::Rgba {
    let [r, g, b, a] = c.map(|v| v as f32 / 255.);
    gpui::Rgba { r, g, b, a }
}

impl CanvasView {
    /// Opens the editor over the selected element when it holds only text.
    pub(super) fn start_inline(&mut self, cx: &mut Context<Self>) {
        let (Some(id), Some(n), Some(path)) = (
            self.elements.frame.clone(),
            self.elements.node,
            self.elements.path.clone(),
        ) else {
            return;
        };
        let Some(page) = self.element_page(&id) else {
            return;
        };
        let Some(text) = element::editable_text(page, n) else {
            return;
        };
        if self.remote.is_none() {
            self.notice = Some(t!("canvas-view-read-only").into());
            return;
        }
        let color = text_color(page, n);
        let input = cx.new(|cx| {
            // the theme's caret can be the color of the frame
            let mut i = TextInput::new("Text", cx)
                .multiline(1, 12)
                .caret_color(rgba(color).into());
            i.set_text(text.clone(), cx);
            i.select_all_text(cx);
            i
        });
        let sub = cx.subscribe(&input, |this: &mut Self, _, ev: &InputEvent, cx| {
            if let InputEvent::Cancel = ev {
                this.cancel_inline();
                cx.notify();
            }
        });
        self.inspector.focus = Some(input.focus_handle(cx));
        self.elements.inline = Some(Inline {
            path,
            original: text,
            input,
            had_focus: false,
            _sub: sub,
        });
    }

    /// Applies the editor's text, if it changed, and closes it.
    pub(super) fn commit_inline(&mut self, cx: &mut Context<Self>) {
        let Some(inl) = self.elements.inline.take() else {
            return;
        };
        let text = inl.input.read(cx).text().to_string();
        if text != inl.original {
            self.element_edit_at(inl.path, Cmd::Text(text), cx);
        }
        self.inspector.focus = Some(self.focus.clone());
    }

    fn cancel_inline(&mut self) {
        if self.elements.inline.take().is_some() {
            self.inspector.focus = Some(self.focus.clone());
        }
    }

    /// The editor over the stage (in the stage's own pixels), or None. Losing the focus
    /// applies it.
    pub(super) fn inline_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let focused = {
            let inl = self.elements.inline.as_ref()?;
            inl.input.focus_handle(cx).is_focused(window)
        };
        let pending_focus = self.inspector.focus.is_some();
        if let Some(inl) = self.elements.inline.as_mut() {
            if focused {
                inl.had_focus = true;
            } else if inl.had_focus && !pending_focus {
                self.commit_inline(cx);
                return None;
            }
        }
        let inl = self.elements.inline.as_ref()?;
        let i = self.entered_index()?;
        let f = self.canvas.as_ref()?.frames.get(i)?.clone();
        let id = self.elements.frame.clone()?;
        let page = self.element_page(&id)?;
        let n = page.node_at_path(&inl.path)?;
        let [x, y, w, h] = page.boxes(n)?.content.bounds();
        let c: std::collections::HashMap<&str, String> = page.computed(n).into_iter().collect();
        let cam = self.camera.get();
        let z = cam.zoom;
        let font = c
            .get("font-size")
            .and_then(|v| v.trim_end_matches("px").parse::<f32>().ok())
            .unwrap_or(16.);
        let line = c
            .get("line-height")
            .and_then(|v| v.trim_end_matches("px").parse::<f32>().ok())
            .unwrap_or(font * 1.25);
        let color = text_color(page, n);
        let bg = element::text_backdrop(page, n, color);
        let input = inl.input.clone();
        let commit_input = input.clone();
        Some(
            div()
                .absolute()
                .left(px(cam.pan.x + (f.x + x) * z))
                .top(px(cam.pan.y + (f.y + y) * z))
                .w(px((w * z).max(48.)))
                .min_h(px((h * z).max(line * z)))
                .text_size(px(font * z))
                .line_height(px(line * z))
                .bg(rgba(bg))
                .text_color(rgba(color))
                .occlude()
                .border_1()
                .border_color(theme::accent())
                // Enter applies; Shift+Enter (no binding of its own) breaks the line
                .capture_action(cx.listener(|this, _: &input::Submit, _, cx| {
                    this.commit_inline(cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_key_down(cx.listener(move |_, ev: &gpui::KeyDownEvent, _, cx| {
                    let k = &ev.keystroke;
                    if k.key == "enter" && k.modifiers.shift {
                        commit_input.update(cx, |i, cx| i.insert("\n", cx));
                        cx.stop_propagation();
                    }
                }))
                .child(input)
                .into_any_element(),
        )
    }
}
