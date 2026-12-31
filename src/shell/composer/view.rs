//! How the composer is drawn: what waits above the text, the text with its
//! caret, and the bar of chips and buttons under it.

use super::*;
use crate::agent::notes::NoteKind;
use crate::t;
use crate::ui::Type;
use gpui::Role;

/// The composer caret, in pixels.
pub(super) const CARET_WIDTH: f32 = 1.5;
const CARET_HEIGHT: f32 = 16.;
/// The line the placeholder sits on, which centers the caret before the text.
const PLACEHOLDER_LINE: f32 = 22.;
/// Space above and below the composer's text, kept around the caret when it scrolls.
const COMPOSER_PAD: f32 = 12.;
/// How wide the completion list gets, and how far it travels as it opens.
const LIST_W: f32 = 440.;
const LIST_TRAVEL: f32 = 6.;
/// About how wide a letter of a note in the bar is, to know its width before
/// it is drawn: drawn, it may already be cut short.
const NOTE_LETTER_W: f32 = 6.5;

/// The setup chip says three things; past this its reasoning level is cut.
const SETUP_CHIP_MAX_W: f32 = 420.;

/// How wide the bar and its parts were last drawn. What the bar shows next
/// depends on them (`bar::fit`), since a label's width is only known drawn.
#[derive(Default)]
pub(super) struct Measured {
    bar: Rc<Cell<f32>>,
    /// The chips with their words; kept while they are folded to icons.
    chips: Rc<Cell<f32>>,
    /// What the chips said when `chips` was taken (`signature`). A width
    /// kept for other words says nothing about these.
    chips_for: Cell<u64>,
    /// The chips as icons; kept while they show their words.
    icons: Rc<Cell<f32>>,
    /// What the side said; kept while it is left out.
    side: Rc<Cell<f32>>,
    side_for: Cell<u64>,
    context: Rc<Cell<f32>>,
    buttons: Rc<Cell<f32>>,
    /// The text's scroll as the last render saw it: its box, what is hidden,
    /// and how far it is scrolled.
    scroll: Rc<Cell<(f32, f32, f32)>>,
}

/// A number that changes when what a part of the bar says does.
fn signature(said: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    said.hash(&mut hasher);
    hasher.finish()
}

/// Notes how wide its parent is drawn, and draws once more when that
/// changed. Its parent is `relative`; it draws nothing itself.
fn measure(width: Rc<Cell<f32>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let now: f32 = bounds.size.width.into();
            if (width.get() - now).abs() > 0.5 {
                width.set(now);
                // A refresh asked for while drawing is dropped.
                window.on_next_frame(|window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// The text's scroll box: how tall it is, how much text is out of sight, and
/// how much of that is above.
fn scroll_state(scroll: &ScrollHandle) -> (f32, f32, f32) {
    (
        scroll.bounds().size.height.into(),
        scroll.max_offset().y.into(),
        (-scroll.offset().y).into(),
    )
}

/// The text fading out at the edge it scrolls under.
fn fade(top: bool) -> gpui::Div {
    let (solid, clear) = (theme::raised(), theme::raised().opacity(0.));
    div()
        .absolute()
        .left_0()
        .right(px(10.))
        .h(px(18.))
        .map(|d| if top { d.top_0() } else { d.bottom_0() })
        .bg(gpui::linear_gradient(
            if top { 180. } else { 0. },
            gpui::linear_color_stop(solid, 0.),
            gpui::linear_color_stop(clear, 1.),
        ))
}

/// Covers the card while something is dragged over it, and says what a drop
/// does. Drawn all the time and see-through until then: gpui styles a drag
/// target, and has no other way to tell a view a drag is over it.
fn drop_cover<T: 'static>(what: SharedString) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::ui::rad(ui::RADIUS_XL))
        .bg(theme::raised())
        .ty(Type::Label)
        .text_color(theme::content())
        .opacity(0.)
        .drag_over::<T>(|s, _, _, _| s.opacity(1.))
        .child(what)
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let here = self.here();
        let ready = !here.text.bare().trim().is_empty() || here.has_extras();
        self.swarm_out = self
            .swarm_leaving
            .track(self.frame.swarm.then_some(&()), window)
            .map(|(_, t)| t);
        // The list over the card: open, or fading out for a moment after it
        // closed (gpui drops an element the frame it leaves the tree).
        let gone = self
            .completion_leaving
            .track(self.completion.as_ref(), window);
        // In a pane the list takes a share of it; on the start screen, of the window.
        let most = completion::rows_for(
            self.frame
                .room
                .unwrap_or_else(|| window.viewport_size().height.into()),
        );
        let completion = match (&self.completion, gone) {
            (Some(open), _) => Some(
                ui::motion::rise(
                    self.render_completion(open, most, cx),
                    "completion-in",
                    LIST_TRAVEL,
                    ui::motion::FAST,
                )
                .into_any_element(),
            ),
            (None, Some((closed, t))) => {
                let (opacity, offset) =
                    ui::motion::leave_at(t, ui::motion::From::Below, LIST_TRAVEL);
                Some(ui::motion::inert(
                    self.render_completion(&closed, most, cx)
                        .opacity(opacity)
                        .mb(px(-offset)),
                ))
            }
            (None, None) => None,
        };
        // The list of notes a chip opened takes the same place; completion,
        // which follows the typing, goes first.
        if self
            .notes_open
            .is_some_and(|kind| !self.here().notes.iter().any(|n| n.kind == kind))
        {
            self.notes_open = None;
        }
        let notes_gone = self.notes_leaving.track(self.notes_open.as_ref(), window);
        let completion = completion.or_else(|| match (self.notes_open, notes_gone) {
            (Some(kind), _) => Some(
                ui::motion::rise(
                    self.render_notes_list(kind, cx),
                    "notes-list-in",
                    LIST_TRAVEL,
                    ui::motion::FAST,
                )
                .into_any_element(),
            ),
            (None, Some((kind, t))) => {
                let (opacity, offset) =
                    ui::motion::leave_at(t, ui::motion::From::Below, LIST_TRAVEL);
                Some(ui::motion::inert(
                    self.render_notes_list(kind, cx)
                        .opacity(opacity)
                        .mb(px(-offset)),
                ))
            }
            (None, None) => None,
        });
        let tray = self.render_tray(cx);
        let limits = self.render_limits(cx);
        let secret = self.render_secret_notice(cx);
        let cold = self.render_cold_notice(cx);
        // In a pane the text takes a share of it; on the start screen, of the window.
        let room = room::text_room(
            self.frame
                .room
                .unwrap_or_else(|| window.viewport_size().height.into()),
        );
        let text = self.render_text(focused, room, cx);
        let bar = self.render_bar(ready, cx);
        div()
            .id("composer")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .drag_over::<drag::DraggedSession>(|s, _, _, _| {
                s.border_color(theme::active())
                    .bg(theme::active().opacity(0.06))
            })
            .on_drop(cx.listener(|_, d: &drag::DraggedSession, _, cx| {
                cx.emit(ComposerEvent::DropSession(d.clone()))
            }))
            // Files dropped from a file manager wait above the text; folders go in as mentions.
            .drag_over::<gpui::ExternalPaths>(|s, _, _, _| {
                s.border_color(theme::active())
                    .bg(theme::active().opacity(0.06))
            })
            .on_drop(
                cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    this.push_mentions(paths.paths());
                    window.focus(&this.focus, cx);
                    this.changed(cx);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    cx.notify();
                }),
            )
            // Linux middle-click pastes the primary selection.
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.paste(crate::platform::read_primary(cx), cx);
                }),
            )
            .cursor_text()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            // As round as the window's cards; its buttons sit 8 px in. Raised
            // off the sheet by its tone, which light mode barely shows, so it
            // keeps a border; a stronger one while typing (and it lights up
            // when something is dragged over).
            .rounded(crate::ui::rad(ui::RADIUS_XL))
            .border_1()
            .border_color(if focused {
                theme::border_strong()
            } else {
                theme::border_subtle()
            })
            .bg(theme::raised())
            // Over the card and whatever is above it, so nothing moves when
            // it opens. Deferred, to paint over the session's transcript.
            .children(completion.map(|list| {
                gpui::deferred(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(gpui::relative(1.))
                        .px(crate::ui::sp(8.))
                        .pb(crate::ui::sp(6.))
                        .child(list),
                )
            }))
            .children(tray)
            .children(limits)
            .children(secret)
            .children(cold)
            .child(text)
            .child(bar)
            .child(drop_cover::<gpui::ExternalPaths>(t!("composer-drop-files")))
            .child(drop_cover::<drag::DraggedSession>(t!(
                "composer-drop-session"
            )))
    }
}

/// A notice that holds the draft until it is answered: an alert, what it is
/// about with more `lines` under it, and its `buttons` on the right.
pub(super) fn held_notice(
    id: &'static str,
    what: SharedString,
    lines: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .mx(px(8.))
        .mt(px(8.))
        .px(crate::ui::sp(10.))
        .py(crate::ui::sp(8.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .bg(Hsla::from(theme::attention()).opacity(0.10))
        .ty(Type::Caption)
        .text_color(theme::text_muted())
        .child(
            div()
                .flex()
                .items_start()
                .gap(crate::ui::sp(8.))
                .child(icon("alert-circle", 14.).text_color(theme::attention()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(crate::ui::sp(2.))
                        .child(div().text_color(theme::content()).child(what))
                        .children(lines),
                ),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(crate::ui::sp(6.))
                .children(buttons),
        )
        .into_any_element()
}

impl Composer {
    /// The completion list: what it holds and how many match, its rows or
    /// why it has none, and the keys that work in it.
    fn render_completion(
        &self,
        comp: &Completion,
        most: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let title = match comp.kind {
            Kind::Files => t!("composer-list-files"),
            Kind::Commands => t!("composer-list-commands"),
            Kind::Prompts => t!("composer-list-prompts"),
        };
        // Only the rows in view are built: the `/` list holds every command
        // and skill, which can be hundreds.
        let (items, kind, at) = (comp.items.clone(), comp.kind, comp.selected);
        let row = move |i: usize, cx: &mut Context<Self>| {
            let item = &items[i];
            let selected = i == at;
            let name = StyledText::new(item.label.clone()).with_highlights(
                item.matched.iter().cloned().map(|range| {
                    (
                        range,
                        HighlightStyle {
                            color: Some(theme::content()),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        },
                    )
                }),
            );
            ui::labelled(div().id(("compl", i)), Role::ListBoxOption, item.spoken())
                .aria_selected(selected)
                .flex()
                .flex_none()
                .items_center()
                .gap(crate::ui::sp(8.))
                // A virtual list does not stretch its rows.
                .w_full()
                .h(px(ui::MENU_ROW_H))
                .px(crate::ui::sp(8.))
                .rounded(ui::menu_row_radius())
                .cursor_pointer()
                .map(|d| {
                    if selected {
                        d.bg(theme::fill_selected())
                    } else {
                        d.hover(|s| s.bg(theme::fill_hover()))
                    }
                })
                .map(|d| match item.icon {
                    Some(name) => {
                        d.child(icon(name, 14.).flex_none().text_color(theme::text_subtle()))
                    }
                    // A prompt without a pin keeps the pin's room, so names line up.
                    None if kind == Kind::Prompts => d.child(div().flex_none().w(px(14.))),
                    None => d,
                })
                .child(
                    div()
                        .flex_none()
                        .max_w(gpui::relative(0.7))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .map(|d| {
                            // Paths read as words; commands and prompts are typed.
                            if kind == Kind::Files {
                                d.ty(Type::Body)
                            } else {
                                d.font_family(theme::FONT_MONO).ty(Type::Mono)
                            }
                        })
                        .text_color(if selected {
                            theme::content()
                        } else {
                            theme::text_muted()
                        })
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .children(item.detail.clone()),
                )
                .when_some(item.source.clone(), |d, source| {
                    d.child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(source),
                    )
                })
                // action: none, puts the row in this composer's draft
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(c) = &mut this.completion {
                        c.selected = i;
                    }
                    this.accept_completion(cx);
                }))
        };
        let keys = |keys: &[&str], what: SharedString| ui::key_hint(keys, what);
        let footer = match (comp.kind, comp.items.is_empty()) {
            // Nothing to pick: only how a prompt gets saved.
            (Kind::Prompts, true) => vec![keys(&["Ctrl", "S"], t!("composer-keys-save"))],
            (_, true) => Vec::new(),
            (Kind::Prompts, false) => vec![
                keys(&["Enter"], t!("composer-keys-insert")),
                keys(&["Alt", "P"], t!("composer-keys-pin")),
                keys(&["Alt", "D"], t!("composer-keys-delete")),
                keys(&["Ctrl", "S"], t!("composer-keys-save")),
            ],
            (_, false) => vec![
                keys(&["↑", "↓"], t!("composer-keys-move")),
                keys(&["Enter"], t!("composer-keys-insert")),
                keys(&["Esc"], t!("composer-keys-close")),
            ],
        };
        list_panel(
            "completion",
            title,
            (comp.total > 0).then(|| comp.total.to_string().into()),
        )
        .role(Role::ListBox)
        .map(|d| match &comp.note {
            Some(note) => d.child(
                div()
                    .flex()
                    .items_center()
                    .min_h(px(ui::MENU_ROW_H))
                    .px(crate::ui::sp(8.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(note.clone()),
            ),
            None => d.child(
                uniform_list(
                    "completion-rows",
                    comp.items.len(),
                    cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| row(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.completion_scroll)
                .h(px(ui::MENU_ROW_H * comp.items.len().min(most) as f32)),
            ),
        })
        .when(!footer.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(crate::ui::sp(12.))
                    .gap_y(crate::ui::sp(4.))
                    .mt(crate::ui::sp(4.))
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(6.))
                    .pb(crate::ui::sp(4.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .children(footer),
            )
        })
    }

    /// The agent is out of its limits: why, and the other agent when it can run.
    fn render_limits(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (why, other, other_ok) = self.frame.limits.clone()?;
        let offer = !self.frame.in_session && other_ok;
        Some(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .mx(px(8.))
                .mt(px(8.))
                .px(crate::ui::sp(10.))
                .py(crate::ui::sp(6.))
                .rounded(crate::ui::rad(ui::RADIUS))
                .bg(Hsla::from(theme::attention()).opacity(0.10))
                .ty(Type::Caption)
                .text_color(theme::text_muted())
                .child(icon("alert-circle", 14.).text_color(theme::attention()))
                .child(div().flex_1().min_w_0().child(why))
                .when(offer, |d| {
                    d.child(
                        ui::button(
                            "composer-switch-agent",
                            t!("composer-use-agent", agent = other.label()),
                            ui::ButtonKind::Outline,
                            true,
                        )
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(ComposerEvent::UseAgent(other))),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// The draft, or the placeholder, with the caret and the input method's
    /// canvas over it.
    fn render_text(&self, focused: bool, room: f32, cx: &mut Context<Self>) -> AnyElement {
        let draft = self.here().text.bare();
        let home = self.frame.home;
        // The caret is painted at the end of the laid-out draft rather than typed
        // into it as a glyph, which sat off the last letter by the glyph's side
        // bearings and could wrap onto a line of its own.
        let mut painted: Option<(TextLayout, usize)> = None;
        let mut show_caret = focused;
        if draft.is_empty() {
            self.layout.borrow_mut().take();
        }
        let text: AnyElement = if draft.is_empty() {
            div()
                .relative()
                .text_color(theme::text_subtle())
                .child(placeholder(
                    self.frame.agent,
                    self.frame.bot.as_deref(),
                    self.frame.busy,
                    self.frame.part,
                ))
                .into_any_element()
        } else {
            let sel = draft.selection();
            // Highlights may not overlap; while composing, the input method's
            // text is underlined and any selection inside it is its own.
            let highlight = match draft.marked() {
                Some(marked) => Some((
                    marked,
                    HighlightStyle {
                        underline: Some(UnderlineStyle {
                            thickness: px(1.),
                            color: Some(theme::content()),
                            wavy: false,
                        }),
                        ..Default::default()
                    },
                )),
                None => (!sel.is_empty()).then(|| {
                    let alpha = if focused { 0.35 } else { 0.18 };
                    (
                        sel.clone(),
                        HighlightStyle {
                            background_color: Some(gpui::Hsla {
                                a: alpha,
                                ..theme::text_selection()
                            }),
                            ..Default::default()
                        },
                    )
                }),
            };
            let shown = Self::shown_text(&draft, &self.masked_ranges());
            let styled = StyledText::new(shown).with_highlights(highlight);
            painted = Some((styled.layout().clone(), draft.head()));
            show_caret = focused && sel.is_empty();
            styled.into_any_element()
        };
        // From the frame before: the scroll box is laid out after this runs.
        // The caret's canvas draws again when the frame proves it stale.
        let scroll = scroll_state(&self.scroll);
        self.measured.scroll.set(scroll);
        let (view, hidden, scrolled) = scroll;
        let thumb = room::thumb(view, hidden, scrolled);
        let text_box = div()
            .id("composer-text")
            .relative()
            .px(crate::ui::sp(12.))
            .pt(crate::ui::sp(if home { 12. } else { COMPOSER_PAD }))
            .pb(crate::ui::sp(if home { 16. } else { COMPOSER_PAD }))
            // Typed text at the size of the replies it answers.
            .text_size(px(crate::agent::markdown::MdStyle::reply().size))
            .line_height(px(22.))
            .max_h(px(room))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.click(ev.position, ev.click_count, ev.modifiers.shift, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.selecting && ev.pressed_button == Some(MouseButton::Left) {
                    this.drag_to(ev.position, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.release(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.release(cx)),
            )
            // The caret and input canvas cover the text only: sized to the
            // scroll box itself, the bottom padding would count as overflow
            // and the composer would scroll even when empty.
            .child(
                div()
                    .relative()
                    .child(text)
                    .child(self.caret_canvas(painted, show_caret, cx)),
            );
        div()
            .relative()
            .child(text_box)
            // Text is hidden above, below, or both.
            .when(scrolled >= 1., |d| d.child(fade(true)))
            .when(hidden - scrolled >= 1., |d| d.child(fade(false)))
            // Where the view is in the draft. The wheel and the keys scroll it.
            .children(thumb.map(|(top, height)| {
                div()
                    .absolute()
                    .right(px(3.))
                    .top(px(top + 3.))
                    .w(px(4.))
                    .h(px((height - 6.).max(8.)))
                    .rounded_full()
                    .bg(theme::border_strong())
            }))
            .into_any_element()
    }

    /// Hands the text to input methods, keeps its layout for clicks, paints
    /// the caret at `painted`'s head, and scrolls it into view after an edit.
    fn caret_canvas(
        &self,
        painted: Option<(TextLayout, usize)>,
        show_caret: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus.clone();
        let caret = self.caret.clone();
        let (layout_cell, reveal, scroll) = (
            self.layout.clone(),
            self.reveal.clone(),
            self.scroll.clone(),
        );
        let seen = self.measured.scroll.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                // The scrollbar and the fades were drawn from the frame
                // before: draw again when this one moved the scroll.
                let (now, then) = (scroll_state(&scroll), seen.get());
                if (now.0 - then.0).abs() > 0.5
                    || (now.1 - then.1).abs() > 0.5
                    || (now.2 - then.2).abs() > 0.5
                {
                    window.on_next_frame(|window, _| window.refresh());
                }
                // The text is laid out and placed by now: keep it for
                // clicks and the IME, paint the caret, and bring the
                // caret into view after an edit.
                let (at, line) = match &painted {
                    Some((layout, head)) => {
                        *layout_cell.borrow_mut() = Some(layout.clone());
                        let Some(at) = layout.position_for_index(*head) else {
                            caret.borrow_mut().hide();
                            return;
                        };
                        (at, layout.line_height())
                    }
                    // Empty: just before the placeholder.
                    None => (bounds.origin + point(px(-1.), px(0.)), px(PLACEHOLDER_LINE)),
                };
                if show_caret {
                    let (drawn, alpha) = caret.borrow_mut().frame(at - bounds.origin, window, cx);
                    let drawn = bounds.origin + drawn;
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(drawn.x, drawn.y + (line - px(CARET_HEIGHT)) / 2.),
                                size(px(CARET_WIDTH), px(CARET_HEIGHT)),
                            ),
                            crate::caret::faded(theme::active(), alpha),
                        )
                        .corner_radii(crate::caret::radius(CARET_WIDTH)),
                    );
                } else {
                    caret.borrow_mut().hide();
                }
                if painted.is_none() || !reveal.take() {
                    return;
                }
                let view = scroll.bounds();
                let (top, bottom) = (
                    view.top() + px(COMPOSER_PAD),
                    view.bottom() - px(COMPOSER_PAD),
                );
                let mut offset = scroll.offset();
                let shift = if at.y < top {
                    top - at.y
                } else if at.y + line > bottom {
                    bottom - (at.y + line)
                } else {
                    px(0.)
                };
                if shift != px(0.) {
                    offset.y = (offset.y + shift).clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(offset);
                    // A refresh asked for while drawing is dropped.
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// The bar under the text: attach, the agent and permission chips, what
    /// there is to say beside them, the session's context, and the stop and
    /// send buttons. `ready` is whether there is anything to send. It never
    /// wraps: what does not fit is left out, in `bar::fit`'s order.
    fn render_bar(&self, ready: bool, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.measured;
        let flash = self.flash.clone();
        let side = bar::side(
            self.flash.is_some(),
            self.frame.busy,
            ready,
            self.here().text.bare().is_empty(),
            self.frame.usage_line.is_some(),
        );
        let (gap, pad): (f32, f32) = (crate::ui::sp(4.).into(), crate::ui::sp(8.).into());
        let context = self.frame.context.clone();
        // A width is only good for the words it was taken with: a shorter
        // model name or usage line may fit where the last one did not.
        let f = &self.frame;
        let chips_say = signature((
            f.agent.label(),
            &f.model_label,
            &f.effort_label,
            f.fast,
            &f.seat,
            f.focus.map(|(focus, pick)| (focus_label(focus), pick)),
            &f.permissions,
        ));
        let side_says = signature((side as u8, &f.usage_line));
        // Attach, the chips and the buttons, and the context when it shows.
        let parts = 3 + usize::from(context.is_some());
        let need = bar::Need {
            // Not drawn with these words yet: they show once, and the next
            // frame knows their width.
            chips: if m.chips_for.get() == chips_say {
                m.chips.get()
            } else {
                0.
            },
            icons: m.icons.get(),
            side: match side {
                bar::Side::Nothing => 0.,
                bar::Side::Note => self.flash.as_ref().map_or(0., |note| {
                    note.chars().count() as f32 * NOTE_LETTER_W + 2. * pad
                }),
                _ if m.side_for.get() == side_says => m.side.get(),
                _ => 0.,
            },
            rest: ui::BUTTON_H
                + m.buttons.get()
                + context.as_ref().map_or(0., |_| m.context.get())
                + gap * (parts - 1) as f32,
            gap,
        };
        let fit = bar::fit(m.bar.get() - 2. * pad, need, side == bar::Side::Note);
        if fit.words {
            m.chips_for.set(chips_say);
        }
        if fit.side {
            m.side_for.set(side_says);
        }
        // A note the bar has no room for, in full, on a line over it.
        let note_line = flash.filter(|_| fit.note_line).map(|note| {
            div()
                .px(crate::ui::sp(12.))
                .pb(crate::ui::sp(6.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(note)
        });
        let bar = div()
            .relative()
            .flex()
            .items_center()
            .gap(crate::ui::sp(4.))
            .px(crate::ui::sp(8.))
            .pb(crate::ui::sp(8.))
            .child(measure(m.bar.clone()))
            .child(
                // Opens the attach picker; picked files become `@` mentions.
                ui::labelled(
                    div().id("composer-add"),
                    Role::Button,
                    t!("composer-attach-files"),
                )
                .group("composer-add")
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(ui::BUTTON_H))
                .rounded(ui::nested(ui::RADIUS_XL, 8.))
                .bg(theme::fill_selected())
                .cursor_pointer()
                .map(ui::focusable)
                .hover(|s| s.bg(theme::selection_hover()))
                .tooltip(ui::tip_text(t!("composer-attach-files")))
                .child(hover_icon(
                    "add01",
                    14.,
                    theme::text_subtle(),
                    theme::content(),
                    "composer-add",
                ))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::AttachFiles))),
            )
            .child(self.render_chips(fit.words, cx))
            // Folded, the chips no longer fill the bar: this keeps the
            // buttons at its end.
            .when(!fit.words, |d| d.child(div().flex_1()))
            .children(fit.side.then(|| self.render_side(side)).flatten())
            .when_some(context, |d, gauge| {
                d.child(
                    div()
                        .relative()
                        .flex_none()
                        .child(self.render_context(gauge, cx))
                        .child(measure(m.context.clone())),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(self.render_buttons(ready, cx))
                    .child(measure(m.buttons.clone())),
            );
        div()
            .flex()
            .flex_col()
            .children(note_line)
            .child(bar)
            .into_any_element()
    }

    /// What the bar says beside its buttons (`bar::side`): a note, the key
    /// that sends now, the session's usage, or the keys worth learning.
    fn render_side(&self, side: bar::Side) -> Option<AnyElement> {
        let line = div()
            .flex()
            .items_center()
            .h(px(ui::BUTTON_H))
            .px(crate::ui::sp(6.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle());
        let said = match side {
            bar::Side::Nothing => return None,
            // The one that may be long: it is cut short before it pushes the
            // buttons out.
            bar::Side::Note => {
                return Some(
                    line.min_w_0()
                        .child(div().truncate().child(self.flash.clone()?))
                        .into_any_element(),
                );
            }
            bar::Side::SendNow => line.child(ui::key_hint(
                &["Ctrl", "Enter"],
                t!("composer-hint-send-now"),
            )),
            bar::Side::Usage => line.child(self.frame.usage_line.clone()?),
            bar::Side::Keys => line
                .gap(crate::ui::sp(12.))
                .child(ui::key_hint(&["/"], t!("composer-hint-commands")))
                .child(ui::key_hint(&["@"], t!("composer-hint-files")))
                .child(ui::key_hint(&["!"], t!("composer-hint-prompts"))),
        };
        // Its width, for when the bar has to decide whether it fits.
        Some(
            said.relative()
                .flex_none()
                .child(measure(self.measured.side.clone()))
                .into_any_element(),
        )
    }

    /// "N% context": past half the window in the attention color. For a
    /// Claude Code session on this computer it opens where the context goes.
    fn render_context(&self, gauge: ContextGauge, cx: &mut Context<Self>) -> AnyElement {
        let attention = super::coach::needs_attention(gauge.percent, gauge.used);
        let color: gpui::Hsla = if attention {
            theme::attention().into()
        } else {
            theme::text_subtle()
        };
        let label = t!("composer-context-percent", percent = gauge.percent);
        let base = div()
            .id("composer-context")
            .flex_none()
            .flex()
            .items_center()
            .h(px(ui::BUTTON_H))
            .px(crate::ui::sp(6.))
            .rounded(crate::ui::rad(ui::RADIUS))
            .ty(Type::Caption)
            .text_color(color);
        if !gauge.detail {
            return base
                .tooltip(ui::tip_text(t!("composer-context-claude-only")))
                .child(label)
                .into_any_element();
        }
        ui::labelled(
            base,
            Role::Button,
            t!("composer-context-open-name", label = &*label),
        )
        .cursor_pointer()
        .map(ui::focusable)
        .hover(|s| s.bg(theme::fill_hover()))
        .tooltip(ui::tip_text(t!("composer-context-tip")))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::ContextDialog)))
        .child(label)
        .into_any_element()
    }

    /// One chip for what the next prompt runs with: the agent, its model and
    /// reasoning, what the session is for and its permissions. It opens the
    /// setup menu. A part that changed rises in, so a pick made in the menu
    /// or with Shift+Tab shows where it landed.
    fn render_setup_chip(&self, words: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.frame;
        let agent = f.agent;
        let model = f
            .model_label
            .clone()
            .unwrap_or_else(|| agent.label().into());
        let mut said = vec![match &f.effort_label {
            Some(effort) => format!("{model} {effort}"),
            None => model.clone(),
        }];
        said.extend(f.focus.map(|(focus, _)| focus_label(focus).to_string()));
        said.extend(f.swarm.then(|| t!("composer-setup-swarm").to_string()));
        said.extend(f.permissions.iter().map(|(level, _)| level.clone()));
        let swarm_part = || {
            div()
                .flex_none()
                .child(icon("steering", 12.).text_color(theme::text_subtle()))
                .when(words, |d| d.child(t!("composer-setup-swarm")))
        };
        let part = |id: &'static str, value: u64, el: gpui::Div| {
            ui::motion::enter(
                el.flex().items_center().gap(crate::ui::sp(4.)),
                (id, value as usize),
                ui::motion::From::Below,
                3.,
                ui::motion::FAST,
            )
        };
        ui::labelled(
            div().id("composer-setup"),
            Role::Button,
            t!("composer-setup-name", value = said.join(", ")),
        )
        .map(ui::focusable)
        .flex()
        .min_w_0()
        .max_w(px(SETUP_CHIP_MAX_W))
        .items_center()
        .gap(crate::ui::sp(8.))
        .h(px(ui::CONTROL_H))
        .px(crate::ui::sp(8.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .ty(Type::Caption)
        .text_color(theme::text_muted())
        .cursor_pointer()
        .hover(|s| s.bg(theme::selection_hover()).text_color(theme::content()))
        .child(part(
            "composer-setup-model",
            signature((agent.label(), &model, &f.effort_label, f.fast)),
            div()
                .min_w_0()
                .child(agent.icon(14.))
                .when(f.fast, |d| {
                    d.child(icon("flash", 12.).text_color(theme::text_subtle()))
                })
                .when(words, |d| {
                    d.child(div().flex_none().child(model.clone())).when_some(
                        f.effort_label.clone(),
                        |d, effort| {
                            d.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme::text_subtle())
                                    .child(effort),
                            )
                        },
                    )
                }),
        ))
        .when_some(f.focus, |d, (focus, _)| {
            let label = focus_label(focus);
            d.child(part(
                "composer-setup-focus",
                signature(&label),
                div()
                    .flex_none()
                    .child(icon(focus_icon(focus), 12.).text_color(theme::text_subtle()))
                    .when(words, |d| d.child(label)),
            ))
        })
        .when(f.swarm, |d| {
            d.child(part("composer-setup-swarm", 0, swarm_part()))
        })
        // Turned off, it goes back down the way it rose in.
        .when_some(self.swarm_out, |d, t| {
            let (opacity, offset) = ui::motion::leave_at(t, ui::motion::From::Below, 3.);
            d.child(ui::motion::inert(
                swarm_part()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(4.))
                    .relative()
                    .top(px(offset))
                    .opacity(opacity),
            ))
        })
        .when_some(f.permissions.clone(), |d, (level, risky)| {
            d.child(part(
                "composer-setup-permissions",
                signature(&level),
                div()
                    .flex_none()
                    .child(
                        icon(
                            if risky {
                                "shield-alert"
                            } else {
                                "square-lock02"
                            },
                            12.,
                        )
                        .text_color(if risky {
                            theme::warn().into()
                        } else {
                            theme::text_subtle()
                        }),
                    )
                    .when(words, |d| d.child(level)),
            ))
        })
        .child(
            icon("arrow-down01", 11.)
                .flex_none()
                .text_color(theme::text_faint()),
        )
        .tooltip(ui::tip_text(crate::platform::shortcut_label(&t!(
            "composer-setup-tip"
        ))))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // action: none, opens the chip's own menu where the click was
        .on_click(cx.listener(|_, ev: &gpui::ClickEvent, _, cx| {
            cx.emit(ComposerEvent::SetupMenu(ev.position()))
        }))
    }

    /// The setup chip and the seat. With `words` they say what is picked;
    /// without, where the bar is short of room, they are their icons, and
    /// the chip's tooltip and name say the rest.
    fn render_chips(&self, words: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.frame;
        let row = div()
            .relative()
            .flex()
            // Its own width, whatever room there is: that is what is measured.
            .flex_none()
            // As tall as the buttons, so the chips center on them.
            .min_h(px(ui::BUTTON_H))
            .items_center()
            .gap(crate::ui::sp(4.))
            .child(self.render_setup_chip(words, cx))
            .when_some(f.seat.clone(), |d, seat| {
                d.child(
                    div()
                        .id("composer-seat")
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(4.))
                        .px(crate::ui::sp(6.))
                        .ty(Type::Caption)
                        .text_color(theme::text_subtle())
                        .child(icon("user", 11.).text_color(theme::text_faint()))
                        .when(words, |d| d.child(seat))
                        .tooltip(ui::tip_text(t!("composer-seat-tip"))),
                )
            })
            // Each width is kept while the other is drawn.
            .child(measure(if words {
                self.measured.chips.clone()
            } else {
                self.measured.icons.clone()
            }));
        div().flex().child(row).map(|d| {
            if words {
                // The room that is left; a row wider than it is cut, not
                // wrapped, for the one frame before it folds.
                d.flex_1().min_w_0().overflow_hidden()
            } else {
                // Icons are the least it gets: what is beside it gives way.
                d.flex_none()
            }
        })
    }

    /// Stop, while a turn runs, and Send. Each keeps its place and its
    /// meaning: Send never turns into Stop.
    fn render_buttons(&self, ready: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let radius = ui::nested(ui::RADIUS_XL, 8.);
        let button = |id: &'static str, name: SharedString| {
            ui::labelled(div().id(id), Role::Button, name.clone())
                .tooltip(ui::tip_text(crate::platform::shortcut_label(&name)))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(ui::BUTTON_H))
                .rounded(ui::nested(ui::RADIUS_XL, 8.))
                .cursor_pointer()
                .map(ui::focusable)
                // A click here must not move the caret in the text.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let stop = self.frame.busy.then(|| {
            button("composer-stop", t!("composer-stop"))
                .border_1()
                .border_color(theme::border_strong())
                .child(ui::hover_fill(
                    ui::motion::Fills::hover(theme::fill_hover()),
                    radius,
                ))
                .child(
                    div()
                        .size(px(9.))
                        .rounded(crate::ui::rad(2.))
                        .bg(theme::content()),
                )
                // Back to the text: Stop goes when the turn does, and focus
                // on a button that is gone is focus nowhere.
                // action: none, the shell stops the turn from this event, as its `stop` action does
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.emit(ComposerEvent::Stop);
                    window.focus(&this.focus, cx);
                }))
        });
        let reviews = self.here().notes.iter().any(|n| n.kind == NoteKind::Review);
        let send = match bar::send(self.frame.busy, ready, reviews) {
            // Nothing to send: a mark of where Send is, not a button.
            bar::Button::Off => div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(ui::BUTTON_H))
                .rounded(ui::nested(ui::RADIUS_XL, 8.))
                .bg(theme::fill_selected())
                .child(icon("arrow-up01", 14.).text_color(theme::text_faint()))
                .into_any_element(),
            state => button(
                "composer-send",
                match state {
                    bar::Button::Queue => t!("composer-queue"),
                    bar::Button::Review => t!("composer-send-review"),
                    _ => t!("composer-send"),
                },
            )
            // The text color, as the kit's primary button: it reads on the
            // card in light and dark. Its own background, not a fill drawn
            // over it, which would cover the focus ring.
            .bg(theme::content())
            .hover(|s| s.bg(theme::mix(0.8)))
            // With review comments waiting it says what it sends, in place
            // of a second button for the same thing.
            .when(state == bar::Button::Review, |d| {
                d.w_auto()
                    .gap(crate::ui::sp(6.))
                    .pl(crate::ui::sp(12.))
                    .pr(crate::ui::sp(8.))
                    .child(
                        div()
                            .ty(Type::Label)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::background())
                            .child(t!("composer-notes-submit-review")),
                    )
            })
            .child(icon("arrow-up01", 14.).text_color(theme::background()))
            // Back to the text, for the next message: sent, the draft is
            // empty and this is no longer a button to hold the focus.
            .on_click(cx.listener(|this, _, window, cx| {
                cx.emit(ComposerEvent::Submit { now: false });
                window.focus(&this.focus, cx);
            }))
            .into_any_element(),
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(crate::ui::sp(4.))
            .children(stop)
            .child(send)
    }
}

/// A list over the card: the completion list, or the notes a chip opens. On
/// the menu's surface, under a line that names it and may count its rows.
pub(super) fn list_panel(
    id: &'static str,
    title: SharedString,
    count: Option<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    ui::labelled(div().id(id), Role::List, title.clone())
        .occlude()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(LIST_W))
        .p(crate::ui::sp(4.))
        .rounded(crate::ui::rad(ui::MENU_RADIUS))
        .border_1()
        .border_color(theme::border())
        .bg(theme::dialog())
        .shadow_xl()
        // A press on the list leaves the caret and the focus in the text.
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(4.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(title)
                .children(count),
        )
}
