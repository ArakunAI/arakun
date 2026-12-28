//! The sidebar's popovers. A click on a piece while arranging, or a
//! right-click on it at any time, opens one beside it with only that
//! piece's options, and a picture that shows what each one does. The bar
//! over the sidebar opens the other two: what can be added, and the look
//! of the whole sidebar. What they change is the builder's to keep
//! (`sidebar_builder`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Anchor, Bounds, Point, canvas};

use super::arrange::dashed_outline;
use super::sidebar_builder::{BuilderSel, DraggedPiece, PinAsk};
use super::*;
use crate::agent::AgentKind;
use crate::input::{InputEvent, TextInput};
use crate::iso::{self, Frame, Mark, Parts, Picture, Slab, Stage, StageEvent, rect};
use crate::sidebar::{
    Collapse, Item, Opt, Path as ItemPath, Piece, Preset, ROWS, Side, Style, Tint, Variant,
};
use crate::t;
use crate::ui::Type;

const WIDTH: f32 = 320.;
/// From the sidebar's edge to the popover, which its arrow crosses.
const AWAY: f32 = 10.;

/// The popover open beside the sidebar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pop {
    /// The piece selected, its arrow at this height when the piece is too
    /// tall for the middle of it to say which one it is.
    Piece(Pixels),
    Add,
    Look,
}

/// A number of the Look popover that can be typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Num {
    Width,
    Rows,
}

/// The popovers' own state, kept in the builder.
#[derive(Default)]
pub(super) struct Inspector {
    pub pop: Option<Pop>,
    /// Counts the popovers opened, so each one enters.
    opened: usize,
    /// The option under the pointer, on its chip or in the picture.
    hot: Option<Opt>,
    /// The look under the pointer, which the picture shows before it is
    /// picked, and whether it shows the sidebar hidden.
    peek: Option<(Style, bool)>,
    stage: Option<(Entity<Stage>, Subscription)>,
    /// Where each piece was drawn last.
    spots: Rc<RefCell<HashMap<ItemPath, Bounds<Pixels>>>>,
    /// Where each segment was drawn last.
    segments: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// Where the segments start, and the whole of what holds them.
    top: Rc<Cell<Pixels>>,
    pub body: Rc<Cell<Bounds<Pixels>>>,
    /// The search of what can be added, and the row the keys are on.
    find: Option<(Entity<TextInput>, Subscription)>,
    row: usize,
    typed: Option<(Num, Entity<TextInput>, Subscription)>,
    /// The sidebar's width when a drag of the Width slider began: the
    /// popover waits there, or the slider would leave the pointer.
    held: Option<f32>,
    /// The height the popover is at.
    at: Pixels,
    /// Where the popover was when its Move up or Move down was first used:
    /// it stays there, so the button is still under the pointer.
    still: Option<Pixels>,
}

/// Something the Add popover lists.
#[derive(Clone)]
enum Addable {
    Piece(Piece),
    Link,
    Command,
    /// The tab on screen.
    Tab(crate::palette::pins::Pin),
    More,
}

impl Inspector {
    pub(super) fn forget_spots(&self) {
        self.spots.borrow_mut().clear();
        self.segments.borrow_mut().clear();
    }

    /// Notes where a segment is drawn.
    pub(super) fn segment(&self, s: usize, el: AnyElement) -> AnyElement {
        let segments = self.segments.clone();
        div()
            .relative()
            .flex_none()
            .child(el)
            .child(noted(move |b| {
                segments.borrow_mut().insert(s, b);
            }))
            .into_any_element()
    }

    /// Takes no room; the segments start where it is.
    pub(super) fn top_mark(&self) -> AnyElement {
        let top = self.top.clone();
        div()
            .relative()
            .flex_none()
            .child(noted(move |b| top.set(b.top())))
            .into_any_element()
    }

    /// Notes the part of the sidebar that holds the segments.
    pub(super) fn body_mark(&self) -> impl IntoElement + use<> {
        let body = self.body.clone();
        noted(move |b| body.set(b))
    }

    /// The segments drawn, top to bottom, and where they can be.
    pub(super) fn segments(&self) -> super::arrange::Drawn {
        let mut segments: Vec<_> = self
            .segments
            .borrow()
            .iter()
            .map(|(s, b)| (*s, *b))
            .collect();
        segments.sort_by_key(|(s, _)| *s);
        super::arrange::Drawn {
            segments,
            top: self.top.get(),
            bottom: self.body.get().bottom(),
        }
    }

    /// Where the pieces are drawn, in the window.
    pub(super) fn spots(&self) -> Vec<(ItemPath, Bounds<Pixels>)> {
        self.spots.borrow().iter().map(|(p, b)| (*p, *b)).collect()
    }
}

impl Addable {
    fn icon(&self) -> &'static str {
        match self {
            Addable::Piece(p) => p.icon(),
            Addable::Link => "link01",
            Addable::Command => "computer-terminal01",
            Addable::Tab(pin) => pin.own_icon().unwrap_or("pin"),
            Addable::More => "dashboard-square01",
        }
    }

    fn label(&self) -> SharedString {
        match self {
            Addable::Piece(p) => p.label().into(),
            Addable::Link => t!("arrange-link"),
            Addable::Command => t!("arrange-command"),
            Addable::Tab(_) => t!("arrange-this-tab"),
            Addable::More => t!("arrange-more"),
        }
    }

    fn blurb(&self) -> SharedString {
        match self {
            Addable::Piece(p) => p.blurb(),
            Addable::Link => t!("arrange-link-blurb"),
            Addable::Command => t!("arrange-command-blurb"),
            Addable::Tab(pin) => pin.label.clone().into(),
            Addable::More => t!("arrange-more-blurb"),
        }
    }
}

/// How far along `range` a value is, and back.
fn along(v: f32, lo: f32, hi: f32) -> f32 {
    ((v - lo) / (hi - lo)).clamp(0., 1.)
}

impl Shell {
    // ── Opening and closing ─────────────────────────────────────────────

    /// Notes where a piece is drawn, for its popover to point at.
    pub(super) fn spot(&self, at: ItemPath, el: AnyElement) -> AnyElement {
        let spots = self.builder.inspector.spots.clone();
        div()
            .relative()
            .flex_none()
            .child(el)
            .child(noted(move |b| {
                spots.borrow_mut().insert(at, b);
            }))
            .into_any_element()
    }

    /// Moves a piece one step without dragging it, from its popover.
    fn nudge_piece(&mut self, path: ItemPath, up: bool, cx: &mut Context<Self>) {
        let Some(piece) = self.sidebar.get(path).map(|i| i.piece.clone()) else {
            return;
        };
        let free = self.builder.inspector.segments().free(path.0, up);
        let mut next = self.sidebar.clone();
        if next.nudge(path, up, f32::from(free).max(0.) as u16) {
            self.change_sidebar(cx, |s| *s = next);
            self.builder.sel = self.sidebar.find(&piece);
            let i = &mut self.builder.inspector;
            i.still.get_or_insert(i.at);
        }
    }

    fn open_pop(&mut self, pop: Pop, cx: &mut Context<Self>) {
        self.menu = None;
        self.close_pop(cx);
        let i = &mut self.builder.inspector;
        i.pop = Some(pop);
        i.opened += 1;
        cx.notify();
    }

    /// Closes the popover, if one is open.
    pub(super) fn close_pop(&mut self, cx: &mut Context<Self>) -> bool {
        let i = &mut self.builder.inspector;
        if i.pop.take().is_none() {
            return false;
        }
        (i.hot, i.peek, i.find, i.typed, i.held, i.row) = (None, None, None, None, None, 0);
        i.still = None;
        self.builder.prompt = None;
        self.builder.flash = None;
        if let Some((stage, _)) = &self.builder.inspector.stage {
            stage.update(cx, |s, _| s.clear());
        }
        cx.notify();
        true
    }

    /// Opens the options of the piece at `path`, or closes them when they
    /// are open already. `at` is where it was clicked.
    pub(super) fn inspect(&mut self, path: ItemPath, at: Point<Pixels>, cx: &mut Context<Self>) {
        let same = self.builder.sel == Some(path)
            && matches!(self.builder.inspector.pop, Some(Pop::Piece(_)));
        if same {
            self.close_pop(cx);
            self.builder.sel = None;
            return;
        }
        self.open_pop(Pop::Piece(at.y), cx);
        self.builder.sel = Some(path);
    }

    /// Opens the options of the list of projects, which has no row of its own
    /// to right-click.
    pub(super) fn inspect_projects(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(path) = self.sidebar.find(&Piece::projects()) {
            self.inspect(path, at, cx);
        }
    }

    pub(super) fn toggle_look(&mut self, cx: &mut Context<Self>) {
        if self.builder.inspector.pop == Some(Pop::Look) {
            self.close_pop(cx);
        } else {
            self.open_pop(Pop::Look, cx);
        }
    }

    pub(super) fn toggle_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.builder.inspector.pop == Some(Pop::Add) {
            self.close_pop(cx);
            return;
        }
        self.open_pop(Pop::Add, cx);
        let input = cx.new(|cx| TextInput::new(t!("arrange-find"), cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::Changed => this.builder.inspector.row = 0,
                InputEvent::Submit => {
                    let row = this.builder.inspector.row;
                    if let Some(what) = this.addable(cx).into_iter().nth(row) {
                        this.add(what, window, cx);
                    }
                }
                InputEvent::Cancel => {
                    this.close_pop(cx);
                }
                _ => return,
            }
            cx.notify();
        });
        window.focus(&input.focus_handle(cx), cx);
        self.builder.inspector.find = Some((input, sub));
    }

    /// The arrows go over the rows of the Add popover.
    pub(super) fn pop_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.builder.inspector.pop != Some(Pop::Add) || self.builder.prompt.is_some() {
            return false;
        }
        let last = self.addable(cx).len().saturating_sub(1);
        let row = &mut self.builder.inspector.row;
        match key {
            "down" => *row = (*row + 1).min(last),
            "up" => *row = row.saturating_sub(1),
            _ => return false,
        }
        cx.notify();
        true
    }

    // ── Options ─────────────────────────────────────────────────────────

    fn options_at(&self, path: ItemPath) -> Vec<Opt> {
        let mut options = self
            .sidebar
            .options(path, crate::tab_layout::current().tree());
        if self.own_look() {
            // Without the groups there would be no profile to have it.
            options.retain(|o| *o != Opt::Profiles);
        }
        options
    }

    fn option_on(&self, path: ItemPath, opt: Opt) -> bool {
        let layout = crate::tab_layout::current();
        match opt {
            Opt::Sessions => layout.tree(),
            Opt::TwoLines => layout.titles == crate::tab_layout::LongTitles::TwoLines,
            _ => self.sidebar.shows(path, opt),
        }
    }

    fn flip_option(&mut self, path: ItemPath, opt: Opt, cx: &mut Context<Self>) {
        use crate::tab_layout::{LongTitles, SessionsIn, current};
        let on = !self.option_on(path, opt);
        match opt {
            // These two are the tabs' settings: they are kept there, and
            // Settings shows them too.
            Opt::Sessions => {
                let layout = current().with(|l| {
                    l.sessions_in = match (on, l.pinned_bar()) {
                        (false, _) => SessionsIn::TitleBar,
                        (true, true) => SessionsIn::Sidebar,
                        (true, false) => SessionsIn::Both,
                    }
                });
                self.apply_tab_layout(layout, None, cx);
            }
            Opt::TwoLines => {
                let titles = if on {
                    LongTitles::TwoLines
                } else {
                    LongTitles::Cut
                };
                let layout = current().with(|l| l.titles = titles);
                self.apply_tab_layout(layout, None, cx);
            }
            _ => self.change_sidebar(cx, |s| s.set_option(path, opt, on)),
        }
        cx.notify();
    }

    fn stage(&mut self, cx: &mut Context<Self>) -> Entity<Stage> {
        if let Some((stage, _)) = &self.builder.inspector.stage {
            return stage.clone();
        }
        let stage = Stage::new(cx);
        let sub = cx.subscribe(&stage, |this, _, ev: &StageEvent, cx| match ev {
            StageEvent::Over(opt) => {
                this.builder.inspector.hot = *opt;
                cx.notify();
            }
            StageEvent::Pick(opt) => {
                if let Some(path) = this.builder.sel {
                    this.flip_option(path, *opt, cx);
                }
            }
        });
        self.builder.inspector.stage = Some((stage.clone(), sub));
        stage
    }

    // ── Drawing ─────────────────────────────────────────────────────────

    /// The popover open now, with its arrow. `None` when there is none.
    pub(super) fn render_pop(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pop = self.builder.inspector.pop?;
        let (body, at) = match pop {
            Pop::Piece(clicked) => {
                let path = self.builder.sel?;
                let item = self.sidebar.get(path)?.clone();
                let spot = self.builder.inspector.spots.borrow().get(&path).copied();
                let at = spot
                    .filter(|b| b.size.height < px(80.))
                    .map_or(clicked, |b| b.center().y);
                (self.render_piece_pop(path, &item, cx), at)
            }
            Pop::Add => (self.render_add_pop(cx), self.bar_middle()),
            Pop::Look => (self.render_look_pop(cx), self.bar_middle()),
        };
        let view = window.viewport_size();
        let left = self.sidebar.style.side == Side::Left;
        let shown = self.builder.inspector.held;
        let edge = px(super::gap() + shown.unwrap_or_else(|| self.rail_width()));
        // Clear of the popover's corners, wherever the window holds it.
        let at = at.clamp(px(30.), view.height - px(30.));
        self.builder.inspector.at = at;
        let still = self.builder.inspector.still.unwrap_or(at);
        // Pointing at a piece that went past the popover's end says nothing.
        let points = (at - still).abs() < px(90.);
        let x = if left {
            edge + px(AWAY)
        } else {
            view.width - edge - px(AWAY)
        };
        let panel = div()
            .id("sidebar-pop")
            .role(gpui::Role::Dialog)
            .occlude()
            .w(px(WIDTH))
            .max_h(view.height - px(16.))
            // Look scrolls between its header and its footer.
            .map(|d| match pop {
                Pop::Look => d.overflow_hidden(),
                _ => d.overflow_y_scroll(),
            })
            .flex()
            .flex_col()
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .bg(theme::dialog())
            .shadow_xl()
            .on_mouse_down_out(
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    // The sidebar's own clicks say what opens next.
                    let w = window.viewport_size().width;
                    let over_rail = if left {
                        ev.position.x < edge
                    } else {
                        ev.position.x > w - edge
                    };
                    if !over_rail {
                        this.close_pop(cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.release_pop(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.release_pop(cx)),
            )
            .child(body);
        let panel = ui::motion::enter(
            panel,
            ("sidebar-pop-in", self.builder.inspector.opened),
            ui::motion::From::Below,
            6.,
            ui::motion::FAST,
        );
        let arrow = gpui::deferred(
            div()
                .absolute()
                .left(if left { x - px(ARROW) } else { x - px(1.) })
                .top(at - px(ARROW))
                .w(px(ARROW + 1.))
                .h(px(ARROW * 2.))
                .child(arrow(left)),
        )
        .with_priority(1);
        let placed = gpui::deferred(
            gpui::anchored()
                .anchor(if left {
                    Anchor::LeftCenter
                } else {
                    Anchor::RightCenter
                })
                .position(gpui::point(x, still))
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        );
        let backdrop = (!self.arranging()).then(|| {
            // As a menu's: the click that closes it does nothing else.
            div()
                .id("sidebar-pop-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_pop(cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.close_pop(cx);
                    }),
                )
        });
        Some(
            div()
                .absolute()
                .inset_0()
                .children(backdrop)
                .child(placed)
                .when(points, |d| d.child(arrow))
                .into_any_element(),
        )
    }

    /// The Width slider was let go: the popover goes back to the edge.
    fn release_pop(&mut self, cx: &mut Context<Self>) {
        if self.builder.inspector.held.take().is_some() {
            cx.notify();
        }
    }

    /// The middle of the bar over the sidebar.
    fn bar_middle(&self) -> Pixels {
        crate::ui::window_gap_px() + px(ui::BAR_H / 2.)
    }

    /// The options of one piece.
    fn render_piece_pop(
        &mut self,
        path: ItemPath,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hot = self.builder.inspector.hot;
        let options = self.options_at(path);
        let name: SharedString = match item.piece {
            // The card and the line are one piece here.
            Piece::Usage { .. } => t!("sidebar-piece-usage"),
            _ => item.piece.label().into(),
        };
        let picture = Picture::Parts(self.piece_parts(path, item, &options, &name));
        let stage = self.stage(cx);
        // Another set of parts is another picture, not a move of this one.
        let key = format!("{path:?} {name} {}", options.contains(&Opt::Envs));
        stage.update(cx, |s, _| s.show(&key, picture, hot));
        let hide = ui::pointed_icon_button("pop-hide", "view-off", 15., t!("sidebar-menu-hide"))
            // action: none, takes out the piece this popover is about.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_pop(cx);
                if this.arranging() {
                    this.change_sidebar(cx, |s| {
                        s.remove(path);
                    });
                    this.clear_builder_selection();
                } else {
                    this.hide_rail_item(path, cx);
                }
            }));
        // What dragging does, for who would rather not drag.
        let step = |up: bool| {
            let (id, name, label) = if up {
                ("pop-up", "arrow-up01", t!("menu-move-up"))
            } else {
                ("pop-down", "arrow-down01", t!("menu-move-down"))
            };
            ui::pointed_icon_button(id, name, 15., label)
                // action: none, moves the piece this popover is about.
                .on_click(cx.listener(move |this, _, _, cx| this.nudge_piece(path, up, cx)))
        };
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(2.))
            .when(self.arranging(), |d| d.child(step(true)).child(step(false)))
            .child(hide);
        let chips = options.iter().map(|&opt| {
            let on = self.option_on(path, opt);
            ui::option_chip(("pop-opt", opt as usize), opt.label(), on, hot == Some(opt))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.builder.inspector.hot = over.then_some(opt);
                    cx.notify();
                }))
                // action: none, an option of the piece picked here.
                .on_click(cx.listener(move |this, _, _, cx| this.flip_option(path, opt, cx)))
        });
        let chips: Vec<_> = chips.collect();
        let plans = matches!(item.piece, Piece::Usage { .. }).then(|| {
            let chips = AgentKind::WITH_PLAN
                .into_iter()
                .enumerate()
                .map(|(i, agent)| {
                    let on = usage_card::rail_shows(agent);
                    ui::option_chip(("pop-plan", i), agent.label(), on, false)
                        // action: none, an option of the piece picked here.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            usage_card::set_rail_shows(agent, !on);
                            this.save(cx);
                            cx.notify();
                        }))
                });
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .child(heading(t!("sidebar-pop-plans"), None))
                .child(chip_row(chips.collect()))
        });
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(12.))
            .p(crate::ui::sp(12.))
            .child(head(item.piece.icon(), name, item.piece.blurb(), Some(end)))
            .child(iso::stage(&stage))
            .when(!chips.is_empty(), |d| d.child(chip_row(chips)))
            .children(plans)
            .when(!self.arranging(), |d| {
                d.child(
                    div()
                        .pt(crate::ui::sp(6.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .child(
                            ui::menu_item(
                                "pop-arrange",
                                "drag-drop-vertical",
                                t!("arrange-sidebar"),
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    let _ = this.run_action(
                                        Act::CustomizeSidebar,
                                        Caller::Person,
                                        None,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    /// The first projects of the list, for the pictures: name, icon, color.
    fn sample_projects(&self) -> Vec<(String, u64, Hsla)> {
        let shown: Vec<usize> = match self.profiles.active() {
            Some(p) if self.sidebar.profiles() => self.profile_projects(p),
            _ => (0..self.projects.len()).collect(),
        };
        shown
            .into_iter()
            .filter_map(|i| self.projects.get(i))
            .take(3)
            .map(|p| (p.name.to_string(), p.icon, gpui::rgb(p.logo).into()))
            .collect()
    }

    /// A piece taken apart: a slab for each thing an option shows.
    fn piece_parts(&self, path: ItemPath, item: &Item, options: &[Opt], name: &str) -> Parts {
        let (text, soft, faint) = (theme::text(), theme::text_muted(), theme::text_subtle());
        let on = |opt: Opt| self.option_on(path, opt);
        let slab = |opt: Option<Opt>, at, marks| Slab {
            opt,
            on: opt.is_none_or(on),
            at,
            marks,
            tray: false,
        };
        let words = |x, y, size, color, s: &str, w| Mark::text(x, y, size, color, s, w);
        match &item.piece {
            Piece::Projects { .. } => {
                let projects = self.sample_projects();
                let project = |i: usize| projects.get(i).cloned();
                let row = |i: usize, y: f32| -> Vec<Mark> {
                    let Some((name, bits, color)) = project(i) else {
                        return Vec::new();
                    };
                    vec![
                        Mark::Pixels {
                            x: 8.,
                            y,
                            unit: 1.75,
                            color,
                            bits,
                        },
                        words(30., y + 11.3, 12., text, &name, 160.),
                    ]
                };
                let group = match self.profiles.active() {
                    Some(p) => p.name.clone(),
                    None => t!("sidebar-segment-profiles").to_string(),
                };
                let mut slabs = vec![
                    slab(
                        Some(Opt::Profiles),
                        rect(10., 8., 112., 25., 7.),
                        vec![words(10., 17.5, 15., text, &group, 94.)],
                    ),
                    slab(None, rect(10., 41., 208., 22., 6.), row(0, 4.)),
                ];
                let mut rest: Vec<Mark> = row(1, 4.);
                rest.extend(row(2, 22.));
                if options.contains(&Opt::Envs) {
                    slabs.extend([
                        slab(
                            Some(Opt::Envs),
                            rect(28., 71., 126., 20., 6.),
                            vec![
                                Mark::Icon {
                                    x: 7.,
                                    y: 4.,
                                    size: 12.,
                                    color: faint,
                                    name: "git-branch",
                                },
                                words(25., 14., 11.5, soft, &t!("sidebar-pop-sample-env"), 94.),
                            ],
                        ),
                        slab(
                            Some(Opt::Changes),
                            rect(160., 71., 58., 20., 6.),
                            vec![
                                words(8., 14., 11., theme::success().into(), "+72", 24.),
                                words(34., 14., 11., faint, "−4", 20.),
                            ],
                        ),
                        Slab {
                            on: !on(Opt::OnlyOpen),
                            ..slab(Some(Opt::OnlyOpen), rect(10., 99., 208., 42., 7.), rest)
                        },
                    ]);
                    return Parts {
                        size: (228., 152.),
                        slabs,
                    };
                }
                // The tree: a session under its project, its title on one
                // line or on two.
                let sessions = options.contains(&Opt::Sessions).then_some(Opt::Sessions);
                slabs.extend([
                    slab(
                        sessions,
                        rect(28., 69., 190., 20., 6.),
                        vec![
                            Mark::Icon {
                                x: 7.,
                                y: 4.,
                                size: 12.,
                                color: faint,
                                name: "message-multiple01",
                            },
                            words(25., 14., 11.5, soft, &t!("sidebar-pop-sample-title"), 158.),
                        ],
                    ),
                    slab(
                        Some(Opt::TwoLines),
                        rect(28., 92., 120., 18., 6.),
                        vec![words(
                            25.,
                            13.,
                            11.5,
                            soft,
                            &t!("sidebar-pop-sample-rest"),
                            90.,
                        )],
                    ),
                    slab(None, rect(10., 116., 208., 42., 7.), rest),
                ]);
                Parts {
                    size: (228., 167.),
                    slabs,
                }
            }
            Piece::ProfileBar => {
                let list: Vec<_> = self.profiles.list.iter().take(2).collect();
                let mut slabs = vec![slab(
                    Some(Opt::AllProjects),
                    rect(10., 10., 30., 30., 15.),
                    vec![Mark::Icon {
                        x: 8.,
                        y: 8.,
                        size: 14.,
                        color: soft,
                        name: "dashboard-square01",
                    }],
                )];
                let mut x = 48.;
                for p in list {
                    let first = self.profile_projects(p).first().map(|&i| &self.projects[i]);
                    let icon = match first {
                        Some(p) => Mark::Pixels {
                            x: 8.,
                            y: 8.,
                            unit: 1.75,
                            color: gpui::rgb(p.logo).into(),
                            bits: p.icon,
                        },
                        None => Mark::Icon {
                            x: 8.,
                            y: 8.,
                            size: 14.,
                            color: soft,
                            name: "folder01",
                        },
                    };
                    slabs.push(slab(None, rect(x, 10., 30., 30., 15.), vec![icon]));
                    slabs.push(slab(
                        Some(Opt::Names),
                        rect(x + 34., 14., 62., 22., 7.),
                        vec![words(8., 15.3, 11.5, text, &p.name, 48.)],
                    ));
                    x += 104.;
                }
                Parts {
                    size: (x + 2., 50.),
                    slabs,
                }
            }
            Piece::Usage { .. } if options.contains(&Opt::Card) => {
                let bar = |opt, y: f32, label: SharedString, full: f32, pct: &str| {
                    slab(
                        Some(opt),
                        rect(16., y, 190., 23., 6.),
                        vec![
                            words(9., 15.6, 11.5, soft, &label, 34.),
                            Mark::Bar {
                                at: rect(46., 9., 84., 5., 2.5),
                                color: theme::text_faint(),
                            },
                            Mark::Bar {
                                at: rect(46., 9., 84. * full, 5., 2.5),
                                color: text,
                            },
                            words(148., 15.6, 11.5, text, pct, 40.),
                        ],
                    )
                };
                let card = Slab {
                    tray: true,
                    ..slab(Some(Opt::Card), rect(7., 7., 208., 78., 9.), Vec::new())
                };
                Parts {
                    size: (222., 92.),
                    slabs: vec![
                        card,
                        bar(
                            Opt::FiveHour,
                            15.,
                            t!("usage-window-short-five-hour"),
                            0.3,
                            "16%",
                        ),
                        bar(Opt::Weekly, 53., t!("usage-window-short-week"), 0.5, "41%"),
                    ],
                }
            }
            Piece::User if options.contains(&Opt::Picture) => Parts {
                size: (218., 66.),
                slabs: vec![
                    slab(
                        Some(Opt::Picture),
                        rect(10., 10., 46., 46., 23.),
                        vec![Mark::Icon {
                            x: 12.,
                            y: 12.,
                            size: 22.,
                            color: text,
                            name: "user",
                        }],
                    ),
                    slab(
                        Some(Opt::Name),
                        rect(66., 10., 104., 21., 6.),
                        vec![words(
                            9.,
                            15.,
                            12.5,
                            text,
                            &t!("sidebar-pop-sample-name"),
                            88.,
                        )],
                    ),
                    slab(
                        Some(Opt::SignIn),
                        rect(66., 36., 142., 20., 6.),
                        vec![words(
                            9.,
                            14.,
                            11.5,
                            soft,
                            &t!("sidebar-pop-sample-sign-in"),
                            126.,
                        )],
                    ),
                ],
            },
            piece => {
                // A small piece: its icon, its name, and what goes at its end.
                let end = options.iter().copied().find(|o| *o != Opt::Icons);
                let wide = if end == Some(Opt::Shortcut) { 58. } else { 30. };
                let end_w = if end.is_some() { wide + 6. } else { 0. };
                let mut slabs = vec![
                    slab(
                        None,
                        rect(8., 8., 30., 30., 7.),
                        vec![Mark::Icon {
                            x: 8.,
                            y: 8.,
                            size: 14.,
                            color: soft,
                            name: piece.icon(),
                        }],
                    ),
                    Slab {
                        opt: options.contains(&Opt::Icons).then_some(Opt::Icons),
                        on: !on(Opt::Icons),
                        ..slab(
                            None,
                            rect(44., 8., 154. - end_w, 30., 7.),
                            vec![words(11., 19.5, 13., text, name, 132. - end_w)],
                        )
                    },
                ];
                if let Some(opt) = end {
                    let mark = match opt {
                        Opt::Shortcut => {
                            let keys = if *piece == Piece::Search {
                                "Ctrl+K"
                            } else {
                                "Ctrl+,"
                            };
                            let keys = crate::platform::shortcut_label(keys);
                            words(9., 19.5, 12.5, soft, &keys, 44.)
                        }
                        Opt::Dot => Mark::Bar {
                            at: rect(10.5, 10.5, 9., 9., 4.5),
                            color: text,
                        },
                        _ => words(11.5, 19.8, 13., text, "1", 20.),
                    };
                    let at = rect(198. - wide, 8., wide, 30., 7.);
                    slabs.push(slab(Some(opt), at, vec![mark]));
                }
                Parts {
                    size: (206., 46.),
                    slabs,
                }
            }
        }
    }

    // ── Adding ──────────────────────────────────────────────────────────

    /// What the sidebar does not hold yet and the search asks for.
    fn addable(&self, cx: &mut Context<Self>) -> Vec<Addable> {
        let mut out: Vec<Addable> = [
            Piece::Search,
            Piece::projects(),
            Piece::active(),
            Piece::Sessions,
            Piece::NewSession,
            Piece::WorkChats,
            Piece::ProfileBar,
            Piece::User,
            Piece::usage(),
            Piece::MoreViews,
            Piece::Help,
            Piece::Running,
            Piece::Settings,
            Piece::Mascot,
        ]
        .into_iter()
        .filter(|p| !self.sidebar.has(p))
        // Without profiles its row of icons would be empty.
        .filter(|p| *p != Piece::ProfileBar || self.sidebar.profiles())
        // With profiles the tabs are not drawn: All projects lists Chats.
        .filter(|p| *p != Piece::WorkChats || !self.sidebar.profiles())
        .map(Addable::Piece)
        .collect();
        for view in self.sidebar.hidden_views() {
            let piece = Piece::view(view);
            if self.rail_shows(&piece, cx) {
                out.push(Addable::Piece(piece));
            }
        }
        out.extend([Addable::Link, Addable::Command]);
        // "This tab" needs a project: with none there is no tab to pin.
        if self.has_projects() {
            out.extend(self.tab_pin().map(Addable::Tab));
        }
        out.push(Addable::More);
        let find = self.builder.inspector.find.as_ref();
        let asked = find.map_or_else(String::new, |(input, _)| {
            input.read(cx).text().trim().to_lowercase()
        });
        out.retain(|a| {
            asked.is_empty()
                || a.label().to_lowercase().contains(&asked)
                || a.blurb().to_lowercase().contains(&asked)
        });
        // A name that starts with what was typed is what was meant.
        if !asked.is_empty() {
            out.sort_by_key(|a| !a.label().to_lowercase().starts_with(&asked));
        }
        out
    }

    fn add(&mut self, what: Addable, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            Addable::Piece(piece) => {
                self.add_piece(piece, cx);
                // The next one down takes its row.
                let last = self.addable(cx).len().saturating_sub(1);
                let row = &mut self.builder.inspector.row;
                *row = (*row).min(last);
            }
            Addable::Link => self.ask_pin(PinAsk::Url, window, cx),
            Addable::Command => self.ask_pin(PinAsk::Command, window, cx),
            Addable::Tab(pin) => self.add_pin(pin, cx),
            Addable::More => {
                self.close_pop(cx);
                self.open_tab_settings(window, cx);
            }
        }
        cx.notify();
    }

    fn render_add_pop(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.addable(cx);
        let row = self.builder.inspector.row.min(list.len().saturating_sub(1));
        let field = match (&self.builder.prompt, &self.builder.inspector.find) {
            (Some(prompt), _) => Some(prompt.input.clone()),
            (None, Some((find, _))) => Some(find.clone()),
            _ => None,
        };
        let asking = self.builder.prompt.is_some();
        let rows: Vec<AnyElement> = list
            .into_iter()
            .enumerate()
            .map(|(i, what)| self.render_addable(i, what, i == row, cx))
            .collect();
        let none = rows.is_empty();
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(12.))
            .p(crate::ui::sp(12.))
            .child(head(
                "add01",
                t!("arrange-add-title"),
                t!("arrange-add-blurb"),
                None,
            ))
            .children(field.map(|input| ui::field().w_full().child(input)))
            .when_some(self.builder.flash.clone(), |d, note| {
                d.child(ui::text(Type::Caption, theme::text_subtle(), note))
            })
            .when(!asking, |d| {
                d.child(
                    div()
                        .id("arrange-add-list")
                        .role(gpui::Role::ListBox)
                        .aria_label(t!("arrange-add-title"))
                        .flex()
                        .flex_col()
                        .gap(crate::ui::sp(2.))
                        .max_h(px(380.))
                        .overflow_y_scroll()
                        .children(rows)
                        .when(none, |d| {
                            d.child(
                                ui::text(
                                    Type::Label,
                                    theme::text_subtle(),
                                    t!("arrange-find-none"),
                                )
                                .p(crate::ui::sp(8.)),
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn render_addable(
        &self,
        i: usize,
        what: Addable,
        here: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = what.label();
        // A view this version just added, until arranging ends.
        let new =
            matches!(&what, Addable::Piece(Piece::View { view }) if self.sidebar.is_new(*view));
        let dragged = match &what {
            Addable::Piece(p) => Some(DraggedPiece {
                from: None,
                item: Item::new(p.clone()),
                title: label.clone(),
                offset: Point::default(),
            }),
            _ => None,
        };
        div()
            .id(("arrange-add", i))
            .map(|d| ui::labelled(d, gpui::Role::ListBoxOption, label.clone()))
            .aria_selected(here)
            .flex()
            .items_center()
            .gap(crate::ui::sp(12.))
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(6.))
            .rounded(crate::ui::rad(crate::ui::RADIUS))
            .cursor_pointer()
            .when(here, |d| d.bg(theme::fill_hover()))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over && this.builder.inspector.row != i {
                    this.builder.inspector.row = i;
                    cx.notify();
                }
            }))
            .child(icon(what.icon(), 16.).text_color(theme::text_subtle()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .child(ui::text(Type::Body, theme::text(), label).truncate())
                            .when(new, |d| {
                                d.child(div().size(px(6.)).rounded_full().bg(theme::active()))
                            }),
                    )
                    .child(ui::text(Type::Caption, theme::text_subtle(), what.blurb()).truncate()),
            )
            .when(here, |d| {
                d.child(icon("add01", 14.).text_color(theme::text_muted()))
            })
            // action: none, adds what this row names.
            .on_click(cx.listener(move |this, _, window, cx| this.add(what.clone(), window, cx)))
            .when_some(dragged, |d, dragged| {
                let shell = cx.entity().downgrade();
                d.on_drag(dragged, move |d, offset, _, cx| {
                    let _ = shell.update(cx, |this, _| {
                        this.builder.lifted = None;
                        this.builder.landing = None;
                        this.builder.grab = px(0.);
                    });
                    cx.new(|_| DraggedPiece {
                        offset,
                        ..d.clone()
                    })
                })
            })
            .into_any_element()
    }

    // ── The look of the whole sidebar ───────────────────────────────────

    fn set_style(&mut self, f: impl FnOnce(&mut Style), cx: &mut Context<Self>) {
        self.builder.inspector.peek = None;
        self.change_sidebar(cx, |s| f(&mut s.style));
    }

    fn number(&self, num: Num) -> f32 {
        match num {
            Num::Width => self.rail.width,
            Num::Rows => self.sidebar.style.row_h(),
        }
    }

    fn set_number(&mut self, num: Num, v: f32, cx: &mut Context<Self>) {
        match num {
            Num::Width => {
                let w = v.clamp(RAIL_W_RANGE.start, RAIL_W_RANGE.end).round();
                self.set_rail_width(w, cx);
            }
            Num::Rows => {
                let rows = v.clamp(f32::from(*ROWS.start()), f32::from(*ROWS.end()));
                // A drag is one step to undo, not one for each pixel of it.
                self.drag_sidebar(cx, |s| s.style.rows = Some(rows.round() as u8));
            }
        }
    }

    /// Makes a number a field, until Enter or a click elsewhere.
    fn type_number(&mut self, num: Num, window: &mut Window, cx: &mut Context<Self>) {
        let now = format!("{:.0}", self.number(num));
        let input = cx.new(|cx| {
            let mut i = TextInput::new("", cx).mono();
            i.set_text(now, cx);
            i
        });
        let sub = cx.subscribe(&input, move |this, input, ev: &InputEvent, cx| {
            match ev {
                InputEvent::Submit => {
                    if let Ok(v) = input.read(cx).text().trim().parse::<f32>() {
                        this.set_number(num, v, cx);
                    }
                    this.builder.inspector.typed = None;
                }
                InputEvent::Cancel => this.builder.inspector.typed = None,
                _ => return,
            }
            cx.notify();
        });
        window.focus(&input.focus_handle(cx), cx);
        self.builder.inspector.typed = Some((num, input, sub));
        cx.notify();
    }

    fn render_number(&self, num: Num, cx: &mut Context<Self>) -> AnyElement {
        let (id, name, lo, hi, step) = match num {
            Num::Width => (
                "look-width",
                t!("customize-width"),
                RAIL_W_RANGE.start,
                RAIL_W_RANGE.end,
                4.,
            ),
            Num::Rows => (
                "look-rows",
                t!("sidebar-look-rows"),
                f32::from(*ROWS.start()),
                f32::from(*ROWS.end()),
                1.,
            ),
        };
        let v = self.number(num);
        let t = along(v, lo, hi);
        let shell = cx.entity().downgrade();
        let typed = self.builder.inspector.typed.as_ref();
        let value = match typed.filter(|(n, ..)| *n == num) {
            Some((_, input, _)) => div()
                .w(px(56.))
                .child(ui::field().w_full().child(input.clone()))
                .into_any_element(),
            None => div()
                .id((id, 1usize))
                .map(|d| ui::labelled(d, gpui::Role::Button, name.clone()))
                .map(ui::focusable)
                .min_w(px(40.))
                .flex()
                .justify_end()
                .px(crate::ui::sp(4.))
                .py(crate::ui::sp(2.))
                // Its digits still end where the slider does.
                .mr(-crate::ui::sp(4.))
                .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
                .cursor_text()
                .hover(|s| s.bg(theme::fill_hover()))
                .ty(Type::Mono)
                .text_color(theme::text())
                .child(format!("{v:.0}"))
                // action: none, types the number of this slider.
                .on_click(cx.listener(move |this, _, window, cx| this.type_number(num, window, cx)))
                .into_any_element(),
        };
        let marks = ((hi - lo) / step).round() as usize;
        // No more marks than read as marks.
        let marks = if marks > 24 { marks / 2 } else { marks };
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(4.))
            .child(heading(name, Some(value)))
            .child(ui::slider(
                id,
                t,
                div().h_full().w(gpui::relative(t)).bg(theme::text()),
                theme::dialog(),
                move |t, _, cx| {
                    let v = ((lo + t * (hi - lo)) / step).round() * step;
                    let _ = shell.update(cx, |this, cx| {
                        if (this.number(num) - v).abs() > 0.5 {
                            if num == Num::Width {
                                let now = this.rail_width();
                                this.builder.inspector.held.get_or_insert(now);
                            }
                            this.set_number(num, v, cx);
                        }
                    });
                },
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px(crate::ui::sp(8.))
                    .children((0..=marks).map(|_| div().w(px(1.)).h(px(4.)).bg(theme::border()))),
            )
            .into_any_element()
    }

    /// A choice as pictures side by side: the name of the one in use, and
    /// a tile for each. The pointer on a tile shows it in the big picture.
    #[allow(clippy::type_complexity)]
    fn render_tiles<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        title: SharedString,
        choices: [(T, SharedString); 3],
        current: T,
        set: fn(&mut Style, T),
        hidden: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style = self.sidebar.style;
        let name = choices
            .iter()
            .find(|(v, _)| *v == current)
            .map(|(_, n)| n.clone());
        let mut row = div()
            .id((id, 9usize))
            .flex()
            .gap(crate::ui::sp(8.))
            .role(gpui::Role::RadioGroup)
            .aria_label(title.clone());
        for (i, (v, label)) in choices.into_iter().enumerate() {
            let mut over = style;
            set(&mut over, v);
            let still = Frame {
                style: Style {
                    tint: None,
                    // Hidden, the style is not what these tell apart.
                    variant: if hidden { Variant::Flush } else { over.variant },
                    ..over
                },
                width: 240.,
                icons: Vec::new(),
                hidden,
            };
            row = row.child(
                div()
                    .id((id, i))
                    .map(|d| ui::labelled(d, gpui::Role::RadioButton, label.clone()))
                    .map(ui::focusable)
                    .aria_selected(v == current)
                    .flex_1()
                    .h(px(66.))
                    .rounded(crate::ui::rad(crate::ui::RADIUS))
                    .border_1()
                    .border_color(if v == current {
                        theme::text()
                    } else {
                        theme::border_subtle()
                    })
                    .bg(theme::window_bg())
                    .cursor_pointer()
                    .when(v != current, |d| {
                        d.hover(|s| s.border_color(theme::border_strong()))
                    })
                    .child(iso::still(still))
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        this.builder.inspector.peek = on.then_some((over, hidden));
                        cx.notify();
                    }))
                    // action: none, a look of the sidebar, picked in its popover.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_style(|s| set(s, v), cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(heading(
                title,
                name.map(|n| ui::text(Type::Label, theme::text(), n).into_any_element()),
            ))
            .child(row)
            .into_any_element()
    }

    fn render_presets(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.sidebar_preset();
        let bits = self.sample_projects();
        let mut row = div().flex().gap(crate::ui::sp(8.));
        for (i, p) in Preset::ALL.into_iter().enumerate() {
            row = row.child(
                div()
                    .id(("look-preset", i))
                    .map(|d| ui::labelled(d, gpui::Role::Button, p.label()))
                    .map(ui::focusable)
                    .group("look-preset")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(crate::ui::sp(6.))
                    .cursor_pointer()
                    .tooltip(ui::tip_text(p.blurb()))
                    .child(
                        div()
                            .h(px(72.))
                            .rounded(crate::ui::rad(crate::ui::RADIUS))
                            .border_1()
                            .border_color(if now == Some(p) {
                                theme::text()
                            } else {
                                theme::border_subtle()
                            })
                            .group_hover("look-preset", |s| s.border_color(theme::border_strong()))
                            .bg(theme::window_bg())
                            .overflow_hidden()
                            .child(preset_picture(p, &bits)),
                    )
                    .child(
                        ui::text(Type::Caption, theme::text_subtle(), p.label())
                            .text_center()
                            .line_height(px(14.)),
                    )
                    // action: none, a layout of the sidebar, picked in its popover.
                    .on_click(cx.listener(move |this, _, _, cx| this.apply_sidebar_preset(p, cx))),
            );
        }
        let mine = now
            .is_none()
            .then(|| t!("customize-arranged-by-you"))
            .map(|n| ui::text(Type::Label, theme::text(), n).into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(heading(t!("customize-start-from"), mine))
            .child(row)
            .into_any_element()
    }

    fn render_tints(&self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.sidebar.style.tint;
        let name = now.map_or_else(|| t!("sidebar-tint-none"), Tint::label);
        let mut row = div()
            .id("look-tints")
            .flex()
            .gap(crate::ui::sp(12.))
            .role(gpui::Role::RadioGroup)
            .aria_label(t!("sidebar-look-color"));
        let all = std::iter::once(None).chain(Tint::ALL.into_iter().map(Some));
        for (i, tint) in all.enumerate() {
            let label = tint.map_or_else(|| t!("sidebar-tint-none"), Tint::label);
            row = row.child(
                div()
                    .id(("look-tint", i))
                    .map(|d| ui::labelled(d, gpui::Role::RadioButton, label))
                    .map(ui::focusable)
                    .aria_selected(tint == now)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.))
                    .rounded_full()
                    .border_2()
                    .border_color(if tint == now {
                        theme::text()
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .when(tint != now, |d| {
                        d.hover(|s| s.border_color(theme::border_strong()))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .rounded_full()
                            .map(|d| match tint {
                                Some(t) => d.bg(ui::motion::mix(theme::dialog(), t.color(), 0.6)),
                                None => d
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .child(icon("cancel01", 10.).text_color(theme::text_subtle())),
                            }),
                    )
                    // action: none, a look of the sidebar, picked in its popover.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_style(|s| s.tint = tint, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(heading(
                t!("sidebar-look-color"),
                Some(ui::text(Type::Label, theme::text(), name).into_any_element()),
            ))
            .child(row)
            .into_any_element()
    }

    fn render_look_pop(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let style = self.sidebar.style;
        let (shown, hidden) = self.builder.inspector.peek.unwrap_or((style, false));
        let icons = self
            .sample_projects()
            .into_iter()
            .map(|(_, bits, color)| (bits, color))
            .collect();
        let picture = Picture::Frame(Frame {
            style: shown,
            width: self.rail.width,
            icons,
            hidden,
        });
        let stage = self.stage(cx);
        stage.update(cx, |s, _| s.show("look", picture, None));
        let side = |side: Side, label: SharedString, cx: &mut Context<Self>| {
            let on = style.side == side;
            div()
                .id(("look-side", side as usize))
                .map(|d| ui::labelled(d, gpui::Role::RadioButton, label.clone()))
                .map(ui::focusable)
                .aria_selected(on)
                .absolute()
                .bottom(crate::ui::sp(6.))
                .map(|d| match side {
                    Side::Left => d.left(crate::ui::sp(6.)),
                    Side::Right => d.right(crate::ui::sp(6.)),
                })
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(4.))
                .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_hover()))
                .ty(Type::Label)
                .text_color(if on {
                    theme::text()
                } else {
                    theme::text_faint()
                })
                .child(label)
                // action: none, a look of the sidebar, picked in its popover.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_style(|s| s.side = side, cx);
                }))
        };
        // The side and what Ctrl+B leaves are the same in every profile.
        let own = self.own_look();
        let picture = div().relative().child(iso::stage(&stage)).when(!own, |d| {
            d.child(side(Side::Left, t!("sidebar-look-left"), cx))
                .child(side(Side::Right, t!("sidebar-look-right"), cx))
        });
        let tabs = self.render_look_tabs(cx);
        let styles = self.render_tiles(
            "look-style",
            t!("customize-style"),
            [
                (Variant::Flush, t!("sidebar-look-flush")),
                (Variant::Card, t!("sidebar-look-card")),
                (Variant::Floating, t!("sidebar-look-floating")),
            ],
            style.variant,
            |s, v| s.variant = v,
            false,
            cx,
        );
        let hides = self.render_tiles(
            "look-hidden",
            t!("customize-when-hidden"),
            [
                (Collapse::Hide, t!("sidebar-look-hides")),
                (Collapse::Icons, t!("sidebar-look-icons")),
                (Collapse::Never, t!("sidebar-look-never")),
            ],
            style.collapse,
            |s, v| s.collapse = v,
            true,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .flex_none()
                    .px(crate::ui::sp(12.))
                    .pt(crate::ui::sp(12.))
                    .child(head(
                        "paint-board",
                        t!("sidebar-look"),
                        t!("sidebar-look-blurb"),
                        None,
                    )),
            )
            .child(
                div()
                    .id("look-body")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap(crate::ui::sp(16.))
                    .p(crate::ui::sp(12.))
                    .children(tabs)
                    .child(picture)
                    .child(self.render_number(Num::Width, cx))
                    .child(self.render_number(Num::Rows, cx))
                    .child(self.render_presets(cx))
                    .child(styles)
                    .when(!own, |d| d.child(hides))
                    .child(self.render_tints(cx)),
            )
            .children(self.builder.flash.clone().map(|note| {
                ui::text(Type::Caption, theme::text_subtle(), note)
                    .px(crate::ui::sp(12.))
                    .pb(crate::ui::sp(8.))
            }))
            .child(self.render_look_foot(cx))
            .into_any_element()
    }

    /// Whose sidebar the popover changes: the shared one, or a profile's. A
    /// dot is on the profiles that have their own. `None` without profiles.
    fn render_look_tabs(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ACROSS: usize = 4;
        if !self.sidebar.profiles() || self.profiles.list.is_empty() {
            return None;
        }
        let shown = self.profiles.active().filter(|_| self.own_look());
        let note = match shown {
            Some(p) if p.look.is_some() => t!("sidebar-look-own", name = p.name.clone()),
            Some(p) => t!("sidebar-look-not-own", name = p.name.clone()),
            None => t!("sidebar-look-shared"),
        };
        let tab = |i: usize, name: SharedString, on: bool, own: bool, glyph: AnyElement| {
            div()
                .id(("look-tab", i))
                .map(|d| ui::labelled(d, gpui::Role::RadioButton, name.clone()))
                .map(ui::focusable)
                .aria_selected(on)
                .when(own, |d| d.aria_description(t!("sidebar-look-has-own")))
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(crate::ui::sp(4.))
                .h(px(48.))
                .px(crate::ui::sp(4.))
                .rounded(crate::ui::rad(crate::ui::RADIUS))
                .border_1()
                .border_color(if on {
                    theme::text()
                } else {
                    theme::border_subtle()
                })
                .bg(theme::window_bg())
                .cursor_pointer()
                .when(!on, |d| d.hover(|s| s.border_color(theme::border_strong())))
                .child(glyph)
                .child(
                    ui::text(
                        Type::Caption,
                        if on {
                            theme::text()
                        } else {
                            theme::text_muted()
                        },
                        name,
                    )
                    .max_w_full()
                    .truncate(),
                )
                .when(own, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(crate::ui::sp(6.))
                            .right(crate::ui::sp(6.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(theme::text()),
                    )
                })
        };
        let all = icon("dashboard-square01", 14.)
            .text_color(theme::text_muted())
            .into_any_element();
        let mut tabs = vec![
            tab(0, t!("sidebar-look-all"), shown.is_none(), false, all)
                // action: none, whose sidebar this popover changes.
                .on_click(cx.listener(|this, _, _, cx| this.look_at(None, cx)))
                .into_any_element(),
        ];
        for (i, p) in self.profiles.list.iter().enumerate() {
            let first = self.profile_projects(p).first().map(|&i| &self.projects[i]);
            let glyph = match first {
                Some(p) => {
                    let color = gpui::rgb(p.logo).into();
                    ui::project_badge(p.icon_file(), p.icon, 1.75, color).into_any_element()
                }
                None => icon("folder01", 14.)
                    .text_color(theme::text_faint())
                    .into_any_element(),
            };
            let on = shown.is_some_and(|s| s.id == p.id);
            let id = p.id.clone();
            tabs.push(
                tab(i + 1, p.name.clone().into(), on, p.look.is_some(), glyph)
                    // action: none, whose sidebar this popover changes.
                    .on_click(cx.listener(move |this, _, _, cx| this.look_at(Some(&id), cx)))
                    .into_any_element(),
            );
        }
        // Rows of the same width, also the last one.
        while tabs.len() % ACROSS != 0 && tabs.len() > ACROSS {
            tabs.push(div().flex_1().into_any_element());
        }
        let mut rows = div()
            .id("look-tabs")
            .role(gpui::Role::RadioGroup)
            .aria_label(t!("sidebar-look-whose"))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(6.));
        let mut tabs = tabs.into_iter().peekable();
        while tabs.peek().is_some() {
            rows = rows.child(
                div()
                    .flex()
                    .gap(crate::ui::sp(6.))
                    .children(tabs.by_ref().take(ACROSS)),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(8.))
                .child(rows)
                .child(ui::text(Type::Caption, theme::text_subtle(), note))
                .into_any_element(),
        )
    }

    fn render_look_foot(&self, cx: &mut Context<Self>) -> AnyElement {
        let quiet = |id: &'static str, label: SharedString| {
            ui::button(id, label, ui::ButtonKind::Ghost, true)
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .p(crate::ui::sp(6.))
            .border_t_1()
            .border_color(theme::border_subtle())
            .map(|d| {
                if !self.own_look() {
                    return d.child(
                        quiet("look-reset", t!("sidebar-look-reset"))
                            // action: none, puts back the sidebar this popover changes.
                            .on_click(cx.listener(|this, _, _, cx| this.reset_sidebar(cx))),
                    );
                }
                let has = self.profiles.active().is_some_and(|p| p.look.is_some());
                d.when(has, |d| {
                    d.child(
                        quiet("look-use-shared", t!("sidebar-look-use-shared"))
                            // action: none, puts back the sidebar this popover changes.
                            .on_click(cx.listener(|this, _, _, cx| this.use_shared_look(cx))),
                    )
                })
            })
            .child(div().flex_1())
            .child(
                quiet("look-paste", t!("sidebar-look-paste"))
                    .tooltip(ui::tip_text(t!("sidebar-look-paste-tip")))
                    // action: none, reads a sidebar someone shared from the clipboard.
                    .on_click(cx.listener(|this, _, _, cx| this.paste_sidebar(cx))),
            )
            .child(
                quiet("look-copy", t!("sidebar-look-copy"))
                    .tooltip(ui::tip_text(t!("sidebar-look-copy-tip")))
                    // action: none, copies this sidebar to share it.
                    .on_click(cx.listener(|this, _, _, cx| {
                        let look = crate::look::Look {
                            sidebar: serde_json::to_value(&this.sidebar).ok(),
                            ..Default::default()
                        };
                        cx.write_clipboard(
                            gpui::ClipboardKind::Standard,
                            gpui::ClipboardItem::new_string(look.encode()),
                        );
                        this.toast_sidebar(t!("sidebar-look-copied"), cx);
                    })),
            )
            .into_any_element()
    }

    /// Uses the sidebar of a look on the clipboard.
    fn paste_sidebar(&mut self, cx: &mut Context<Self>) {
        let look = cx
            .read_clipboard(gpui::ClipboardKind::Standard)
            .and_then(|c| c.text())
            .and_then(|line| crate::look::Look::decode(&line));
        match look.and_then(|l| l.sidebar) {
            Some(layout) => self.import_sidebar(&layout, cx),
            None => self.toast_sidebar(t!("sidebar-look-paste-none"), cx),
        }
    }

    pub(super) fn selected_piece(&self) -> Option<BuilderSel> {
        self.builder.sel
    }
}

const ARROW: f32 = 7.;

/// The arrow from the popover to what it is about. Over the popover's
/// border, so it opens into it.
fn arrow(left: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (near, tip) = if left {
                (b.right(), b.left())
            } else {
                (b.left(), b.right())
            };
            let (top, foot) = (gpui::point(near, b.top()), gpui::point(near, b.bottom()));
            let end = gpui::point(tip, b.center().y);
            let mut fill = gpui::PathBuilder::fill();
            fill.move_to(top);
            fill.line_to(end);
            fill.line_to(foot);
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(path, theme::dialog());
            }
            let mut edge = gpui::PathBuilder::stroke(px(1.));
            edge.move_to(top);
            edge.line_to(end);
            edge.line_to(foot);
            if let Ok(path) = edge.build() {
                window.paint_path(path, theme::border());
            }
        },
    )
    .size_full()
}

/// Fills its parent, unseen, and says where that is.
fn noted(f: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |b, _, _| f(b), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

/// What a popover is about: an icon, a name and a line, and what goes at
/// the end.
fn head(
    icon_name: &'static str,
    name: SharedString,
    line: SharedString,
    end: Option<gpui::Div>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(12.))
        .child(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(36.))
                .child(dashed_outline(
                    theme::text_faint(),
                    crate::ui::rad(crate::ui::RADIUS),
                ))
                .child(icon(icon_name, 16.).text_color(theme::text())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    ui::text(Type::Body, theme::text(), name)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate(),
                )
                .child(ui::text(Type::Caption, theme::text_subtle(), line)),
        )
        .children(end)
}

/// The name of a setting, and its value at the end.
fn heading(name: SharedString, value: Option<AnyElement>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .min_h(px(20.))
        .child(ui::text(Type::Label, theme::text_subtle(), name))
        .children(value)
}

fn chip_row(chips: Vec<gpui::Stateful<gpui::Div>>) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .gap(crate::ui::sp(6.))
        .children(chips)
}

/// A preset as a small sidebar.
fn preset_picture(p: Preset, projects: &[(String, u64, Hsla)]) -> gpui::Div {
    let bar = |w: f32, color: Hsla| div().h(px(3.)).w(px(w)).rounded_full().bg(color);
    let faint = theme::text_faint();
    let badge = |i: usize| {
        projects
            .get(i)
            .map(|(_, bits, color)| ui::project_badge(None, *bits, 1., *color))
    };
    let project = |i: usize, w: f32| {
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(4.))
            .children(badge(i))
            .child(bar(w, theme::text_subtle()))
    };
    let column = div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(6.))
        .p(crate::ui::sp(8.))
        .h_full();
    match p {
        Preset::NeedsYou => column
            .child(
                div()
                    .h(px(14.))
                    .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
                    .border_1()
                    .border_color(theme::active())
                    .p(crate::ui::sp(4.))
                    .child(bar(24., theme::active())),
            )
            .child(project(0, 26.))
            .child(div().pl(crate::ui::sp(12.)).child(bar(24., faint)))
            .child(project(1, 20.)),
        Preset::Switcher => column
            .child(
                div()
                    .h(px(14.))
                    .rounded(crate::ui::rad(crate::ui::RADIUS_SM))
                    .bg(theme::fill_selected())
                    .p(crate::ui::sp(2.))
                    .child(project(0, 22.)),
            )
            .child(bar(42., faint))
            .child(bar(32., faint))
            .child(bar(38., faint)),
        Preset::ViewStrip => div()
            .flex()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(4.))
                    .w(px(15.))
                    .h_full()
                    .p(crate::ui::sp(4.))
                    .bg(theme::fill_selected())
                    .children((0..5).map(|_| {
                        div()
                            .size(px(7.))
                            .rounded(crate::ui::rad(2.))
                            .bg(theme::text_subtle())
                    })),
            )
            .child(
                column
                    .child(project(0, 18.))
                    .child(bar(22., faint))
                    .child(project(1, 16.))
                    .child(bar(18., faint)),
            ),
        Preset::Profiles => column
            .child(bar(36., theme::text()))
            .child(project(0, 26.))
            .child(project(1, 20.))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(4.))
                    .children((0..3).filter_map(badge)),
            ),
    }
}
