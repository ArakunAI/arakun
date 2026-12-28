//! Getting around a session: the button over the transcript that says what
//! waits out of view, and the eased scroll it, the keys and the outline use.

use super::*;
use crate::ui::motion;
use gpui::ListOffset;

/// Where a scroll of the transcript ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Goal {
    /// This many pixels on, down when positive.
    By(f32),
    /// The end of the session, which it then follows again.
    End,
    /// The top of a row.
    Row(usize),
    /// The card the session waits on.
    Ask,
}

/// The transcript easing to a goal. It works out what is left on every frame,
/// so it still lands there when text streams in or a row turns out taller.
#[derive(Clone, Copy, Debug)]
pub(super) struct Travel {
    start: Instant,
    time: Duration,
    pub(super) goal: Goal,
    /// How far through its time it was on its last frame, 0 to 1.
    t: f32,
    /// Too far to scroll all of it: it covers this distance, and skips the
    /// rest halfway, where it moves fastest and the skip does not show.
    leap: Option<f32>,
    /// Frames it waited at the end for the card to be drawn.
    waited: u8,
}

/// A jump covers at most this many screens; the rest it skips.
const REACH: f32 = 2.5;
/// Frames to wait for a card that is not drawn yet.
const WAIT_FRAMES: u8 = 4;

impl Goal {
    fn ease(self, t: f32) -> f32 {
        match self {
            // A key repeats: it answers at once.
            Goal::By(_) => motion::ease_out(t),
            _ => motion::ease_in_out(t),
        }
    }
}

/// The part of what is left to scroll as the time goes from `from` to `to`.
fn share(goal: Goal, from: f32, to: f32) -> f32 {
    let (a, b) = (goal.ease(from), goal.ease(to));
    if b >= 1. || a >= 1. {
        1.
    } else {
        ((b - a) / (1. - a)).clamp(0., 1.)
    }
}

/// How long a jump of `share` of the reach takes: a short one is quicker.
fn jump_time(share: f32) -> Duration {
    motion::SLOW.mul_f32(1. + share.clamp(0., 1.))
}

/// Where the card a session waits on is, against the transcript's view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Side {
    Above,
    Seen,
    Below,
}

/// The foot of a card holds its answers. A card counts as seen while they show.
const ANSWERS: f32 = 44.;

fn side_of(card: Bounds<Pixels>, view: Bounds<Pixels>) -> Side {
    if card.bottom() > view.bottom() + px(4.) {
        Side::Below
    } else if card.bottom() - px(ANSWERS) < view.top() {
        Side::Above
    } else {
        Side::Seen
    }
}

/// How far to scroll to put `card` in the middle of `view`, or its answers at
/// the foot when it is taller.
fn to_card(card: Bounds<Pixels>, view: Bounds<Pixels>) -> f32 {
    let by = if card.size.height + px(32.) < view.size.height {
        card.center().y - view.center().y
    } else {
        card.bottom() + px(16.) - view.bottom()
    };
    f32::from(by)
}

/// What the button says.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Says {
    Nothing,
    New,
    /// The session waits for an answer, and to what.
    NeedsYou(SharedString),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Look {
    says: Says,
    /// What waits is above the view.
    up: bool,
    /// The agent is at work.
    working: bool,
}

/// The parts of the button that ease from one look to the next.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Shape {
    width: f32,
    /// How amber it is, how far its arrow has turned up, and how much of the
    /// working ring shows, each 0 to 1.
    amber: f32,
    up: f32,
    ring: f32,
}

impl Shape {
    fn toward(self, to: Shape, t: f32) -> Shape {
        let at = |a: f32, b: f32| a + (b - a) * t;
        Shape {
            width: at(self.width, to.width),
            amber: at(self.amber, to.amber),
            up: at(self.up, to.up),
            ring: at(self.ring, to.ring),
        }
    }
}

/// The button changing shape: one button that grows and shrinks, not one per
/// look.
#[derive(Default)]
struct Morph {
    look: Option<Look>,
    /// The look before it, while its words fade.
    was: Option<Look>,
    from: Option<Shape>,
    to: Option<Shape>,
    since: Option<Instant>,
}

impl Morph {
    /// Notes the look and the shape it wants. Returns the shape now, and how
    /// far (0 to 1) the change is.
    fn step(&mut self, look: &Look, to: Shape, now: Instant, still: bool) -> (Shape, f32) {
        if self.look.as_ref() != Some(look) {
            // It comes in as a circle and opens.
            self.from = Some(self.at(now).map_or(Shape { width: H, ..to }, |(s, _)| s));
            self.was = self.look.replace(look.clone());
            self.since = (!still).then_some(now);
        }
        self.to = Some(to);
        let (shape, t) = self.at(now).unwrap_or((to, 1.));
        if t >= 1. {
            self.was = None;
            self.since = None;
        }
        (shape, t)
    }

    fn at(&self, now: Instant) -> Option<(Shape, f32)> {
        let to = self.to?;
        let Some((from, since)) = self.from.zip(self.since) else {
            return Some((to, 1.));
        };
        let t = part(since, now, motion::BASE);
        Some((from.toward(to, motion::ease_out(t)), t))
    }
}

/// How far `now` is through `time` from `since`, 0 to 1.
fn part(since: Instant, now: Instant, time: Duration) -> f32 {
    if time.is_zero() {
        return 1.;
    }
    (now.saturating_duration_since(since).as_secs_f32() / time.as_secs_f32()).min(1.)
}

/// How much the old and the new words show `t` into a change: the old ones are
/// gone before the new ones come, so they are never read over each other.
fn words_at(t: f32) -> (f32, f32) {
    (
        (1. - t / 0.4).clamp(0., 1.),
        ((t - 0.36) / 0.64).clamp(0., 1.),
    )
}

/// How far the arrow is from its place `t` into its run: out at one end of its
/// window, and in again from the other.
fn arrow_at(t: f32) -> f32 {
    const OUT: f32 = 0.45;
    if t < OUT {
        ARROW * (t / OUT).powi(2)
    } else {
        -ARROW * (1. - motion::ease_out((t - OUT) / (1. - OUT)))
    }
}

/// The light on a card `t` after the view landed on it: up fast, then gone.
fn light_at(t: f32) -> f32 {
    const UP: f32 = 0.2;
    if t < UP {
        motion::ease_out(t / UP)
    } else {
        1. - motion::ease_in_out((t - UP) / (1. - UP))
    }
}

const H: f32 = 32.;
const DISC: f32 = 24.;
const RING: f32 = 26.;
const ARROW: f32 = 16.;
const PAD: f32 = 12.;
/// The widest the words get; a long file name is cut.
const WORDS_MAX: f32 = 280.;
/// A view narrower than this leaves out what is asked.
const NARROW: f32 = 360.;
/// How far the button rises as it comes in, and drops as it leaves.
const PILL_RISE: f32 = 8.;
/// How far the ring of an arriving request goes past the button.
const HALO: f32 = 10.;

/// The button's state, and that of the card it goes to.
#[derive(Default)]
pub(super) struct Jump {
    morph: Morph,
    leaving: motion::Leaving<Look>,
    /// Its shape on the last frame it showed.
    last: Option<Shape>,
    /// The pointer came over it, or it was pressed: the arrow runs through.
    arrow: Option<Instant>,
    /// A request came up.
    halo: Option<Instant>,
    /// The request waited on, and since when.
    ask: Option<(String, Instant)>,
    /// Which way its card is, as last known.
    side: Option<Side>,
    /// Where its card was last drawn.
    card: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The view landed on it.
    lit: Option<Instant>,
}

impl ThreadView {
    // ---- the scroll ------------------------------------------------------

    /// Eases to `goal`, or goes there at once when motion is reduced.
    pub(super) fn go(&mut self, goal: Goal, cx: &mut Context<Self>) {
        let was = self.travel.take();
        self.glide = None;
        cx.notify();
        let goal = match goal {
            Goal::By(by) => {
                // A second key while it moves adds to what is left.
                let left = match was.map(|t| t.goal) {
                    Some(Goal::By(left)) => left,
                    _ => 0.,
                };
                Goal::By(left + by)
            }
            goal => {
                self.list.pause_following_tail();
                self.following = false;
                goal
            }
        };
        let screen = f32::from(self.list.viewport_bounds().size.height);
        let left = self.left_to(goal, cx);
        if goal == Goal::End && (screen <= 0. || left <= 0.) {
            self.jump_to_bottom(cx);
            return;
        }
        let reach = screen * REACH;
        let (time, leap) = match goal {
            Goal::By(_) => (motion::SLOW, None),
            _ => {
                let row = self.goal_row(goal, cx);
                let known = row.is_none_or(|row| self.measured_to(row));
                let far = left.abs() > reach || !known;
                let up = row.map_or(left < 0., |row| {
                    left < 0. || row < self.list.logical_scroll_top().item_ix
                });
                let leap = far.then_some(if up { -reach } else { reach });
                let share = if far { 1. } else { left.abs() / reach.max(1.) };
                (jump_time(share), leap)
            }
        };
        let still = cx.reduce_motion();
        self.travel = Some(Travel {
            start: Instant::now(),
            time: if still { Duration::ZERO } else { time },
            goal,
            t: 0.,
            leap: leap.filter(|_| !still),
            waited: 0,
        });
    }

    /// The button's way to the end of the session, which it follows again.
    pub fn glide_to_latest(&mut self, cx: &mut Context<Self>) {
        self.new_below = false;
        self.go(Goal::End, cx);
    }

    /// Whether the view is on its way to a place, not a page on.
    fn jumping(&self) -> bool {
        self.travel.is_some_and(|t| !matches!(t.goal, Goal::By(_)))
    }

    /// The row the view goes to, for a goal that has one.
    fn goal_row(&self, goal: Goal, cx: &App) -> Option<usize> {
        match goal {
            Goal::Row(row) => Some(row),
            Goal::Ask if self.drawn_card(cx).is_none() => self.ask_row(cx),
            _ => None,
        }
    }

    /// Whether the list knows the height of every row from the view to `row`.
    fn measured_to(&self, row: usize) -> bool {
        let top = self.list.logical_scroll_top().item_ix;
        let rows = row.min(top)..row.max(top).min(self.rows.len());
        self.rows
            .get(rows)
            .is_some_and(|rows| rows.iter().all(|r| self.outline_knows(r)))
    }

    /// How far the end of the session is below the view.
    fn left_to_end(&self) -> f32 {
        let at = f32::from(-self.list.scroll_px_offset_for_scrollbar().y);
        f32::from(self.list.max_offset_for_scrollbar().y) - at
    }

    /// How far `goal` still is, in pixels, down when positive.
    fn left_to(&self, goal: Goal, cx: &App) -> f32 {
        let to_row = |row: usize| {
            // The list tells an offset only for where it is.
            let top = self.list.logical_scroll_top();
            let at = self.list.scroll_px_offset_for_scrollbar().y;
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
            let to = self.list.scroll_px_offset_for_scrollbar().y;
            self.list.scroll_to(top);
            f32::from(at - to)
        };
        let left = match goal {
            Goal::By(left) => return left,
            Goal::End => return self.left_to_end(),
            Goal::Row(row) => to_row(row),
            Goal::Ask => match (self.drawn_card(cx), self.ask_row(cx)) {
                (Some(card), _) => to_card(card, self.list.viewport_bounds()),
                (None, Some(row)) => to_row(row),
                (None, None) => 0.,
            },
        };
        left.min(self.left_to_end())
    }

    /// Puts the view `short` pixels before `goal`: above it when positive.
    fn skip_to(&mut self, goal: Goal, short: f32, cx: &App) {
        let Some(row) = self.goal_row(goal, cx) else {
            let left = self.left_to(goal, cx);
            self.list.scroll_by(px(left - short));
            return;
        };
        self.jump.card.set(None);
        self.list.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px((-short).max(0.)),
        });
        if short > 0. {
            self.list.scroll_by(px(-short));
        }
    }

    /// One frame of a travel.
    pub(super) fn step_travel(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(mut tr) = self.travel else {
            return;
        };
        let t = part(tr.start, Instant::now(), tr.time);
        match tr.leap {
            Some(leap) if t < 0.5 => {
                let by = leap * (tr.goal.ease(t) - tr.goal.ease(tr.t));
                self.list.scroll_by(px(by));
                tr.t = t;
            }
            Some(leap) => {
                self.skip_to(tr.goal, leap / 2., cx);
                tr.leap = None;
                tr.t = 0.5;
            }
            None => {
                let by = self.left_to(tr.goal, cx) * share(tr.goal, tr.t, t);
                self.list.scroll_by(px(by));
                if let Goal::By(left) = &mut tr.goal {
                    *left -= by;
                }
                tr.t = t;
                if t >= 1. && !self.awaits_card(&mut tr, cx) {
                    self.travel = None;
                    self.land(tr.goal, cx);
                    return;
                }
            }
        }
        self.travel = Some(tr);
        // It moves the whole page under the eye: at the display's rate.
        window.request_animation_frame();
    }

    /// Whether the travel is at the card's row, but the card is not drawn yet.
    fn awaits_card(&self, tr: &mut Travel, cx: &App) -> bool {
        tr.waited += 1;
        tr.goal == Goal::Ask && self.drawn_card(cx).is_none() && tr.waited <= WAIT_FRAMES
    }

    fn land(&mut self, goal: Goal, cx: &mut Context<Self>) {
        match goal {
            Goal::By(_) => {}
            Goal::End => self.jump_to_bottom(cx),
            Goal::Row(row) => self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            }),
            Goal::Ask => {
                self.jump.lit = (!cx.reduce_motion()).then(Instant::now);
                if self.left_to_end() <= 1. {
                    self.jump_to_bottom(cx);
                }
            }
        }
        cx.notify();
    }

    // ---- what it waits on ------------------------------------------------

    /// Notes the request the session waits on, so a new one starts afresh.
    fn sync_waiting(&mut self, cx: &App) {
        let t = self.thread.read(cx);
        let key = t
            .pending_permission()
            .map(|p| p.tool_call_id.clone())
            .or_else(|| t.pending_secret().map(|r| format!("secret {}", r.id)));
        if self.jump.ask.as_ref().map(|(k, _)| k) != key.as_ref() {
            self.jump.ask = key.map(|k| (k, Instant::now()));
            self.jump.side = None;
            self.jump.card.set(None);
            self.jump.lit = None;
        }
    }

    /// The row that draws the card the session waits on.
    fn ask_row(&self, cx: &App) -> Option<usize> {
        self.jump.ask.as_ref()?;
        let t = self.thread.read(cx);
        let tool = t.pending_permission().and_then(|p| {
            t.entries()
                .iter()
                .position(|e| matches!(&**e, Entry::Tool(tc) if tc.id == p.tool_call_id))
        });
        if let Some(row) = tool.and_then(|entry| self.row_for_entry(entry, cx)) {
            return Some(row);
        }
        // At the foot of the live turn, or under the last one.
        let live = (0..self.turns.len()).rev().find(|&i| self.is_live(i, t));
        Some(live.map_or(self.rows.len(), |turn| {
            self.rows
                .partition_point(|r| r.turn() <= turn)
                .saturating_sub(1)
        }))
    }

    /// The card's place, while the row that holds it is in the view.
    fn drawn_card(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let row = self.ask_row(cx)?;
        let in_view = self.list.item_is_above_viewport(row) == Some(false)
            && self.list.item_is_below_viewport(row) == Some(false);
        self.jump.card.get().filter(|_| in_view)
    }

    /// Which way the card is. None with nothing to answer, or while a new
    /// card has not been drawn yet.
    fn ask_side(&self, cx: &App) -> Option<Side> {
        let (_, since) = self.jump.ask.as_ref()?;
        let row = self.ask_row(cx)?;
        if self.list.item_is_above_viewport(row) == Some(true) {
            return Some(Side::Above);
        }
        if self.list.item_is_below_viewport(row) != Some(false) {
            return Some(Side::Below);
        }
        match self.jump.card.get() {
            Some(card) => Some(side_of(card, self.list.viewport_bounds())),
            None => (since.elapsed() > motion::FAST).then_some(Side::Below),
        }
    }

    /// `card`, the one the session waits on: it tells where it is drawn, and
    /// lights up when the button brought the view to it.
    pub(super) fn waiting_card(&self, card: AnyElement, cx: &Context<Self>) -> AnyElement {
        let (spot, view, me) = (self.jump.card.clone(), self.jump_view, cx.entity_id());
        let light = self
            .jump
            .lit
            .map(|at| light_at(part(at, Instant::now(), motion::PULSE)))
            .filter(|l| *l > 0.);
        div()
            .relative()
            .min_w_0()
            .child(card)
            .child(
                gpui::canvas(
                    move |bounds, _, cx| {
                        let was = spot.replace(Some(bounds)).map(|b| side_of(b, view));
                        // Drawn again, the button turns to its new side.
                        if was != Some(side_of(bounds, view)) {
                            cx.notify(me);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when_some(light, |d, light| {
                d.child(
                    div()
                        .absolute()
                        // The card's own margins.
                        .top(px(6.))
                        .bottom(px(6.))
                        .left_0()
                        .right_0()
                        .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
                        .border_2()
                        .border_color(amber().opacity(light)),
                )
            })
            .into_any_element()
    }

    /// The secret card. A permission is waited on first, so it is that one's
    /// card the button goes to when both are up.
    pub(super) fn waiting_secret(
        &self,
        r: &SecretRequest,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let card = self.secret_card(r, window, cx);
        if self.thread.read(cx).pending_permission().is_some() {
            return card;
        }
        self.waiting_card(card, cx)
    }

    // ---- the button ------------------------------------------------------

    /// What the button shows now. None leaves it away.
    fn jump_look(&self, cx: &App) -> Option<Look> {
        // On its way, the button has done its work.
        if self.jumping() {
            return None;
        }
        let t = self.thread.read(cx);
        let side = self.jump.side;
        let look = |says, up| Look {
            says,
            up,
            working: t.is_busy() && self.jump.ask.is_none() && self.active,
        };
        // While the view follows the end, a new card below is on its way in.
        if side == Some(Side::Above) || (side == Some(Side::Below) && !self.following) {
            let asks = self.asks_for(cx);
            return Some(look(Says::NeedsYou(asks), side == Some(Side::Above)));
        }
        // By the rows the list has measured: it can't say it is at the end
        // while one far above is still unknown.
        let away = !self.following && self.left_to_end() > 1.;
        away.then(|| {
            let says = if self.new_below {
                Says::New
            } else {
                Says::Nothing
            };
            look(says, false)
        })
    }

    /// The button at the foot of the transcript. It rises in, changes shape
    /// with what it says, and closes to a circle as it leaves.
    pub(super) fn jump_layer(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.jump_view = self.list.viewport_bounds();
        self.sync_waiting(cx);
        // Sent to its end, the list has no place until it lays out again.
        if self.list.logical_scroll_top().item_ix <= self.rows.len() {
            self.jump.side = self.ask_side(cx);
        }
        let (now, still) = (Instant::now(), cx.reduce_motion());
        let look = self.jump_look(cx);
        let leaving = self.jump.leaving.track(look.as_ref(), window);
        for (at, time) in [
            (&mut self.jump.arrow, motion::BASE),
            (&mut self.jump.halo, motion::SLOW * 2),
            (&mut self.jump.lit, motion::PULSE),
        ] {
            if at.is_some_and(|since| still || part(since, now, time) >= 1.) {
                *at = None;
            }
        }
        if self.jump.arrow.is_some() || self.jump.halo.is_some() || self.jump.lit.is_some() {
            motion::redraw_on_tick(window);
        }
        let layer = || {
            div()
                .absolute()
                .bottom(px(10.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
        };
        if let Some(look) = look {
            let asks = |l: &Look| matches!(l.says, Says::NeedsYou(_));
            if asks(&look) && !still && !self.jump.morph.look.as_ref().is_some_and(asks) {
                self.jump.halo = Some(now);
                motion::redraw_on_tick(window);
            }
            let narrow = self.jump_view.size.width < px(NARROW);
            let to = Shape {
                width: words_width(&look.says, narrow, window).map_or(H, |w| PAD + w + 2. + H),
                amber: f32::from(asks(&look)),
                up: f32::from(look.up),
                ring: f32::from(look.working),
            };
            let (shape, t) = self.jump.morph.step(&look, to, now, still);
            if t < 1. {
                motion::redraw_on_tick(window);
            }
            self.jump.last = Some(shape);
            let button = layer().child(self.jump_button(&look, shape, t, narrow, cx));
            return Some(
                motion::rise(button, "jump-button-in", PILL_RISE, motion::FAST).into_any_element(),
            );
        }
        self.jump.morph = Morph::default();
        self.jump.halo = None;
        let (look, t) = leaving?;
        let shape = self.jump.last?;
        let closed = Shape { width: H, ..shape };
        let shape = shape.toward(closed, motion::ease_out(t));
        let (opacity, offset) = motion::leave_at(t, motion::From::Below, PILL_RISE);
        let narrow = self.jump_view.size.width < px(NARROW);
        Some(motion::inert(
            layer()
                .opacity(opacity)
                .mb(px(-offset))
                .child(self.jump_button(&look, shape, 1., narrow, cx)),
        ))
    }

    fn jump_button(
        &self,
        look: &Look,
        shape: Shape,
        t: f32,
        narrow: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let now = Instant::now();
        let (name, value, tip) = match &look.says {
            Says::NeedsYou(asks) => {
                let name = t!("agent-view-jump-request");
                let says = format!("{}: {asks}", t!("agent-view-jump-needs-you"));
                (name.clone(), Some(SharedString::from(says)), name)
            }
            says => {
                let name = t!("agent-view-jump-latest");
                let keys = crate::platform::shortcut_label("Ctrl+End");
                let value = (*says == Says::New).then(|| t!("agent-view-jump-new"));
                (name.clone(), value, format!("{name} ({keys})").into())
            }
        };
        let paper = theme::raised().blend(amber().opacity(0.12 * shape.amber));
        // Between two of the theme's inks, as the circle behind it turns amber.
        let ink = motion::mix(theme::content(), theme::on_accent(), shape.amber);
        let (going, coming) = words_at(t);
        let was = self.jump.morph.was.as_ref();
        // Only what it says fades. A turn of the arrow leaves the words be.
        let (was, coming) = match was {
            Some(was) if was.says == look.says => (None, 1.),
            was => (was, coming),
        };
        let run = self
            .jump
            .arrow
            .map_or(0., |at| arrow_at(part(at, now, motion::BASE)));
        let halo = self.jump.halo.map(|at| part(at, now, motion::SLOW * 2));
        // The ring the live header shows while the session waits; still in a
        // window that is not in front.
        let beacon = if self.active {
            Beacon::Waiting
        } else {
            Beacon::Still
        };
        let words = |says: &Says, opacity: f32| words(says, narrow, beacon, opacity);
        let slot = || {
            div()
                .absolute()
                .top_0()
                .right_0()
                .size(px(H))
                .flex()
                .items_center()
                .justify_center()
        };
        let button = crate::ui::labelled(div().id("jump-to-bottom"), gpui::Role::Button, name)
            .when_some(value, |d, v| d.aria_value(v))
            .relative()
            .flex_none()
            .h(px(H))
            .w(px(shape.width))
            .rounded_full()
            .border_1()
            .border_color(motion::mix(
                theme::border_strong(),
                amber().opacity(0.6),
                shape.amber,
            ))
            .bg(paper)
            .shadow_md()
            .cursor_pointer()
            .map(crate::ui::focusable)
            .hover(|s| s.bg(paper.blend(theme::fill_hover())))
            .tooltip(crate::ui::tip_text(tip))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right(px(H - 1.))
                    .overflow_hidden()
                    .children(was.and_then(|was| words(&was.says, going)))
                    .children(words(&look.says, coming)),
            )
            .child(
                // Inside the border, so the circle stays centered on the arrow.
                slot()
                    .top(px(-1.))
                    .right(px(-1.))
                    .when(shape.amber > 0., |d| {
                        d.child(
                            slot().child(
                                div()
                                    .size(px(DISC))
                                    .rounded_full()
                                    .bg(amber().opacity(shape.amber)),
                            ),
                        )
                    })
                    .when(shape.ring > 0., |d| {
                        d.child(slot().child(spinner(
                            self.active,
                            RING,
                            theme::working().opacity(shape.ring),
                        )))
                    })
                    .child(
                        div().relative().size(px(ARROW)).overflow_hidden().child(
                            icon("arrow-down01", ARROW)
                                .absolute()
                                .left_0()
                                .top(px(if look.up { -run } else { run }))
                                .text_color(ink)
                                .with_transformation(Transformation::rotate(radians(
                                    shape.up * std::f32::consts::PI,
                                ))),
                        ),
                    ),
            )
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if *over {
                    this.jump.arrow = Some(Instant::now());
                    cx.notify();
                }
            }))
            // action: none, the shell's `jump-to-latest` calls the same function; core cannot reach the executor.
            .on_click(cx.listener(|this, _, _, cx| {
                this.jump.arrow = Some(Instant::now());
                if matches!(&this.jump.morph.look, Some(l) if matches!(l.says, Says::NeedsYou(_))) {
                    this.go(Goal::Ask, cx);
                } else {
                    this.glide_to_latest(cx);
                }
            }));
        div()
            .relative()
            .flex_none()
            .when_some(halo, |d, t| {
                let out = px(-HALO * motion::ease_out(t));
                d.child(
                    div()
                        .absolute()
                        .top(out)
                        .bottom(out)
                        .left(out)
                        .right(out)
                        .rounded_full()
                        .border_1()
                        .border_color(amber().opacity(0.8 * (1. - t))),
                )
            })
            .child(button)
    }
}

/// The button's words, on one line from its left end.
fn words(says: &Says, narrow: bool, beacon: Beacon, opacity: f32) -> Option<Div> {
    let line = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(PAD))
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .whitespace_nowrap()
        .opacity(opacity)
        .ty(Type::Label);
    match says {
        Says::Nothing => None,
        Says::New => Some(
            line.text_color(theme::content())
                .child(t!("agent-view-jump-new")),
        ),
        Says::NeedsYou(asks) => Some(
            line.child(anim::beacon(beacon, amber()))
                .child(
                    div()
                        .flex_none()
                        .text_color(amber_ink())
                        .child(t!("agent-view-jump-needs-you")),
                )
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .max_w(px(ASK_MAX))
                            .truncate()
                            .text_color(theme::text_muted())
                            .child(asks.clone()),
                    )
                }),
        ),
    }
}

/// The amber as text: darker on a light ground, where the accent itself is
/// too pale to read at this size.
fn amber_ink() -> Hsla {
    if theme::is_light() {
        motion::mix(amber(), theme::content(), 0.35)
    } else {
        amber()
    }
}

const ASK_MAX: f32 = 180.;

/// How wide the words are, up to [`WORDS_MAX`]. None for the arrow alone.
fn words_width(says: &Says, narrow: bool, window: &Window) -> Option<f32> {
    let (size, _, weight) = Type::Label.metrics();
    let wide = |text: SharedString| {
        let run = TextRun {
            len: text.len(),
            font: gpui::Font {
                weight,
                ..font(theme::FONT_SANS)
            },
            color: theme::content(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(text, px(size), &[run], None);
        f32::from(line.width).ceil()
    };
    let gap = f32::from(crate::ui::sp(6.));
    let w = match says {
        Says::Nothing => return None,
        Says::New => wide(t!("agent-view-jump-new")),
        Says::NeedsYou(asks) => {
            let needs = BEACON_BOX + gap + wide(t!("agent-view-jump-needs-you"));
            if narrow {
                needs
            } else {
                needs + gap + wide(asks.clone()).min(ASK_MAX)
            }
        }
    };
    Some(w.min(WORDS_MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{bounds, size};

    fn at(top: f32, height: f32) -> Bounds<Pixels> {
        bounds(point(px(0.), px(top)), size(px(400.), px(height)))
    }

    fn look(says: Says) -> Look {
        Look {
            says,
            up: false,
            working: false,
        }
    }

    fn shape(width: f32) -> Shape {
        Shape {
            width,
            amber: 0.,
            up: 0.,
            ring: 0.,
        }
    }

    #[test]
    fn a_travel_lands_on_a_goal_that_moves() {
        for goal in [Goal::By(0.), Goal::End] {
            let (mut pos, mut end, mut t) = (0., 900., 0.);
            for i in 1..=20 {
                let next = i as f32 / 20.;
                pos += (end - pos) * share(goal, t, next);
                t = next;
                // Text streams in on the way.
                if i < 20 {
                    end += 7.;
                }
            }
            assert!((pos - end).abs() < 0.01, "{goal:?} {pos} {end}");
        }
    }

    #[test]
    fn a_jump_starts_gently_and_a_page_key_answers_at_once() {
        assert!(share(Goal::End, 0., 0.1) < 0.02);
        assert!(share(Goal::By(1.), 0., 0.1) > 0.3);
        assert!(jump_time(0.) < jump_time(1.));
        assert_eq!(jump_time(1.), jump_time(9.));
    }

    #[test]
    fn a_card_is_seen_while_its_answers_are() {
        let view = at(100., 500.);
        assert_eq!(side_of(at(200., 120.), view), Side::Seen);
        assert_eq!(side_of(at(560., 120.), view), Side::Below);
        assert_eq!(side_of(at(-60., 120.), view), Side::Above);
        // Taller than the view: its question is gone, its answers show.
        assert_eq!(side_of(at(-200., 700.), view), Side::Seen);
        assert_eq!(side_of(at(100., 700.), view), Side::Below);
    }

    #[test]
    fn going_to_a_card_leaves_it_seen() {
        let view = at(100., 500.);
        for card in [at(900., 120.), at(-700., 120.), at(900., 700.)] {
            let by = px(to_card(card, view));
            let moved = bounds(point(card.origin.x, card.origin.y - by), card.size);
            assert_eq!(side_of(moved, view), Side::Seen, "{card:?}");
        }
    }

    #[test]
    fn the_button_opens_from_a_circle_and_turns_back_from_where_it_is() {
        let t0 = Instant::now();
        let mut m = Morph::default();
        let new = look(Says::New);
        let (s, t) = m.step(&new, shape(112.), t0, false);
        assert_eq!((s.width, t), (H, 0.));
        let mid = t0 + motion::BASE / 4;
        let (s, _) = m.step(&new, shape(112.), mid, false);
        assert!(s.width > H && s.width < 112.);
        let (back, _) = m.step(&look(Says::Nothing), shape(H), mid, false);
        assert!((back.width - s.width).abs() < 0.01);
        assert_eq!(m.was, Some(new));
        let (s, t) = m.step(&look(Says::Nothing), shape(H), mid + motion::BASE, false);
        assert_eq!((s.width, t), (H, 1.));
        assert_eq!(m.was, None);
    }

    #[test]
    fn with_reduced_motion_the_button_changes_at_once() {
        let mut m = Morph::default();
        let (s, t) = m.step(&look(Says::New), shape(112.), Instant::now(), true);
        assert_eq!((s.width, t), (112., 1.));
    }

    #[test]
    fn old_words_are_gone_before_new_ones_read() {
        assert_eq!(words_at(0.), (1., 0.));
        assert_eq!(words_at(1.), (0., 1.));
        for i in 0..=20 {
            let (old, new) = words_at(i as f32 / 20.);
            assert!(old.min(new) < 0.1);
        }
    }

    #[test]
    fn the_arrow_and_the_light_end_where_they_began() {
        assert_eq!(arrow_at(0.), 0.);
        assert!(arrow_at(0.44) > ARROW * 0.9);
        assert!(arrow_at(0.46) < -ARROW * 0.8);
        assert!(arrow_at(1.).abs() < 1e-3);
        assert_eq!(light_at(0.), 0.);
        assert_eq!(light_at(0.2), 1.);
        assert!(light_at(1.).abs() < 1e-3);
    }
}
