//! Arranging the sidebar where it is: a click on a piece of the real rail
//! opens its options (`shell::inspector`) instead of what it opens, a drag
//! moves it, and the bar over it holds undo, what can be added and the look
//! of the whole. The segments are the preset's. The editing itself is the
//! sidebar builder's.

use super::inspector::Pop;
use super::sidebar_builder::{BuilderSel, DraggedPiece};
use super::*;
use crate::sidebar::{Item, Mode, Piece};
use crate::t;
use crate::ui::Type;
use gpui::{BorderStyle, Bounds, Corners, Edges, Hsla, Pixels, Point, canvas, quad};

impl Shell {
    pub(super) fn arranging(&self) -> bool {
        self.builder.arranging
    }

    /// Starts arranging the sidebar, which shows for it.
    pub(super) fn start_arranging(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            self.close_modal(window, cx);
        }
        self.menu = None;
        self.close_pop(cx);
        self.clear_builder_selection();
        self.builder.arranging = true;
        // Ctrl+Z is the sidebar's now, not the message's.
        window.blur(cx);
        cx.notify();
    }

    pub(super) fn stop_arranging(&mut self, cx: &mut Context<Self>) {
        self.close_pop(cx);
        self.clear_builder_selection();
        self.builder.arranging = false;
        // The views the Add list marked new have been seen, except Teams
        // while the server keeps the account out: it stays new until it shows.
        let hidden: &[crate::sidebar::View] = if self.teams.read(cx).enabled() {
            &[]
        } else {
            &[crate::sidebar::View::Teams]
        };
        if self.sidebar.mark_known(hidden) {
            self.save_sidebar();
        }
        self.settle_look();
        cx.notify();
    }

    /// Lays a click target over a rail piece while arranging: it opens the
    /// piece's options. Every piece has a dashed outline, stronger under the
    /// pointer and on the one whose options are open.
    /// `compact` is a piece drawn as its icon alone (narrowed or a tile),
    /// where the remove button sits on the corner instead of the row's end.
    pub(super) fn arrange_target(
        &self,
        sel: BuilderSel,
        el: AnyElement,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected_piece() == Some(sel)
            && matches!(self.builder.inspector.pop, Some(Pop::Piece(_) | Pop::Add));
        let name: SharedString = self
            .sidebar
            .get(sel)
            .map_or_else(SharedString::default, |i| i.name().into());
        let (s, i) = sel;
        // In a row of icons the next piece is beside it, not under it.
        let beside = self.beside(s);
        let id: gpui::ElementId = ("arrange-item", s * 1000 + i).into();
        let lifted = cx.has_active_drag() && self.builder.lifted == Some(sel);
        let target = div()
            .id(id)
            .group("arrange-target")
            .absolute()
            .inset_0()
            // Two outlines side by side need air between them, without
            // taking more room than the row does when it is not arranged.
            .when(beside, |d| d.left(px(1.)).right(px(1.)))
            .rounded(crate::ui::rad(8.))
            .map(|d| ui::labelled(d, gpui::Role::Button, name))
            .child(dashed_outline(
                if selected {
                    theme::text()
                } else {
                    theme::border_strong()
                },
                crate::ui::rad(8.),
            ))
            .when(!selected, |d| d.hover(|s| s.bg(theme::fill_hover())))
            .cursor_pointer()
            .occlude()
            // action: none, opens the options of the piece under it.
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                this.inspect(sel, ev.position(), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.inspect(sel, ev.position, cx);
                }),
            );
        let shell = cx.entity().downgrade();
        let path = sel;
        let Some(item) = self.sidebar.get(path).cloned() else {
            return el;
        };
        let dragged = DraggedPiece {
            from: Some(path),
            title: item.piece.label().into(),
            item,
            offset: Point::default(),
        };
        let target = target
            .when(!cx.has_active_drag(), |d| {
                d.child(self.arrange_remove(path, compact, cx))
            })
            .on_drag(dragged, move |d, offset, _, cx| {
                let _ = shell.update(cx, |this, cx| {
                    if matches!(this.builder.inspector.pop, Some(Pop::Piece(_))) {
                        this.close_pop(cx);
                        this.builder.sel = None;
                    }
                    this.builder.lifted = d.from;
                    this.builder.landing = None;
                    this.builder.grab = offset.y;
                });
                cx.new(|_| DraggedPiece {
                    offset,
                    ..d.clone()
                })
            })
            .on_drop(
                cx.listener(|this, d: &DraggedPiece, window, cx| this.drop_piece(d, window, cx)),
            );
        div()
            .relative()
            .flex_none()
            .my(px(2.))
            .rounded(crate::ui::rad(8.))
            // Its own ground, over the empty rail's marks.
            .bg(self.rail_ground())
            .child(div().when(lifted, |d| d.opacity(0.3)).child(el))
            .child(target)
            .into_any_element()
    }

    /// The button that takes a piece out of the sidebar, shown while the
    /// pointer is on it: removing should not need selecting first.
    fn arrange_remove(
        &self,
        path: crate::sidebar::Path,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (s, i) = path;
        // The lists are tall: at the middle it would sit on one of their rows.
        let tall = self
            .sidebar
            .get(path)
            .is_some_and(|i| matches!(i.piece, Piece::Projects { .. } | Piece::Active));
        let button = div()
            .id(("arrange-remove", s * 1000 + i))
            .flex()
            .items_center()
            .justify_center()
            .size(px(if compact { 16. } else { 20. }))
            .rounded_full()
            .bg(theme::raised())
            .border_1()
            .border_color(theme::border_strong())
            .cursor_pointer()
            .group("arrange-remove")
            .hover(|st| st.border_color(theme::danger()))
            .tooltip(ui::tip_text(t!("arrange-remove")))
            .child(ui::hover_icon(
                "cancel01",
                if compact { 10. } else { 12. },
                theme::text_subtle(),
                theme::danger().into(),
                "arrange-remove",
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                // Not a click on the piece: that would select it.
                cx.stop_propagation();
                this.change_sidebar(cx, |sb| {
                    sb.remove(path);
                });
                this.close_pop(cx);
                this.clear_builder_selection();
            }));
        // Over the icon's corner when the piece is an icon, at the end of
        // the row otherwise.
        div()
            .absolute()
            .invisible()
            .group_hover("arrange-target", |st| st.visible())
            .map(|d| {
                if compact {
                    d.top(px(-6.)).right(px(-6.))
                } else if tall {
                    d.top(crate::ui::sp(12.)).right(crate::ui::sp(6.))
                } else {
                    d.top_0()
                        .bottom_0()
                        .right(crate::ui::sp(6.))
                        .flex()
                        .items_center()
                }
            })
            .child(button)
            .into_any_element()
    }

    /// A row for a piece that draws nothing right now (an empty list, a
    /// card with nothing to say), so it can be reached while arranging.
    /// `tile` is its icon alone.
    pub(super) fn arrange_placeholder(&self, item: &Item, tile: bool) -> AnyElement {
        let row_h = px(self.sidebar.style.row_h());
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .h(row_h)
            .ty(Type::Caption)
            .text_color(theme::text_faint())
            .child(icon(item.piece.icon(), 14.).text_color(theme::text_faint()))
            .map(|d| {
                if tile {
                    return d.w(row_h).justify_center();
                }
                d.px(crate::ui::sp(8.))
                    .child(div().min_w_0().truncate().child(item.name()))
            })
            .into_any_element()
    }

    /// The pieces of segment `s` are drawn beside each other.
    fn beside(&self, s: usize) -> bool {
        !self.rail_narrow()
            && self
                .sidebar
                .sections
                .get(s)
                .is_some_and(|s| s.mode == Mode::Row)
    }

    /// Anywhere on the rail takes a piece while arranging, its empty part
    /// too: it lands in the gap closest to the pointer, where a line is.
    pub(super) fn arrange_rail(
        &self,
        card: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let line = self
            .builder
            .landing
            .as_ref()
            .filter(|_| cx.has_active_drag())
            .map(|l| match l.place {
                Place::Gap { .. } => landing_line(l.mark).into_any_element(),
                Place::Room { .. } => landing_box(l.mark).into_any_element(),
            });
        card.on_drag_move(
            cx.listener(|this, ev: &gpui::DragMoveEvent<DraggedPiece>, _, cx| {
                let d = ev.drag(cx);
                let (from, piece) = (d.from, d.item.piece.clone());
                let at = ev.event.position;
                let next = ev
                    .bounds
                    .contains(&at)
                    .then(|| this.landing(at, from, &piece))
                    .flatten();
                if this.builder.landing != next {
                    this.builder.landing = next;
                    cx.notify();
                }
            }),
        )
        .on_drop(cx.listener(|this, d: &DraggedPiece, window, cx| this.drop_piece(d, window, cx)))
        .children(line)
    }

    fn landing(
        &self,
        at: Point<Pixels>,
        from: Option<BuilderSel>,
        piece: &Piece,
    ) -> Option<Landing> {
        let mut spots = self.builder.inspector.spots();
        spots.retain(|(p, _)| self.sidebar.get(*p).is_some());
        let drawn = self.builder.inspector.segments();
        let own = self.sidebar.alone(piece);
        let row = px(self.sidebar.style.row_h() + 2. * AROUND);
        let height = drawn.height(own).unwrap_or(row);
        // From the middle of its row, when what is held is not what lands.
        let grab = if own.is_some() {
            self.builder.grab
        } else {
            row / 2. - px(AROUND)
        };
        let float = |room: Room| {
            let hangs = self.sidebar.hangs(room.before, piece);
            float(room, at.y - grab - px(AROUND), height, hangs)
        };
        let boxed = |(room, over, under): (Room, Pixels, Pixels)| {
            let body = self.builder.inspector.body.get();
            let side = crate::ui::sp(8.);
            Landing {
                place: Place::Room {
                    before: room.before,
                    over: f32::from(over).round() as u16,
                    under: f32::from(under).round() as u16,
                },
                mark: Bounds::new(
                    point(body.left() + side, room.top + over + px(AROUND)),
                    size(body.size.width - side * 2., height - px(2. * AROUND)),
                ),
            }
        };
        if let Some(l) = drawn.room_at(at.y, own).and_then(float) {
            return Some(boxed(l));
        }
        land(at, &spots, from, |s| {
            let takes = self.sidebar.sections[s].takes(piece);
            (self.beside(s), takes)
        })
        // Past the end of its own room, it stays at that end.
        .or_else(|| {
            let (_, b) = drawn.segments.iter().find(|(s, _)| Some(*s) == own)?;
            drawn.room_at(b.center().y, own).and_then(float).map(boxed)
        })
    }

    /// The bar over the rail while it is being arranged, in place of the
    /// rail's own: undo and redo, what can be added, the look, and the way out.
    pub(super) fn render_arranging_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let history = &self.builder.history;
        let step = |redo: bool, can: bool, cx: &mut Context<Self>| {
            let (id, name, label) = if redo {
                ("arrange-redo", "arrow-turn-forward", t!("arrange-redo"))
            } else {
                ("arrange-undo", "undo", t!("arrange-undo"))
            };
            ui::pointed_icon_button(id, name, 15., label)
                .when(!can, |d| d.opacity(0.35))
                // action: none, a step of this bar's own changes.
                .on_click(cx.listener(move |this, _, _, cx| this.undo_sidebar(redo, cx)))
        };
        let open = |pop: Pop| self.builder.inspector.pop == Some(pop);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ui::BAR_H))
            .pl(crate::ui::sp(8.)
                .max(crate::ui::traffic_lights_inset(window) - px(gap() + self.rail_strip_left())))
            .pr(crate::ui::sp(8.))
            .gap(crate::ui::sp(4.))
            .child(step(false, history.can_undo(), cx))
            .child(step(true, history.can_redo(), cx))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |ev, window, _| {
                        crate::ui::drag_window(ev, window)
                    }),
            )
            .child(
                ui::pointed_icon_button("arrange-add-open", "add01", 15., t!("arrange-add"))
                    .when(open(Pop::Add), |d| d.bg(theme::fill_selected()))
                    // action: none, opens this bar's list.
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_add(window, cx))),
            )
            .child(
                ui::pointed_icon_button("arrange-look", "paint-board", 15., t!("sidebar-look"))
                    .when(open(Pop::Look), |d| d.bg(theme::fill_selected()))
                    // action: none, opens this bar's popover.
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_look(cx))),
            )
            .child(
                ui::button(
                    "arranging-done",
                    t!("arrange-done"),
                    ui::ButtonKind::Primary,
                    true,
                )
                // action: none, ends what this bar is for.
                .on_click(cx.listener(|this, _, _, cx| this.stop_arranging(cx))),
            )
    }
}

/// Where a piece that is dragged would go.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Landing {
    pub place: Place,
    /// The line or the outline that says so, in the window.
    mark: Bounds<Pixels>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Place {
    /// Between two pieces.
    Gap {
        to: BuilderSel,
        /// In a segment of its own, before segment `to.0`.
        apart: bool,
    },
    /// In the empty part, before segment `before`, with this much of it
    /// left over and under the piece.
    Room {
        before: usize,
        over: u16,
        under: u16,
    },
}

const LINE: Pixels = px(2.);

/// The margin and padding a segment has over and under its one piece.
const AROUND: f32 = 4.;

/// The segments as they are on screen, top to bottom.
#[derive(Default)]
pub(super) struct Drawn {
    pub segments: Vec<(usize, Bounds<Pixels>)>,
    pub top: Pixels,
    pub bottom: Pixels,
}

/// An empty part of the sidebar, before segment `before`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    before: usize,
    top: Pixels,
    bottom: Pixels,
}

impl Landing {
    /// Where the top of the segment goes, in the empty part.
    pub fn top(&self) -> Option<Pixels> {
        matches!(self.place, Place::Room { .. }).then(|| self.mark.top() - px(AROUND))
    }
}

impl Drawn {
    pub fn top_of(&self, s: usize) -> Option<Pixels> {
        let (_, b) = self.segments.iter().find(|(t, _)| *t == s)?;
        Some(b.top())
    }

    fn height(&self, s: Option<usize>) -> Option<Pixels> {
        let (_, b) = self.segments.iter().find(|(t, _)| Some(*t) == s)?;
        Some(b.size.height)
    }

    /// The empty part `y` is in. The place of `own`, the segment being
    /// moved, counts as empty.
    fn room_at(&self, y: Pixels, own: Option<usize>) -> Option<Room> {
        let mut top = self.top;
        let mut before = 0;
        for (s, b) in self.segments.iter().filter(|(s, _)| Some(*s) != own) {
            if y >= top && y < b.top() {
                return Some(Room {
                    before: *s,
                    top,
                    bottom: b.top(),
                });
            }
            top = top.max(b.bottom());
            before = s + 1;
        }
        (y >= top && y < self.bottom).then_some(Room {
            before,
            top,
            bottom: self.bottom,
        })
    }

    /// How much is empty right over or under segment `s`.
    pub fn free(&self, s: usize, up: bool) -> Pixels {
        let Some(i) = self.segments.iter().position(|(t, _)| *t == s) else {
            return px(0.);
        };
        let own = self.segments[i].1;
        if up {
            let over = i
                .checked_sub(1)
                .map_or(self.top, |i| self.segments[i].1.bottom());
            own.top() - over
        } else {
            let under = self.segments.get(i + 1).map_or(self.bottom, |s| s.1.top());
            under - own.bottom()
        }
    }
}

/// Where in `room` a segment `height` tall goes with its top near `y`: what
/// is left over it and under it, in whole steps from the side it is measured
/// from, the bottom when it `hangs`. `None` when it does not fit.
fn float(room: Room, y: Pixels, height: Pixels, hangs: bool) -> Option<(Room, Pixels, Pixels)> {
    let step = px(f32::from(crate::sidebar::STEP));
    let free = room.bottom - room.top - height;
    if free < px(-1.) {
        return None;
    }
    let free = free.max(px(0.));
    let over = (y - room.top).clamp(px(0.), free);
    let from = if hangs { free - over } else { over };
    let mut from = (from / step).round() * step;
    // The far end is a place too, though no whole step ends there.
    let near = if hangs { over } else { free - over };
    if from > free || near < step / 2. {
        from = free;
    }
    Some(if hangs {
        (room, free - from, from)
    } else {
        (room, from, free - from)
    })
}

/// The gap closest to `at` among the pieces drawn at `spots`. `segment` says
/// of one whether its pieces are beside each other, and whether it takes the
/// piece. `None` where the piece, from `from`, already is.
fn land(
    at: Point<Pixels>,
    spots: &[(BuilderSel, Bounds<Pixels>)],
    from: Option<BuilderSel>,
    segment: impl Fn(usize) -> (bool, bool),
) -> Option<Landing> {
    // The row the pointer is in comes first, so the empty end of a row of
    // icons belongs to that row and not to the wide piece over it.
    let away = |b: &Bounds<Pixels>| {
        let x = (b.left() - at.x).max(at.x - b.right()).max(px(0.));
        let y = (b.top() - at.y).max(at.y - b.bottom()).max(px(0.));
        (y / px(1.), x / px(1.))
    };
    let (path, near) = spots.iter().min_by(|(p, a), (q, b)| {
        let (a, b) = (away(a), away(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(p.cmp(q))
    })?;
    let (s, i) = *path;
    let (beside, takes) = segment(s);
    if !takes {
        // Over or under the whole row.
        let row = spots
            .iter()
            .filter(|((t, _), _)| *t == s)
            .map(|(_, b)| *b)
            .reduce(|a, b| a.union(&b))?;
        let after = at.y > row.center().y;
        let to = (s + usize::from(after), 0);
        let alone = |t: usize| spots.iter().filter(|((u, _), _)| *u == t).count() == 1;
        let stays = from.is_some_and(|(f, _)| alone(f) && (f + 1 == to.0 || f == to.0));
        return (!stays).then(|| Landing {
            place: Place::Gap { to, apart: true },
            mark: across(row, after),
        });
    }
    let after = if beside {
        at.x > near.center().x
    } else {
        at.y > near.center().y
    };
    let to = (s, i + usize::from(after));
    if from.is_some_and(|f| f == to || (f.0, f.1 + 1) == to) {
        return None;
    }
    let line = if beside {
        let x = if after { near.right() } else { near.left() };
        Bounds::new(
            point(x - LINE / 2., near.top()),
            size(LINE, near.size.height),
        )
    } else {
        across(*near, after)
    };
    Some(Landing {
        place: Place::Gap { to, apart: false },
        mark: line,
    })
}

/// A line over or under `b`, in the gap to the next piece.
fn across(b: Bounds<Pixels>, after: bool) -> Bounds<Pixels> {
    let y = if after {
        b.bottom() + LINE
    } else {
        b.top() - LINE
    };
    Bounds::new(point(b.left(), y - LINE / 2.), size(b.size.width, LINE))
}

/// The outline of a piece in the empty part, where it would be let go.
fn landing_box(at: Bounds<Pixels>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.paint_quad(quad(
                at,
                crate::ui::rad(8.),
                theme::fill_hover(),
                px(1.),
                theme::accent(),
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset_0()
}

/// The line, with a ring at its start.
fn landing_line(line: Bounds<Pixels>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let color = theme::accent();
            window.paint_quad(gpui::fill(line, color).corner_radii(LINE / 2.));
            let ring = px(8.);
            let start = if line.size.width > line.size.height {
                point(line.left(), line.center().y)
            } else {
                point(line.center().x, line.top())
            };
            window.paint_quad(quad(
                Bounds::centered_at(start, size(ring, ring)),
                ring / 2.,
                theme::background(),
                LINE,
                color,
                BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset_0()
}

/// Faint crosses over the empty part of the rail while it is arranged: a
/// place where pieces go.
pub(super) fn empty_marks() -> impl IntoElement {
    const STEP: f32 = 24.;
    const ARM: f32 = 2.;
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window, _| {
            let color = theme::border();
            let mut y = b.top() + px(STEP / 2.);
            while y < b.bottom() {
                let mut x = b.left() + px(STEP / 2.);
                while x < b.right() {
                    let long = px(ARM * 2. + 1.);
                    for (dx, dy, w, h) in [
                        (px(ARM), px(0.), long, px(1.)),
                        (px(0.), px(ARM), px(1.), long),
                    ] {
                        window.paint_quad(gpui::fill(
                            Bounds::new(point(x - dx, y - dy), size(w, h)),
                            color,
                        ));
                    }
                    x += px(STEP);
                }
                y += px(STEP);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// A dashed outline GPUI's own dashes can't give: they grow with the
/// border's width, so at one pixel they are two long with one between and
/// read as a solid line. Arranging should look like another mode.
pub(super) fn dashed_outline(color: Hsla, radius: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window, _| {
            let w = px(1.);
            let r = radius.min(b.size.width / 2.).min(b.size.height / 2.);
            let (x0, y0) = (b.origin.x, b.origin.y);
            let (x1, y1) = (x0 + b.size.width, y0 + b.size.height);
            let none = Pixels::default();
            // The corners are quarter circles, each one a dash of its own.
            let corners = [
                (
                    x0,
                    y0,
                    Corners {
                        top_left: r,
                        top_right: none,
                        bottom_left: none,
                        bottom_right: none,
                    },
                    Edges {
                        top: w,
                        left: w,
                        right: none,
                        bottom: none,
                    },
                ),
                (
                    x1 - r,
                    y0,
                    Corners {
                        top_left: none,
                        top_right: r,
                        bottom_left: none,
                        bottom_right: none,
                    },
                    Edges {
                        top: w,
                        right: w,
                        left: none,
                        bottom: none,
                    },
                ),
                (
                    x0,
                    y1 - r,
                    Corners {
                        top_left: none,
                        top_right: none,
                        bottom_left: r,
                        bottom_right: none,
                    },
                    Edges {
                        bottom: w,
                        left: w,
                        top: none,
                        right: none,
                    },
                ),
                (
                    x1 - r,
                    y1 - r,
                    Corners {
                        top_left: none,
                        top_right: none,
                        bottom_left: none,
                        bottom_right: r,
                    },
                    Edges {
                        bottom: w,
                        right: w,
                        top: none,
                        left: none,
                    },
                ),
            ];
            for (x, y, radii, edges) in corners {
                window.paint_quad(quad(
                    Bounds::new(point(x, y), size(r, r)),
                    radii,
                    gpui::transparent_black(),
                    edges,
                    color,
                    BorderStyle::Solid,
                ));
            }
            for (start, len) in dashes((b.size.width - r * 2.) / px(1.)) {
                for y in [y0, y1 - w] {
                    window.paint_quad(gpui::fill(
                        Bounds::new(point(x0 + r + px(start), y), size(px(len), w)),
                        color,
                    ));
                }
            }
            for (start, len) in dashes((b.size.height - r * 2.) / px(1.)) {
                for x in [x0, x1 - w] {
                    window.paint_quad(gpui::fill(
                        Bounds::new(point(x, y0 + r + px(start)), size(w, px(len))),
                        color,
                    ));
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Where the dashes of a straight side go, as (start, length): about four
/// pixels with three between, a half gap at each end so they stand apart
/// from the corners, stretched a little so the side ends evenly.
fn dashes(len: f32) -> Vec<(f32, f32)> {
    const DASH: f32 = 4.;
    const GAP: f32 = 3.;
    if len < DASH {
        return Vec::new();
    }
    let n = (len / (DASH + GAP)).round().max(1.) as usize;
    let period = len / n as f32;
    (0..n)
        .map(|k| (k as f32 * period + GAP / 2., period - GAP))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// A tall list, a row under it, and a row of three icons at the foot.
    fn drawn() -> Vec<(BuilderSel, Bounds<Pixels>)> {
        vec![
            ((0, 0), at(10., 40., 200., 300.)),
            ((1, 0), at(10., 700., 200., 32.)),
            ((2, 0), at(10., 740., 32., 32.)),
            ((2, 1), at(44., 740., 32., 32.)),
            ((2, 2), at(78., 740., 32., 32.)),
        ]
    }

    fn lands(x: f32, y: f32, from: Option<BuilderSel>, icon: bool) -> Option<(BuilderSel, bool)> {
        land(point(px(x), px(y)), &drawn(), from, |s| {
            (s == 2, s != 2 || icon)
        })
        .map(|l| match l.place {
            Place::Gap { to, apart } => (to, apart),
            Place::Room { .. } => unreachable!("only gaps here"),
        })
    }

    /// The user's own: projects, a bar of profiles and a row at the foot.
    fn rail() -> Drawn {
        Drawn {
            segments: vec![
                (0, at(0., 50., 220., 370.)),
                (1, at(0., 900., 220., 40.)),
                (2, at(0., 940., 220., 40.)),
            ],
            top: px(50.),
            bottom: px(980.),
        }
    }

    #[test]
    fn a_piece_moves_by_steps_through_the_empty_part() {
        let room = rail().room_at(px(300.), Some(0)).unwrap();
        assert_eq!((room.before, room.top, room.bottom), (1, px(50.), px(900.)));
        let at = |y: f32| float(room, px(y), px(370.), false).map(|(_, o, u)| (o, u));
        // Where it is, one step down, and all the way.
        assert_eq!(at(50.), Some((px(0.), px(480.))));
        assert_eq!(at(70.), Some((px(24.), px(456.))));
        assert_eq!(at(2000.), Some((px(480.), px(0.))));
        assert_eq!(at(-90.), Some((px(0.), px(480.))));
    }

    #[test]
    fn a_piece_that_hangs_from_the_bottom_is_measured_from_it() {
        let room = rail().room_at(px(600.), None).unwrap();
        assert_eq!((room.before, room.top), (1, px(420.)));
        let (_, over, under) = float(room, px(700.), px(40.), true).unwrap();
        assert_eq!(under, px(168.));
        assert_eq!(over + under + px(40.), px(480.));
        assert_eq!(float(room, px(500.), px(600.), true), None);
        // Over a piece there is no room.
        assert_eq!(rail().room_at(px(920.), None), None);
    }

    #[test]
    fn a_piece_let_go_over_the_empty_part_lands_in_the_closest_gap() {
        assert_eq!(lands(100., 400., None, true), Some(((0, 1), false)));
        assert_eq!(lands(100., 690., None, true), Some(((1, 0), false)));
        // Past the last icon of the row.
        assert_eq!(lands(190., 756., None, true), Some(((2, 3), false)));
        assert_eq!(lands(46., 756., None, true), Some(((2, 1), false)));
    }

    #[test]
    fn a_piece_over_its_own_place_goes_nowhere() {
        assert_eq!(lands(100., 60., Some((0, 0)), false), None);
        assert_eq!(lands(100., 330., Some((0, 0)), false), None);
        assert_eq!(lands(40., 756., Some((2, 1)), true), None);
    }

    #[test]
    fn a_list_goes_over_or_under_a_row_of_icons_not_in_it() {
        assert_eq!(lands(60., 770., Some((0, 0)), false), Some(((3, 0), true)));
        assert_eq!(lands(60., 742., Some((0, 0)), false), Some(((2, 0), true)));
        // It is right over the row already.
        assert_eq!(lands(60., 742., Some((1, 0)), false), None);
    }

    #[test]
    fn dashes_leave_gaps_and_stay_on_the_side() {
        let d = dashes(100.);
        assert_eq!(d.len(), 14);
        for pair in d.windows(2) {
            let gap = pair[1].0 - (pair[0].0 + pair[0].1);
            assert!((gap - 3.).abs() < 0.01);
        }
        let last = d.last().unwrap();
        assert!(d[0].0 > 0. && last.0 + last.1 < 100.);
        assert!(dashes(2.).is_empty());
    }
}
