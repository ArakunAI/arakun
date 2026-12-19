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

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let here = self.here();
        let ready = !here.text.bare().trim().is_empty() || here.has_extras();
        // The list over the card: open, or fading out for a moment after it
        // closed (gpui drops an element the frame it leaves the tree).
        let gone = self
            .completion_leaving
            .track(self.completion.as_ref(), window);
        let completion = match (&self.completion, gone) {
            (Some(open), _) => Some(
                ui::motion::rise(
                    self.render_completion(open, cx),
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
                    self.render_completion(&closed, cx)
                        .opacity(opacity)
                        .mb(px(-offset)),
                ))
            }
            (None, None) => None,
        };
        let images = self.render_file_row(cx);
        let pastes = self.render_paste_row(cx);
        let notes = self.render_note_row(cx);
        let context = self.render_context_row(cx);
        let limits = self.render_limits(cx);
        let secret = self.render_secret_notice(cx);
        let cold = self.render_cold_notice(cx);
        let text = self.render_text(focused, cx);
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
            .children(images)
            .children(pastes)
            .children(notes)
            .children(context)
            .children(limits)
            .children(secret)
            .children(cold)
            .child(text)
            .child(bar)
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
    /// The large pastes waiting, as chips with a cross.
    fn render_paste_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pastes = &self.here().pastes;
        if pastes.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(crate::ui::sp(6.))
                .px(crate::ui::sp(12.))
                .pt(crate::ui::sp(10.))
                .children(pastes.iter().enumerate().map(|(i, p)| {
                    div()
                        .id(("paste-chip", i))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(26.))
                        .pl(crate::ui::sp(8.))
                        .pr(crate::ui::sp(4.))
                        .rounded(crate::ui::rad(8.))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::fill_hover())
                        .ty(Type::Caption)
                        .child(icon("file01", 12.).text_color(theme::text_subtle()))
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(t!("composer-paste-title")),
                        )
                        .child(div().text_color(theme::text_subtle()).child(t!(
                            "composer-paste-size",
                            lines = p.lines,
                            chars = format!("{:.1}", p.chars as f32 / 1000.)
                        )))
                        .child(
                            div()
                                .id(("paste-remove", i))
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(crate::ui::rad(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::fill_selected()))
                                .child(icon("cancel01", 11.).text_color(theme::text_subtle()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let pastes = &mut this.here_mut().pastes;
                                    if i < pastes.len() {
                                        pastes.remove(i);
                                    }
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    /// The annotations and review comments waiting, with "Submit review".
    fn render_note_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notes = Some(&self.here().notes).filter(|v| !v.is_empty())?;
        let annotations = notes
            .iter()
            .filter(|n| n.kind == NoteKind::Annotation)
            .count();
        let reviews = notes.len() - annotations;
        let mut summary = Vec::new();
        if annotations > 0 {
            summary.push(t!("composer-notes-annotations", count = annotations).to_string());
        }
        if reviews > 0 {
            summary.push(t!("composer-notes-reviews", count = reviews).to_string());
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(6.))
                .px(crate::ui::sp(12.))
                .pt(crate::ui::sp(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(crate::ui::sp(4.))
                                .h(px(20.))
                                .px(crate::ui::sp(8.))
                                .rounded_full()
                                .bg(crate::agent::mark_color().opacity(0.14))
                                .ty(Type::Caption)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(crate::agent::mark_color())
                                .child(
                                    icon("comment01", 11.).text_color(crate::agent::mark_color()),
                                )
                                .child(summary.join(" · ")),
                        )
                        .child(div().flex_1())
                        .when(reviews > 0, |d| {
                            d.child(
                                div()
                                    .id("submit-review")
                                    .flex()
                                    .items_center()
                                    .gap(crate::ui::sp(6.))
                                    .h(px(24.))
                                    .px(crate::ui::sp(8.))
                                    .rounded(crate::ui::rad(8.))
                                    .cursor_pointer()
                                    .bg(theme::content())
                                    .text_color(theme::background())
                                    .ty(Type::Caption)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t!("composer-notes-submit-review"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.emit(ComposerEvent::Submit { now: false });
                                    })),
                            )
                        })
                        .child(
                            div()
                                .id("notes-clear")
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme::text_muted()))
                                .child(t!("composer-notes-clear"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.clear_notes(cx);
                                })),
                        ),
                )
                .child(div().flex().flex_wrap().gap(crate::ui::sp(6.)).children(
                    notes.iter().enumerate().map(|(i, n)| {
                        let review = n.kind == NoteKind::Review;
                        div()
                            .id(("note-chip", i))
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .h(px(26.))
                            .max_w(px(320.))
                            .pl(crate::ui::sp(8.))
                            .pr(crate::ui::sp(4.))
                            .rounded(crate::ui::rad(8.))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::fill_hover())
                            .ty(Type::Label)
                            .child(
                                icon(if review { "comment-add01" } else { "note01" }, 12.)
                                    .text_color(theme::text_subtle()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme::text_muted())
                                    .child(n.label()),
                            )
                            .child(
                                div()
                                    .id(("note-remove", i))
                                    .flex_none()
                                    .size(px(18.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(crate::ui::rad(4.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::fill_selected()))
                                    .child(icon("cancel01", 11.).text_color(theme::text_subtle()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.remove_note(i, cx);
                                    })),
                            )
                    }),
                ))
                .into_any_element(),
        )
    }

    /// The other sessions' conversations dropped on the composer.
    fn render_context_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = Some(&self.here().attached).filter(|v| !v.is_empty())?;
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(crate::ui::sp(6.))
                .px(crate::ui::sp(12.))
                .pt(crate::ui::sp(10.))
                .children(list.iter().enumerate().map(|(i, c)| {
                    div()
                        .id(("context-chip", i))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .h(px(26.))
                        .max_w(px(320.))
                        .pl(crate::ui::sp(8.))
                        .pr(crate::ui::sp(4.))
                        .rounded(crate::ui::rad(8.))
                        .border_1()
                        .border_color(theme::active().opacity(0.3))
                        .bg(theme::active().opacity(0.08))
                        .ty(Type::Label)
                        .child(icon("chatting01", 12.).text_color(theme::active()))
                        .child(
                            div()
                                .text_color(theme::text_subtle())
                                .child(t!("composer-context-chip")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(theme::text_muted())
                                .child(c.title.clone()),
                        )
                        .child(
                            div()
                                .text_color(theme::text_subtle())
                                .child(format!("{:.1}k", c.block.len() as f32 / 1000.)),
                        )
                        .child(
                            div()
                                .id(("context-remove", i))
                                .flex_none()
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(crate::ui::rad(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::fill_selected()))
                                .child(icon("cancel01", 11.).text_color(theme::text_subtle()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let list = &mut this.here_mut().attached;
                                    if i < list.len() {
                                        list.remove(i);
                                    }
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
    }

    /// The completion list: what it holds and how many match, its rows or
    /// why it has none, and the keys that work in it.
    fn render_completion(
        &self,
        comp: &Completion,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let title = match comp.kind {
            Kind::Files => t!("composer-list-files"),
            Kind::Commands => t!("composer-list-commands"),
            Kind::Prompts => t!("composer-list-prompts"),
        };
        let rows = comp.items.iter().enumerate().map(|(i, item)| {
            let selected = i == comp.selected;
            let name = StyledText::new(item.label.clone()).with_highlights(
                item.matched.clone().map(|range| {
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
                    None if comp.kind == Kind::Prompts => d.child(div().flex_none().w(px(14.))),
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
                            if comp.kind == Kind::Files {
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
        });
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
        ui::labelled(div().id("completion"), Role::ListBox, title.clone())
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
                    .when(comp.total > 0, |d| d.child(comp.total.to_string())),
            )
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
                    div()
                        .id("completion-rows")
                        .flex()
                        .flex_col()
                        .max_h(px(ui::MENU_ROW_H * completion::COMPLETION_ROWS as f32))
                        .overflow_y_scroll()
                        .track_scroll(&self.completion_scroll)
                        .children(rows),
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
    fn render_text(&self, focused: bool, cx: &mut Context<Self>) -> AnyElement {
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
                .child(placeholder(self.frame.agent, self.frame.busy))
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
        div()
            .id("composer-text")
            .relative()
            .px(crate::ui::sp(12.))
            .pt(crate::ui::sp(if home { 12. } else { COMPOSER_PAD }))
            .pb(crate::ui::sp(if home { 16. } else { COMPOSER_PAD }))
            // Typed text at the size of the replies it answers.
            .text_size(px(crate::agent::markdown::MdStyle::reply().size))
            .line_height(px(22.))
            .max_h(px(160.))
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
            )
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
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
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
    /// send buttons. `ready` is whether there is anything to send.
    fn render_bar(&self, ready: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            // With the chips wrapped, + and send sit on their last line.
            .items_end()
            .gap(crate::ui::sp(4.))
            .px(crate::ui::sp(8.))
            .pb(crate::ui::sp(8.))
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
            .child(self.render_chips(cx))
            .children(self.render_side(ready))
            .when_some(self.frame.context.clone(), |d, gauge| {
                d.child(self.render_context(gauge, cx))
            })
            .child(self.render_buttons(ready, cx))
            .into_any_element()
    }

    /// What the bar says beside its buttons (`bar::side`): a note, the key
    /// that sends now, the session's usage, or the keys worth learning.
    fn render_side(&self, ready: bool) -> Option<AnyElement> {
        let side = bar::side(
            self.flash.is_some(),
            self.frame.busy,
            ready,
            self.here().text.bare().is_empty(),
            self.frame.usage_line.is_some(),
        );
        let line = div()
            .flex()
            .items_center()
            .h(px(ui::BUTTON_H))
            .px(crate::ui::sp(6.))
            .ty(Type::Caption)
            .text_color(theme::text_subtle());
        let el = match side {
            bar::Side::Nothing => return None,
            // The one that may be long: it gives up room before the chips do.
            bar::Side::Note => line
                .min_w_0()
                .child(div().truncate().child(self.flash.clone()?)),
            bar::Side::SendNow => line.flex_none().child(ui::key_hint(
                &["Ctrl", "Enter"],
                t!("composer-hint-send-now"),
            )),
            bar::Side::Usage => line.flex_none().child(self.frame.usage_line.clone()?),
            bar::Side::Keys => line
                .flex_none()
                .gap(crate::ui::sp(12.))
                .child(ui::key_hint(&["/"], t!("composer-hint-commands")))
                .child(ui::key_hint(&["@"], t!("composer-hint-files")))
                .child(ui::key_hint(&["!"], t!("composer-hint-prompts"))),
        };
        Some(el.into_any_element())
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

    /// The agent, model and reasoning chip, the seat and the permissions
    /// chip. Narrow panes wrap them onto a second line rather than push the
    /// send button out of the composer.
    fn render_chips(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.frame;
        let agent = f.agent;
        let fast = f.fast;
        div()
            .flex()
            .flex_1()
            .min_w_0()
            // As tall as the buttons, so one line of chips centers on them.
            .min_h(px(ui::BUTTON_H))
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(4.))
            .child(
                // One chip for the agent, its model and reasoning.
                chip(
                    "composer-model",
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(3.))
                            .child(agent.icon(14.))
                            .when(fast, |d| {
                                d.child(icon("flash", 12.).text_color(theme::text_subtle()))
                            })
                            .into_any_element(),
                    ),
                    f.model_label
                        .clone()
                        .unwrap_or_else(|| agent.label().into()),
                    f.effort_label.clone(),
                    true,
                )
                .map(|d| {
                    let value = match (&f.model_label, &f.effort_label) {
                        (Some(model), Some(effort)) => format!("{model} {effort}"),
                        (Some(model), None) => model.clone(),
                        (None, _) => agent.label().to_string(),
                    };
                    named(d, t!("composer-model-name", value = value))
                })
                .tooltip(ui::tip_text(t!("composer-model-tip")))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|_, ev: &gpui::ClickEvent, _, cx| {
                    cx.emit(ComposerEvent::ModelMenu(ev.position()))
                })),
            )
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
                        .child(seat)
                        .tooltip(ui::tip_text(t!("composer-seat-tip"))),
                )
            })
            .when_some(f.focus, |d, (focus, pick)| {
                let chip = chip(
                    "composer-focus",
                    Some(
                        icon(focus_icon(focus), 12.)
                            .text_color(theme::text_subtle())
                            .into_any_element(),
                    ),
                    focus_label(focus).to_string(),
                    None,
                    pick,
                )
                .tooltip(ui::tip_text(t!("composer-focus-tip")));
                let label = focus_label(focus);
                d.child(if pick {
                    named(chip, t!("composer-focus-name", value = &*label))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        // action: none, opens the chip's own menu where the click was
                        .on_click(cx.listener(|_, ev: &gpui::ClickEvent, _, cx| {
                            cx.emit(ComposerEvent::FocusMenu(ev.position()))
                        }))
                } else {
                    chip
                })
            })
            .when_some(f.permissions.clone(), |d, (label, risky)| {
                let name = t!("composer-permissions-name", value = &*label);
                d.child(
                    chip(
                        "composer-permissions",
                        Some(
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
                            })
                            .into_any_element(),
                        ),
                        label,
                        None,
                        true,
                    )
                    .map(|d| named(d, name))
                    .tooltip(ui::tip_text(crate::platform::shortcut_label(&t!(
                        "composer-permissions-tip"
                    ))))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(
                        |_, ev: &gpui::ClickEvent, _, cx| {
                            cx.emit(ComposerEvent::PermissionMenu(ev.position()))
                        },
                    )),
                )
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
        let send = match bar::send(self.frame.busy, ready) {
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
                if state == bar::Button::Queue {
                    t!("composer-queue")
                } else {
                    t!("composer-send")
                },
            )
            // The text color, as the kit's primary button: it reads on the
            // card in light and dark. Its own background, not a fill drawn
            // over it, which would cover the focus ring.
            .bg(theme::content())
            .hover(|s| s.bg(theme::mix(0.8)))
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

/// A chip of the bar as a button with a name that Tab reaches. The name is
/// what it sets and its value, since a chip's own text is not read out.
fn named(chip: gpui::Stateful<gpui::Div>, name: SharedString) -> gpui::Stateful<gpui::Div> {
    ui::labelled(chip, Role::Button, name).map(ui::focusable)
}
