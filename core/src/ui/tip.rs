//! Tooltips that point at their control: over it with a small arrow, or
//! under it when there is no room, instead of at the pointer, where they
//! cover the controls beside it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnimationExt as _, AnyElement, App, AppContext as _, AvailableSpace, Bounds, Context, Element,
    ElementId, FontWeight, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    ParentElement as _, PathBuilder, Pixels, Render, SharedString, Size, Stateful,
    StatefulInteractiveElement as _, Style, Styled as _, Window, canvas, div, point, px,
};

use super::{RADIUS, Type, Typography as _, motion, shortcut, split_shortcut};
use crate::theme::{self, FontSans as _};

/// From the control to the tip of the arrow.
const GAP: f32 = 2.;
const ARROW_H: f32 = 5.;
const ARROW_W: f32 = 10.;
/// What a tooltip keeps clear at the window's edges.
const EDGE: f32 = 8.;

/// Gives `d` a tooltip that points at it: `body`, in the tooltip's box.
pub fn pointed<E: IntoElement>(
    d: Stateful<gpui::Div>,
    body: impl Fn(&App) -> E + 'static,
) -> Stateful<gpui::Div> {
    let at = Rc::new(Cell::new(Bounds::default()));
    let seen = at.clone();
    let body: Rc<dyn Fn(&App) -> AnyElement> = Rc::new(move |cx| body(cx).into_any_element());
    d.relative()
        .child(
            canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .tooltip(move |_, cx| {
            let (at, body) = (at.get(), body.clone());
            cx.new(|_| PointedTip { at, body }).into()
        })
}

/// `pointed` with a name, and the keys at its end ("Settings (Ctrl+,)") as
/// keycaps.
pub fn pointed_name(d: Stateful<gpui::Div>, label: impl Into<SharedString>) -> Stateful<gpui::Div> {
    let label = label.into();
    pointed(d, move |_| {
        let (name, keys) = split_shortcut(&label);
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(4.))
            .child(SharedString::from(name.to_string()))
            .children(keys.map(|k| shortcut(&k.split('+').collect::<Vec<_>>())))
    })
}

struct PointedTip {
    at: Bounds<Pixels>,
    body: Rc<dyn Fn(&App) -> AnyElement>,
}

impl Render for PointedTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .rounded(crate::ui::rad(RADIUS))
            .bg(theme::dialog())
            .border_1()
            .border_color(theme::border())
            .font_sans()
            .ty(Type::Label)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::content())
            .whitespace_nowrap()
            .child((self.body)(cx))
            .with_animation(
                "pointed-tip",
                gpui::Animation::new(motion::FAST).with_easing(motion::ease_out),
                |el, t| el.opacity(t),
            );
        Pointer {
            at: self.at,
            body: body.into_any_element(),
        }
    }
}

/// Where a tooltip of `size` goes for the control at `at`: its box, and
/// whether it is under the control.
fn place(at: Bounds<Pixels>, size: Size<Pixels>, window: Size<Pixels>) -> (Bounds<Pixels>, bool) {
    let away = px(GAP + ARROW_H);
    let most = (window.width - size.width - px(EDGE)).max(px(EDGE));
    let x = (at.center().x - size.width / 2.).clamp(px(EDGE), most);
    let over = at.top() - away - size.height;
    let under = over < px(EDGE);
    let y = if under { at.bottom() + away } else { over };
    (Bounds::new(point(x, y), size), under)
}

/// Draws the box where `place` says, and the arrow to its control. It takes
/// no room itself, so gpui has nothing to move away from the pointer.
struct Pointer {
    at: Bounds<Pixels>,
    body: AnyElement,
}

impl Element for Pointer {
    type RequestLayoutState = ();
    type PrepaintState = (Bounds<Pixels>, bool);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let any = Size {
            width: AvailableSpace::MaxContent,
            height: AvailableSpace::MaxContent,
        };
        let size = self.body.layout_as_root(any, window, cx);
        let (bounds, under) = place(self.at, size, window.viewport_size());
        window.with_absolute_element_offset(bounds.origin, |window| self.body.prepaint(window, cx));
        (bounds, under)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        (bounds, under): &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.body.paint(window, cx);
        // Over the box's border, so the arrow opens into it.
        let half = px(ARROW_W / 2.);
        let round = crate::ui::rad(RADIUS) + half;
        let x = self.at.center().x.clamp(
            bounds.left() + round,
            (bounds.right() - round).max(bounds.left() + round),
        );
        let (base, tip) = if *under {
            (bounds.top() + px(1.), bounds.top() - px(ARROW_H))
        } else {
            (bounds.bottom() - px(1.), bounds.bottom() + px(ARROW_H))
        };
        let (left, end, right) = (point(x - half, base), point(x, tip), point(x + half, base));
        let mut fill = PathBuilder::fill();
        fill.move_to(left);
        fill.line_to(end);
        fill.line_to(right);
        fill.close();
        if let Ok(path) = fill.build() {
            window.paint_path(path, theme::dialog());
        }
        let mut edge = PathBuilder::stroke(px(1.));
        edge.move_to(left);
        edge.line_to(end);
        edge.line_to(right);
        if let Ok(path) = edge.build() {
            window.paint_path(path, theme::border());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn at(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(30.), px(30.)))
    }

    #[test]
    fn a_tooltip_is_centered_over_its_control() {
        let (b, under) = place(
            at(200., 300.),
            size(px(100.), px(40.)),
            size(px(800.), px(600.)),
        );
        assert!(!under);
        assert_eq!(b.center().x, px(215.));
        assert_eq!(b.bottom(), px(293.));
    }

    #[test]
    fn it_stays_in_the_window_and_goes_under_at_the_top() {
        let window = size(px(800.), px(600.));
        let (b, under) = place(at(4., 6.), size(px(100.), px(40.)), window);
        assert!(under);
        assert_eq!((b.left(), b.top()), (px(8.), px(43.)));
        let (b, _) = place(at(770., 300.), size(px(100.), px(40.)), window);
        assert_eq!(b.right(), px(792.));
    }
}
