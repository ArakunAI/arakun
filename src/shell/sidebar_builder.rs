//! Editing the sidebar: the selection, undo, the pieces that can be added,
//! dragging, and the options of a piece. Segments come from the preset. Customize's Sidebar
//! tab and the rail use these while the sidebar is being arranged
//! (`shell::arrange`). Every change applies to the rail at once and saves
//! (`crate::sidebar`).

use crate::ui::Type;
use std::time::{Duration, Instant};

use gpui::Point;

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
    pub sel: Option<BuilderSel>,
    pub prompt: Option<BuilderPrompt>,
    pub history: History,
    pub flash: Option<SharedString>,
    /// The item being dragged, to dim where it was.
    pub lifted: Option<BuilderSel>,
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

fn drag_pill(title: SharedString, offset: Point<Pixels>, icon_name: &str) -> gpui::Div {
    div()
        .relative()
        .left(-offset.x)
        .top(-offset.y)
        .w(px(190.))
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

const UNDO_KEEP: usize = 100;

/// The layouts to go back and forward to.
#[derive(Default)]
pub(super) struct History {
    undo: Vec<Sidebar>,
    redo: Vec<Sidebar>,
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
    fn record(&mut self, before: Sidebar) {
        self.undo.push(before);
        if self.undo.len() > UNDO_KEEP {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.recorded += 1;
    }

    /// The layout one step back (or forward again), `current` kept for the
    /// way back. `None` when there is no step.
    fn step(&mut self, redo: bool, current: &Sidebar) -> Option<Sidebar> {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let next = from.pop()?;
        to.push(current.clone());
        Some(next)
    }
}

/// A titled block of the side columns.
fn panel_title(text: &str) -> gpui::Div {
    div()
        .pt(crate::ui::sp(14.))
        .pb(crate::ui::sp(6.))
        .px(crate::ui::sp(4.))
        .ty(Type::Caption)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_faint())
        .child(text.to_uppercase())
}

impl Shell {
    /// Applies a change with undo, saves, and redraws the rail and the builder.
    pub(super) fn change_sidebar(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Sidebar)) {
        let before = self.sidebar.clone();
        f(&mut self.sidebar);
        if self.sidebar != before {
            self.builder.history.record(before);
            // Undo no longer brings back what the rail's note is about.
            self.builder.removed = None;
            self.sidebar.save();
        }
        // A selection can point past what is left.
        let valid = self
            .builder
            .sel
            .is_none_or(|p| self.sidebar.get(p).is_some());
        if !valid {
            self.builder.sel = None;
        }
        cx.notify();
    }

    /// A preset lays out the pieces and sets collapse and density; the look
    /// (card, side) stays as chosen.
    pub(super) fn apply_sidebar_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.change_sidebar(cx, |s| *s = preset.apply(&s.style));
        self.clear_builder_selection();
    }

    /// The preset the sidebar is laid out as, if it is one.
    pub(super) fn sidebar_preset(&self) -> Option<Preset> {
        self.sidebar.preset()
    }

    pub(super) fn undo_sidebar(&mut self, redo: bool, cx: &mut Context<Self>) {
        if let Some(prev) = self.builder.history.step(redo, &self.sidebar) {
            self.sidebar = prev;
            self.builder.removed = None;
            self.sidebar.save();
            self.builder.sel = None;
            cx.notify();
        }
    }

    /// A change made by a right-click on the rail, outside Customize, that
    /// takes something out. Undo lives in Customize, out of sight from here,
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

    pub(super) fn select_builder(
        &mut self,
        sel: BuilderSel,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(sel, cx)
    }

    /// Selects a piece and makes the fields for it.
    fn select(&mut self, sel: BuilderSel, cx: &mut Context<Self>) {
        self.builder.sel = Some(sel);
        self.builder.prompt = None;
        cx.notify();
    }

    /// A change that is using the sidebar, not editing it (folding a
    /// segment): saved, but not a step to undo.
    pub(super) fn quiet_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Sidebar)) {
        f(&mut self.sidebar);
        self.sidebar.save();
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
        let end = self.sidebar.sections[s].items.len();
        self.change_sidebar(cx, |sb| {
            sb.insert(Item::new(piece), (s, end));
        });
        // Last in its segment, also when it moved there from the same one.
        let last = self.sidebar.sections[s].items.len().saturating_sub(1);
        self.select((s, last), cx);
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

    // ── The tab ─────────────────────────────────────────────────────────

    /// Forgets the selection and its fields. They point at a place, not at
    /// a piece: after a move or an import, another piece sits there.
    pub(super) fn clear_builder_selection(&mut self) {
        self.builder.sel = None;
        self.builder.prompt = None;
    }

    pub(super) fn drop_piece(&mut self, d: &DraggedPiece, to: ItemPath, cx: &mut Context<Self>) {
        self.builder.lifted = None;
        let (from, item) = (d.from, d.item.clone());
        self.change_sidebar(cx, |s| {
            match from {
                Some(from) => s.move_item(from, to),
                None => s.insert(item, to),
            };
        });
        self.clear_builder_selection();
    }

    pub(super) fn render_item_options(
        &self,
        p: ItemPath,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(item) = self.sidebar.get(p).cloned() else {
            return div();
        };
        let mut out = div()
            .flex()
            .flex_col()
            .child(panel_title(&item.piece.label()));
        if let Piece::Projects {
            envs,
            changes,
            only_open,
            profiles,
        } = item.piece
        {
            out = out
                .child(
                    ui::switch_row("sb-envs", &t!("sidebar-option-envs"), envs).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.change_sidebar(cx, |s| {
                                if let Some(Item {
                                    piece: Piece::Projects { envs, .. },
                                    ..
                                }) = s.get_mut(p)
                                {
                                    *envs = !*envs;
                                }
                            })
                        }),
                    ),
                )
                .child(
                    ui::switch_row("sb-changes", &t!("sidebar-option-changes"), changes).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.change_sidebar(cx, |s| {
                                if let Some(Item {
                                    piece: Piece::Projects { changes, .. },
                                    ..
                                }) = s.get_mut(p)
                                {
                                    *changes = !*changes;
                                }
                            })
                        }),
                    ),
                )
                .child(
                    ui::switch_row("sb-only-open", &t!("sidebar-option-only-open"), only_open)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_sidebar(cx, |s| {
                                if let Some(Item {
                                    piece: Piece::Projects { only_open, .. },
                                    ..
                                }) = s.get_mut(p)
                                {
                                    *only_open = !*only_open;
                                }
                            })
                        })),
                )
                .child(
                    ui::switch_row("sb-profiles", &t!("sidebar-option-profiles"), profiles)
                        // action: none, an option of the piece picked here.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_sidebar(cx, |s| {
                                if let Some(Item {
                                    piece: Piece::Projects { profiles, .. },
                                    ..
                                }) = s.get_mut(p)
                                {
                                    *profiles = !*profiles;
                                }
                            })
                        })),
                );
        }
        if let Piece::Usage { line } = item.piece {
            out = out.child(
                ui::switch_row("sb-usage-line", &t!("sidebar-option-usage-line"), line).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.change_sidebar(cx, |s| {
                            if let Some(Item {
                                piece: Piece::Usage { line },
                                ..
                            }) = s.get_mut(p)
                            {
                                *line = !*line;
                            }
                        })
                    }),
                ),
            );
        }
        out.child(
            div().pt(crate::ui::sp(12.)).child(
                ui::button_with(
                    "sb-item-remove",
                    Some("view-off"),
                    t!("sidebar-option-remove"),
                    ui::ButtonKind::Danger,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_sidebar(cx, |s| {
                        s.remove(p);
                    });
                    // The next piece slides into this place; the fields
                    // still hold what was typed for the one that went.
                    this.clear_builder_selection();
                })),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titled(title: &str) -> Sidebar {
        let mut s = Sidebar::default();
        s.sections[0].title = title.into();
        s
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
        h.step(false, &titled("B"));
        h.record(titled("C"));
        assert_ne!(h.steps(), first);
    }

    #[test]
    fn a_new_change_drops_what_could_be_redone() {
        let mut h = History::default();
        h.record(titled("A"));
        h.step(false, &titled("B"));
        assert!(h.can_redo());
        h.record(titled("A"));
        assert!(!h.can_redo());
        assert!(h.step(true, &titled("C")).is_none());
    }
}
