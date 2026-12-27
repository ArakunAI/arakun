//! Editing the sidebar: the selection, undo, adding, moving and removing
//! pieces. Segments come from the preset. The popovers (`shell::inspector`)
//! and the rail while it is arranged (`shell::arrange`) use these. Every
//! change applies to the rail at once and saves (`crate::sidebar`).

use crate::ui::Type;
use std::time::{Duration, Instant};

use gpui::Point;

use super::arrange::Place;
use super::rail_blocks::url_title;
use super::*;
use crate::input::{InputEvent, TextInput};
use crate::palette::pins::Pin;
use crate::sidebar::{Item, Path as ItemPath, Piece, Preset, Sidebar};
use crate::t;

/// What the right column is about: the piece at this place.
pub(super) type BuilderSel = ItemPath;

/// What the palette's one-line field is asking for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum PinAsk {
    Url,
    Command,
}

pub(super) struct BuilderPrompt {
    pub(super) input: Entity<TextInput>,
    _sub: Subscription,
}

/// The builder's own state, kept on the shell.
#[derive(Default)]
pub(super) struct Builder {
    /// The sidebar is being arranged: a click on a piece opens its options.
    pub arranging: bool,
    pub inspector: super::inspector::Inspector,
    pub sel: Option<BuilderSel>,
    pub prompt: Option<BuilderPrompt>,
    pub history: History,
    /// The shared sidebar, while a profile's own is on screen.
    pub shared: Option<super::profile_look::Shared>,
    /// When a slider last moved: one drag is one step to undo.
    dragged: Option<Instant>,
    pub flash: Option<SharedString>,
    /// The item being dragged, to dim where it was.
    pub lifted: Option<BuilderSel>,
    /// Where it would land.
    pub landing: Option<super::arrange::Landing>,
    /// How far under its top the piece being dragged is held.
    pub grab: Pixels,
    /// What a right-click on the rail just took out, for the rail to say
    /// so and offer the way back, and the undo step that took it out, which
    /// tells one such note from the next.
    pub removed: Option<(SharedString, u64)>,
    /// The pointer is on that note: it stays, so Undo is not taken away
    /// from under a click.
    removed_hovered: bool,
    /// When that note goes, unless the pointer holds it.
    removed_until: Option<Instant>,
}

/// How long the rail offers to undo what a right-click took out.
const REMOVED_NOTE: Duration = Duration::from_secs(10);
/// How long it stays, at least, once the pointer that was on it has left.
const REMOVED_NOTE_LEFT: Duration = Duration::from_secs(2);

/// How long the note still stays at `now`: `None` when its time is up.
/// Under the pointer it is looked at again later, as leaving sets `until`.
fn note_stays(hovered: bool, until: Instant, now: Instant) -> Option<Duration> {
    if hovered {
        return Some(REMOVED_NOTE_LEFT);
    }
    Some(until.saturating_duration_since(now)).filter(|left| !left.is_zero())
}

/// A piece lifted from the palette (`from: None`) or from its place.
#[derive(Clone)]
pub(super) struct DraggedPiece {
    pub(super) from: Option<ItemPath>,
    pub(super) item: Item,
    pub(super) title: SharedString,
    pub(super) offset: Point<Pixels>,
}

/// What follows the pointer. GPUI draws it where the piece was, moved as far
/// as the pointer went; `offset` is where in the piece it was grabbed, which
/// in a tall list is far from its corner, so the pill goes back to the pointer.
fn drag_pill(title: SharedString, offset: Point<Pixels>, icon_name: &str) -> gpui::Div {
    div()
        .relative()
        .left(offset.x + px(10.))
        .top(offset.y + px(8.))
        .max_w(px(190.))
        .h(px(30.))
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(10.))
        .rounded(crate::ui::rad(8.))
        .border_1()
        .border_color(theme::active().opacity(0.6))
        .bg(theme::dialog())
        .shadow_lg()
        .font_sans()
        .ty(Type::Body)
        .text_color(theme::content())
        .child(icon(icon_name, 14.).text_color(theme::text_subtle()))
        .child(div().min_w_0().truncate().child(title))
}

impl Render for DraggedPiece {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_pill(self.title.clone(), self.offset, self.item.piece.icon())
    }
}

/// A slider that rests this long starts a new step to undo.
const DRAG_REST: Duration = Duration::from_millis(700);

const UNDO_KEEP: usize = 100;

/// The sidebar at one moment: its layout and how wide it was.
#[derive(Clone, PartialEq)]
pub(super) struct Moment {
    pub sidebar: Sidebar,
    pub width: f32,
}

/// The moments to go back and forward to.
#[derive(Default)]
pub(super) struct History {
    undo: Vec<Moment>,
    redo: Vec<Moment>,
    recorded: u64,
}

impl History {
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// How many steps were recorded, as a mark to tell whether a change
    /// made one. Not the length of `undo`, which stops growing when full.
    fn steps(&self) -> u64 {
        self.recorded
    }

    /// A change was made to `before`: one step to undo.
    pub(super) fn record(&mut self, before: Moment) {
        self.undo.push(before);
        if self.undo.len() > UNDO_KEEP {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.recorded += 1;
    }

    /// The moment one step back (or forward again), `current` kept for the
    /// way back. `None` when there is no step.
    fn step(&mut self, redo: bool, current: Moment) -> Option<Moment> {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let next = from.pop()?;
        to.push(current);
        Some(next)
    }
}

impl Shell {
    /// Applies a change with undo, saves, and redraws the rail and the builder.
    pub(super) fn change_sidebar(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Sidebar)) {
        self.builder.dragged = None;
        self.edit_sidebar(true, cx, f);
    }

    /// A change from a slider: the whole drag is one step to undo.
    pub(super) fn drag_sidebar(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Sidebar)) {
        let step = self.drag_starts();
        self.edit_sidebar(step, cx, f);
    }

    /// Whether a slider that moves now started moving now.
    fn drag_starts(&mut self) -> bool {
        let last = self.builder.dragged.replace(Instant::now());
        last.is_none_or(|t| t.elapsed() > DRAG_REST)
    }

    pub(super) fn moment(&self) -> Moment {
        Moment {
            sidebar: self.sidebar.clone(),
            width: self.rail.width,
        }
    }

    pub(super) fn set_moment(&mut self, to: Moment) {
        self.sidebar = to.sidebar;
        self.rail.width = to.width;
    }

    /// How wide the sidebar is, from the Look popover's slider.
    pub(super) fn set_rail_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.drag_starts() {
            let now = self.moment();
            self.builder.history.record(now);
        }
        self.rail.width = width;
        self.save_width(cx);
        cx.notify();
    }

    fn edit_sidebar(&mut self, step: bool, cx: &mut Context<Self>, f: impl FnOnce(&mut Sidebar)) {
        let before = self.moment();
        f(&mut self.sidebar);
        if self.sidebar != before.sidebar {
            if step {
                self.builder.history.record(before);
            }
            // Undo no longer brings back what the rail's note is about.
            self.builder.removed = None;
            self.save_sidebar();
        }
        // A selection can point past what is left.
        let valid = self
            .builder
            .sel
            .is_none_or(|p| self.sidebar.get(p).is_some());
        if !valid {
            self.builder.sel = None;
            self.close_pop(cx);
        }
        cx.notify();
    }

    /// A preset lays out the pieces and sets collapse and density; the look
    /// (card, side) stays as chosen.
    pub(super) fn apply_sidebar_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        let own = self.own_look();
        self.change_sidebar(cx, |s| {
            let layout = preset.apply(&s.style);
            *s = if own { layout.for_profile() } else { layout };
        });
        self.clear_builder_selection();
    }

    /// The preset the sidebar is laid out as, if it is one.
    pub(super) fn sidebar_preset(&self) -> Option<Preset> {
        self.sidebar.preset_in(self.own_look())
    }

    pub(super) fn undo_sidebar(&mut self, redo: bool, cx: &mut Context<Self>) {
        let now = self.moment();
        let open = self
            .builder
            .sel
            .and_then(|at| self.sidebar.get(at))
            .cloned();
        if let Some(to) = self.builder.history.step(redo, now) {
            self.set_moment(to);
            self.builder.removed = None;
            self.builder.dragged = None;
            self.save_sidebar();
            self.save(cx);
            // The options that are open stay with their piece, or close when
            // it is gone.
            if let Some(open) = open {
                self.builder.sel = self.sidebar.find(&open.piece);
                if self.builder.sel.is_none() {
                    self.close_pop(cx);
                }
            }
            cx.notify();
        }
    }

    /// A change made by a right-click on the rail, outside Customize, that
    /// takes something out. Undo is in the bar for arranging, out of sight from here,
    /// so the rail says what went and offers it back for a while.
    pub(super) fn remove_from_rail(
        &mut self,
        what: impl FnOnce(&Sidebar) -> Option<String>,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Sidebar),
    ) {
        let what = what(&self.sidebar);
        let before = self.builder.history.steps();
        self.change_sidebar(cx, f);
        let (Some(what), true) = (what, self.builder.history.steps() != before) else {
            return;
        };
        // The step is this note's alone: `change_sidebar` cleared the note
        // before, so a count kept in it would start over every time.
        let id = self.builder.history.steps();
        self.builder.removed = Some((what.into(), id));
        self.builder.removed_hovered = false;
        self.builder.removed_until = Some(Instant::now() + REMOVED_NOTE);
        cx.spawn(async move |this, cx| {
            let mut wait = REMOVED_NOTE;
            loop {
                cx.background_executor().timer(wait).await;
                let stays = this.update(cx, |this, cx| {
                    let b = &mut this.builder;
                    if b.removed.as_ref().is_none_or(|(_, i)| *i != id) {
                        return None;
                    }
                    let until = b.removed_until.unwrap_or_else(Instant::now);
                    let stays = note_stays(b.removed_hovered, until, Instant::now());
                    if stays.is_none() {
                        b.removed = None;
                        cx.notify();
                    }
                    stays
                });
                match stays {
                    Ok(Some(left)) => wait = left,
                    _ => break,
                }
            }
        })
        .detach();
    }

    /// The pointer came onto the rail's note or left it. Once it has left,
    /// the note stays a little longer, however long it was held.
    pub(super) fn hover_removed_note(&mut self, hovered: bool) {
        self.builder.removed_hovered = hovered;
        if !hovered {
            let least = Instant::now() + REMOVED_NOTE_LEFT;
            self.builder.removed_until = self.builder.removed_until.max(Some(least));
        }
    }

    /// Puts the sidebar back as it comes, at its first width.
    pub(super) fn reset_sidebar(&mut self, cx: &mut Context<Self>) {
        self.change_sidebar(cx, |s| *s = Sidebar::default());
        self.rail.width = crate::state::RAIL_W;
        self.clear_builder_selection();
        self.save_width(cx);
    }

    /// Uses a layout that came in a look.
    pub(super) fn import_sidebar(&mut self, layout: &serde_json::Value, cx: &mut Context<Self>) {
        let bytes = layout.to_string();
        let note = match Sidebar::parse(bytes.as_bytes()) {
            Some(s) => {
                // Pins are the person's own, in `pins.json`: one in a layout
                // from an older Arakun is left out, as a command there would
                // run on a click.
                let dropped = crate::sidebar::old_pins(bytes.as_bytes()).len();
                let own = self.own_look();
                self.change_sidebar(cx, |cur| {
                    let kept = std::mem::replace(cur, s);
                    if own {
                        // The side is every profile's, not this layout's.
                        cur.style.side = kept.style.side;
                        cur.style.collapse = kept.style.collapse;
                        cur.group_in_profiles();
                    }
                });
                self.clear_builder_selection();
                if dropped == 0 {
                    t!("shell-sidebar-imported")
                } else {
                    t!("shell-sidebar-imported-without-pins", count = dropped)
                }
            }
            None => t!("shell-sidebar-import-unreadable"),
        };
        self.toast_sidebar(note, cx);
    }

    /// A note in the popover open now, or over the message without one.
    pub(super) fn toast_sidebar(&mut self, note: SharedString, cx: &mut Context<Self>) {
        if self.builder.inspector.pop.is_none() {
            self.flash(note, cx);
            return;
        }
        self.builder.flash = Some(note);
        cx.notify();
    }

    /// Selects a piece, for the next one added to go to its segment.
    fn select(&mut self, sel: BuilderSel, cx: &mut Context<Self>) {
        self.builder.sel = Some(sel);
        self.builder.prompt = None;
        cx.notify();
    }

    /// A change that is using the sidebar, not editing it (folding a
    /// segment): saved, but not a step to undo.
    pub(super) fn quiet_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Sidebar)) {
        f(&mut self.sidebar);
        self.save_sidebar();
        cx.notify();
    }

    pub(super) fn ask_pin(&mut self, ask: PinAsk, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = match ask {
            PinAsk::Url => t!("sidebar-pin-url-placeholder"),
            PinAsk::Command => t!("sidebar-pin-command-placeholder"),
        };
        let input = cx.new(|cx| TextInput::new(placeholder, cx));
        let sub = cx.subscribe(&input, move |this, input, ev: &InputEvent, cx| match ev {
            InputEvent::Submit => {
                let text = input.read(cx).text().trim().to_string();
                this.builder.prompt = None;
                if !text.is_empty() {
                    match ask {
                        PinAsk::Url => {
                            let url = if text.contains("://") {
                                text
                            } else {
                                format!("https://{text}")
                            };
                            this.add_pin(Pin::url(url_title(&url), url), cx);
                        }
                        PinAsk::Command => this.add_pin(Pin::shell(text.clone(), text), cx),
                    }
                }
                cx.notify();
            }
            InputEvent::Cancel => {
                this.builder.prompt = None;
                cx.notify();
            }
            _ => {}
        });
        window.focus(&input.focus_handle(cx), cx);
        self.builder.prompt = Some(BuilderPrompt { input, _sub: sub });
        cx.notify();
    }

    /// The segment a click on a palette piece adds to: the one that holds
    /// the selected piece, else the sidebar's own choice (`Sidebar::home`).
    /// `None` when the sidebar has no segment.
    pub(super) fn add_target(&self) -> Option<usize> {
        match self.builder.sel {
            Some((s, _)) => Some(s),
            None => self.sidebar.home(),
        }
        .filter(|s| *s < self.sidebar.sections.len())
    }

    /// A click on a palette piece: at the end of `add_target`, and selected,
    /// so a new link or command can be named right away.
    pub(super) fn add_piece(&mut self, piece: Piece, cx: &mut Context<Self>) {
        let Some(s) = self.add_target() else {
            self.change_sidebar(cx, |sb| {
                sb.sections
                    .push(crate::sidebar::Section::new("", vec![piece]));
            });
            self.select((0, 0), cx);
            return;
        };
        let section = &self.sidebar.sections[s];
        // In a row of icons, plan usage and the account stay at the end.
        let end = section
            .foot()
            .filter(|_| section.mode == crate::sidebar::Mode::Row)
            .unwrap_or(section.items.len());
        let apart = !section.takes(&piece);
        self.change_sidebar(cx, |sb| {
            sb.put_at(Item::new(piece.clone()), (s, end), apart);
        });
        if let Some(at) = self.sidebar.find(&piece) {
            self.select(at, cx);
        }
    }

    /// Pins a link, command or tab from the builder: to `pins.json` with
    /// the palette's pins, drawn in the sidebar's Pinned block.
    pub(super) fn add_pin(&mut self, pin: Pin, cx: &mut Context<Self>) {
        let label = pin.label.clone();
        let note = if self.pins.has(&pin.key()) {
            t!("sidebar-pin-already", label = label.clone())
        } else if self.pins.items.len() >= crate::palette::pins::MAX {
            t!("sidebar-pin-full")
        } else {
            self.edit_pins(cx, |p| {
                p.add(pin);
            });
            t!("sidebar-pin-added", label = label)
        };
        self.builder.flash = Some(note);
        cx.notify();
    }

    /// The tab on screen as a pin, when it is a page or a file.
    pub(super) fn tab_pin(&self) -> Option<Pin> {
        let env = self.env();
        let tab = self.strip.active().filter(|t| t.is_in(&env.path))?;
        match &tab.kind {
            TabKind::Browser { url } if !url.is_empty() => {
                Some(Pin::url(url_title(url), url.to_string()))
            }
            TabKind::File { path } => Some(Pin::file(
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                ),
                path,
            )),
            _ => None,
        }
    }

    /// Forgets the selection and its fields. They point at a place, not at
    /// a piece: after a move or an import, another piece sits there.
    pub(super) fn clear_builder_selection(&mut self) {
        self.builder.sel = None;
        self.builder.prompt = None;
    }

    /// A piece was let go: it lands where the line was.
    /// Puts a piece let go in the empty part right where its outline was.
    /// The row of icons it left can be a line shorter, which moves what
    /// hangs over it.
    fn settle_piece(&mut self, piece: &Piece, top: Pixels, cx: &mut Context<Self>) {
        let Some(s) = self.sidebar.alone(piece) else {
            return;
        };
        let Some(now) = self.builder.inspector.segments().top_of(s) else {
            return;
        };
        let off = f32::from(now - top).round() as i16;
        if off == 0 {
            return;
        }
        let hangs = self.sidebar.hangs(s, piece);
        self.edit_sidebar(false, cx, |sb| {
            let s = &mut sb.sections[s];
            if hangs {
                s.below = s.below.saturating_add_signed(off);
            } else {
                s.above = s.above.saturating_add_signed(-off);
            }
        });
    }

    pub(super) fn drop_piece(
        &mut self,
        d: &DraggedPiece,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.builder.lifted = None;
        if let Some(land) = self.builder.landing.take() {
            let item = d.item.clone();
            if let Some(top) = land.top() {
                let piece = item.piece.clone();
                // Once it is drawn where it went.
                cx.on_next_frame(window, move |_, window, cx| {
                    cx.on_next_frame(window, move |this, _, cx| {
                        this.settle_piece(&piece, top, cx);
                    });
                });
            }
            let mut next = self.sidebar.clone();
            match land.place {
                Place::Gap { to, apart } => next.put_at(item, to, apart),
                Place::Room {
                    before,
                    over,
                    under,
                } => next.float(item, before, over, under),
            }
            // Let go where it was: nothing to undo.
            if next != self.sidebar {
                self.change_sidebar(cx, |s| *s = next);
            }
            self.clear_builder_selection();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titled(title: &str) -> Moment {
        let mut sidebar = Sidebar::default();
        sidebar.sections[0].title = title.into();
        Moment {
            sidebar,
            width: 200.,
        }
    }

    #[test]
    fn the_note_stays_under_the_pointer_and_a_while_after() {
        let now = Instant::now();
        let secs = Duration::from_secs;
        // Its time is up, but the pointer is on it.
        assert_eq!(
            note_stays(true, now, now + secs(5)),
            Some(REMOVED_NOTE_LEFT)
        );
        // Left alone, until its time.
        assert_eq!(note_stays(false, now + secs(3), now), Some(secs(3)));
        assert_eq!(note_stays(false, now, now), None);
        assert_eq!(note_stays(false, now, now + secs(1)), None);
    }

    #[test]
    fn every_recorded_change_is_a_step_of_its_own() {
        // What tells one note on the rail from the next.
        let mut h = History::default();
        h.record(titled("A"));
        let first = h.steps();
        h.step(false, titled("B"));
        h.record(titled("C"));
        assert_ne!(h.steps(), first);
    }

    #[test]
    fn a_new_change_drops_what_could_be_redone() {
        let mut h = History::default();
        h.record(titled("A"));
        h.step(false, titled("B"));
        assert!(h.can_redo());
        h.record(titled("A"));
        assert!(!h.can_redo());
        assert!(h.step(true, titled("C")).is_none());
    }
}
