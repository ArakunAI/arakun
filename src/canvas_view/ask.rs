//! "Ask an agent" in the right panel: one field for whatever is selected, an element of
//! the entered frame or whole frames, and common requests that fill it for frames. What
//! is typed stays while the selection moves, and goes out as a prompt the shell sends to
//! the environment's agent (`CanvasEvent::Ask`).

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    div, px,
};

use super::{CanvasEvent, CanvasView};
use crate::canvas::raster::Raster;
use crate::canvas::{ask, element};
use crate::input::{self, TextInput};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};

/// Frames at most this wide are phone designs.
const PHONE_MAX_W: u32 = 600;

/// What the common requests depend on, for the frames selected.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Kind {
    frames: usize,
    /// All of them phone designs, or none of them.
    phone: Option<bool>,
    /// Mostly dark, when that is known.
    dark: Option<bool>,
    /// A scene among them.
    scene: bool,
}

/// The common requests for the selected frames, as the field is filled with them.
fn common(k: Kind) -> Vec<SharedString> {
    let one = k.frames == 1;
    let mut out = Vec::new();
    if one {
        out.push(t!("canvas-view-ask-variants"));
    } else {
        out.push(t!("canvas-view-ask-match"));
    }
    // a scene is a drawing: it has no width to adapt to, and no states
    if k.scene {
        return out;
    }
    match k.phone {
        Some(true) => out.push(t!("canvas-view-ask-desktop", count = k.frames)),
        Some(false) => out.push(t!("canvas-view-ask-phone", count = k.frames)),
        None => {}
    }
    match k.dark {
        Some(true) => out.push(t!("canvas-view-ask-light", count = k.frames)),
        Some(false) => out.push(t!("canvas-view-ask-dark", count = k.frames)),
        None => {}
    }
    if one {
        out.push(t!("canvas-view-ask-states"));
    }
    out
}

/// Whether a frame is mostly dark, from its smallest render.
fn dark(raster: &Raster) -> Option<bool> {
    let level = raster.levels.last()?;
    let (mut sum, mut n) = (0u64, 0u64);
    for tile in &level.tiles {
        // a few hundred pixels tell a dark page from a light one
        let bytes = tile.image.as_bytes(0)?;
        let step = (bytes.len() / 4 / 500).max(1);
        for p in bytes.as_chunks::<4>().0.iter().step_by(step) {
            // green carries most of what the eye calls light, in BGRA and RGBA alike
            sum += u64::from(p[1]);
            n += 1;
        }
    }
    (n > 0).then(|| sum / n < 96)
}

impl CanvasView {
    /// The field, made the first time it shows.
    fn ask_input(&mut self, cx: &mut Context<Self>) -> Entity<TextInput> {
        self.ask
            .get_or_insert_with(|| {
                cx.new(|cx| TextInput::new(t!("canvas-view-ask-placeholder"), cx).multiline(1, 5))
            })
            .clone()
    }

    /// A, or the menu's row: the cursor goes to the field. It is in the right panel, so a
    /// hidden interface shows again.
    pub(super) fn focus_ask(&mut self, cx: &mut Context<Self>) {
        if self.remote.is_none() || self.selection.is_empty() {
            return;
        }
        if self.chrome.hidden {
            self.toggle_chrome(cx);
        }
        self.close_past(cx);
        self.inspector.focus = Some(self.ask_input(cx).focus_handle(cx));
        cx.notify();
    }

    /// Enter in the field: the request goes to the agent.
    fn send_ask(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.ask.clone() else {
            return;
        };
        let request = input.read(cx).text().trim().to_string();
        if request.is_empty() {
            return;
        }
        let ask = match self.inspected() {
            Some(_) => self.ask_about_elements(&request),
            None => self.ask_about_frames(&request),
        };
        if let Some(ask) = ask {
            cx.emit(ask);
            input.update(cx, |i, cx| i.clear(cx));
        }
    }

    fn ask_about_frames(&self, request: &str) -> Option<CanvasEvent> {
        let (remote, doc) = (self.remote.as_ref()?, self.doc.as_ref()?);
        let page = doc.pages.get(self.page)?;
        let picked: Vec<_> = self
            .selection
            .iter()
            .filter_map(|id| page.frames.iter().find(|f| &f.id == id))
            .collect();
        let first = picked.first()?;
        let rects = |frames: &mut dyn Iterator<Item = &crate::canvas::Frame>| -> Vec<_> {
            frames.map(|f| (f.x, f.y, f.w as f32, f.h as f32)).collect()
        };
        let frames: Vec<_> = picked
            .iter()
            .map(|f| ask::Frame {
                id: &f.id,
                name: &f.name,
                x: f.x,
                y: f.y,
                w: f.w,
                h: f.h,
                scene: f.scene,
                locked: f.locked,
            })
            .collect();
        let prompt = ask::frames_prompt(
            &ask::Ask {
                canvas: &remote.id,
                canvas_name: &doc.name,
                page: &page.id,
                page_name: &page.name,
                frames: &frames,
                free: ask::free_spot(
                    &rects(&mut picked.iter().copied()),
                    &rects(&mut page.frames.iter()),
                ),
            },
            request,
        );
        let title = match picked.len() {
            1 => format!("{}: {request}", first.name),
            n => format!("{}: {request}", t!("canvas-view-frames", count = n)),
        };
        Some(CanvasEvent::Ask { title, prompt })
    }

    fn ask_about_elements(&self, request: &str) -> Option<CanvasEvent> {
        let (remote, doc) = (self.remote.as_ref()?, self.doc.as_ref()?);
        let f = &self.canvas.as_ref()?.frames[self.entered_index()?];
        let (page, _) = self.inspected()?;
        let asked = |n| element::Asked {
            tag: page.tag(n).to_string(),
            name: page.display_name(n),
            path: page.path(n),
            outer: page
                .source(n)
                .map(|s| page.html()[s.outer()].to_string())
                .unwrap_or_default(),
        };
        let elements: Vec<_> = self.chosen().into_iter().map(asked).collect();
        let prompt = element::agent_prompt(
            &element::Ask {
                canvas: &remote.id,
                canvas_name: &doc.name,
                frame: &f.id,
                frame_name: &f.name,
                size: (f.w, f.h),
                elements: &elements,
            },
            request,
        );
        Some(CanvasEvent::Ask {
            title: format!("{}: {request}", f.name),
            prompt,
        })
    }

    /// What the common requests depend on, or None without frames selected.
    fn ask_kind(&self) -> Option<Kind> {
        let canvas = self.canvas.as_ref()?;
        let picked: Vec<usize> = self
            .selection
            .iter()
            .filter_map(|id| canvas.frames.iter().position(|f| &f.id == id))
            .collect();
        let same = |of: &dyn Fn(usize) -> Option<bool>| {
            let first = of(*picked.first()?)?;
            picked
                .iter()
                .all(|&i| of(i) == Some(first))
                .then_some(first)
        };
        Some(Kind {
            frames: picked.len(),
            phone: same(&|i| Some(canvas.frames[i].w <= PHONE_MAX_W)),
            dark: same(&|i| dark(self.rasters.get(i)?.as_ref()?)),
            scene: picked.iter().any(|&i| canvas.frames[i].scene),
        })
    }

    /// The panel's section: the field, what is often asked of frames, and where it goes.
    pub(super) fn ask_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let input = self.ask_input(cx);
        let elements = match self.inspecting() {
            true => self.elements.also.len() + 1,
            false => 0,
        };
        let kind = (elements == 0).then(|| self.ask_kind()).flatten();
        let several = elements > 1 || kind.is_some_and(|k| k.frames > 1);
        input.update(cx, |i, cx| {
            i.set_placeholder(
                if several {
                    t!("canvas-view-ask-placeholder-several")
                } else {
                    t!("canvas-view-ask-placeholder")
                },
                cx,
            )
        });
        let field = ui::field()
            .h_auto()
            .min_h(px(ui::INPUT_H))
            .py(ui::sp(6.))
            .items_start()
            // Enter sends; Shift+Enter (no binding of its own) breaks the line
            .capture_action(cx.listener(|this, _: &input::Submit, _, cx| {
                this.send_ask(cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .on_key_down({
                let input = input.clone();
                move |ev: &gpui::KeyDownEvent, _, cx| {
                    let k = &ev.keystroke;
                    if k.key == "enter" && k.modifiers.shift {
                        input.update(cx, |i, cx| i.insert("\n", cx));
                        cx.stop_propagation();
                    }
                }
            })
            .child(
                ui::icon("sparkles", 14.)
                    .flex_none()
                    .mt(px(3.))
                    .text_color(theme::text_subtle()),
            )
            .child(div().flex_1().min_w_0().child(input));
        let chips = kind.map(|k| {
            let chips = common(k).into_iter().enumerate().map(|(i, text)| {
                let fill = text.clone();
                ui::chip(("canvas-ask", i), text, false)
                    // it fills the field instead of sending: an agent's turn is not
                    // something to start by a slip, and the request can be made exact
                    // action: none, fills this view's request field.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let input = this.ask_input(cx);
                        input.update(cx, |i, cx| i.set_text(fill.clone(), cx));
                        this.focus_ask(cx);
                    }))
            });
            div()
                .flex()
                .flex_wrap()
                .gap(ui::sp(4.))
                .children(chips.collect::<Vec<_>>())
        });
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(ui::overline(&t!("canvas-view-ask-heading")).mt(ui::sp(6.)))
            .child(field)
            .children(chips)
            .child(ui::text(
                Type::Caption,
                theme::text_faint(),
                match kind {
                    Some(_) => t!("canvas-view-ask-frames-hint"),
                    None if several => t!("canvas-view-ask-hint-many"),
                    None => t!("canvas-view-ask-hint"),
                },
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESKTOP: Kind = Kind {
        frames: 1,
        phone: Some(false),
        dark: Some(false),
        scene: false,
    };

    fn words(k: Kind) -> Vec<String> {
        common(k).iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_common_requests_are_for_what_is_selected() {
        assert_eq!(
            words(DESKTOP),
            [
                "3 variants",
                "Phone version",
                "Dark version",
                "Other states"
            ]
        );
        assert_eq!(
            words(Kind {
                phone: Some(true),
                dark: Some(true),
                ..DESKTOP
            }),
            [
                "3 variants",
                "Desktop version",
                "Light version",
                "Other states"
            ]
        );
        assert_eq!(
            words(Kind {
                frames: 2,
                dark: None,
                ..DESKTOP
            }),
            ["Make them match", "Phone versions"]
        );
        // nothing about a width, a theme or states on a drawing
        assert_eq!(
            words(Kind {
                scene: true,
                ..DESKTOP
            }),
            ["3 variants"]
        );
    }

    #[test]
    fn a_dark_frame_is_told_from_a_light_one() {
        let page = |bg: &str| {
            let html =
                format!("<body style='margin:0;background:{bg}'><p style='color:#888'>Hi</p>");
            let first = crate::canvas::raster::rasterize(&html, 300, 200, None, 1., 0.);
            dark(&first.raster)
        };
        assert_eq!(page("#101014"), Some(true));
        assert_eq!(page("#fafafa"), Some(false));
    }
}
