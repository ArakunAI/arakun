//! What waits with a draft, as one tray above the text: pictures as
//! pictures, everything else as the same chip with a cross.

use gpui::{ObjectFit, Role, StyledImage as _, img};

use super::*;
use crate::agent::notes::NoteKind;
use crate::t;
use crate::ui::Type;

/// How tall the tray gets before it scrolls: a row of pictures and two of chips.
const TRAY_MAX_H: f32 = 128.;
const PICTURE: f32 = 48.;
const CHIP_MAX_W: f32 = 260.;

/// One thing in the tray. A number indexes the draft's own list of that kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Waiting {
    Picture(usize),
    File(usize),
    Paste(usize),
    /// Another session's conversation, dropped on the composer.
    Session(usize),
    /// Every note of one kind as one chip, and how many there are.
    Notes(NoteKind, usize),
}

/// The tray's order: pictures, files, pastes, dropped sessions, then the
/// notes by kind. A long review is one chip, not a wall of them.
pub(super) fn items(draft: &EnvDraft) -> Vec<Waiting> {
    let picture = |p: &PathBuf| crate::agent::attach::mime_type(p).is_some();
    let files = || draft.files.iter().enumerate();
    let mut out: Vec<Waiting> = files()
        .filter(|(_, p)| picture(p))
        .map(|(i, _)| Waiting::Picture(i))
        .collect();
    out.extend(
        files()
            .filter(|(_, p)| !picture(p))
            .map(|(i, _)| Waiting::File(i)),
    );
    out.extend((0..draft.pastes.len()).map(Waiting::Paste));
    out.extend((0..draft.attached.len()).map(Waiting::Session));
    for kind in [NoteKind::Annotation, NoteKind::Review] {
        let count = draft.notes.iter().filter(|n| n.kind == kind).count();
        if count > 0 {
            out.push(Waiting::Notes(kind, count));
        }
    }
    out
}

/// "3 review comments": what the chip of a kind of note says.
fn notes_label(kind: NoteKind, count: usize) -> SharedString {
    match kind {
        NoteKind::Annotation => t!("composer-notes-annotations", count = count),
        NoteKind::Review => t!("composer-notes-reviews", count = count),
    }
}

fn note_icon(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Annotation => "note01",
        NoteKind::Review => "comment-add01",
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// A chip of the tray: an icon, a name and, fainter, a size. Its cross comes
/// after it, from `cross`.
fn waiting_chip(
    id: impl Into<gpui::ElementId>,
    icon_name: &str,
    name: impl Into<SharedString>,
    detail: Option<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(6.))
        .h(px(ui::BUTTON_H))
        .max_w(px(CHIP_MAX_W))
        .pl(crate::ui::sp(8.))
        .pr(crate::ui::sp(4.))
        .rounded(crate::ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border())
        .bg(theme::fill_hover())
        .ty(Type::Caption)
        .child(
            icon(icon_name, 12.)
                .flex_none()
                .text_color(theme::text_subtle()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(theme::text_muted())
                .child(name.into()),
        )
        .when_some(detail, |d, detail| {
            d.child(
                div()
                    .flex_none()
                    .text_color(theme::text_subtle())
                    .child(detail),
            )
        })
}

/// A chip that does something when pressed: a button with a name that Tab
/// reaches.
fn pressable(chip: gpui::Stateful<gpui::Div>, name: SharedString) -> gpui::Stateful<gpui::Div> {
    ui::labelled(chip, Role::Button, name)
        .cursor_pointer()
        .map(ui::focusable)
        .hover(|s| s.border_color(theme::border_strong()))
}

/// The cross that takes a waiting thing out of the draft. Always there, so
/// the keyboard reaches it; `what` is the thing's name. Its click puts the
/// focus back in the text: the cross goes with what it removed, and focus on
/// something that is gone is focus nowhere.
fn cross(id: impl Into<gpui::ElementId>, what: &str) -> gpui::Stateful<gpui::Div> {
    bare_cross(id, what, theme::text_subtle()).hover(|s| s.bg(theme::fill_selected()))
}

/// `cross` without its hover and in the color `ink`, for one that sits on a
/// picture (gpui takes one hover style per element).
fn bare_cross(
    id: impl Into<gpui::ElementId>,
    what: &str,
    ink: gpui::Hsla,
) -> gpui::Stateful<gpui::Div> {
    let name = t!("composer-attachment-remove", name = what);
    ui::labelled(div().id(id), Role::Button, name.clone())
        .tooltip(ui::tip_text(name))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.))
        .rounded(crate::ui::rad(ui::RADIUS_SM))
        .cursor_pointer()
        .map(ui::focusable)
        .child(icon("cancel01", 11.).text_color(ink))
}

impl Composer {
    /// Takes every note of `kind` out of the draft.
    fn remove_notes(&mut self, kind: NoteKind, cx: &mut Context<Self>) {
        self.here_mut().notes.retain(|n| n.kind != kind);
        cx.emit(ComposerEvent::NotesChanged(self.frame.env.clone()));
        cx.notify();
    }

    /// The tray: everything that goes with the draft, in one wrapping row.
    pub(super) fn render_tray(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let draft = self.here();
        let items = items(draft);
        if items.is_empty() {
            return None;
        }
        let has_notes = !draft.notes.is_empty();
        Some(
            ui::labelled(
                div().id("composer-tray"),
                Role::List,
                t!("composer-tray-name"),
            )
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(6.))
            .px(crate::ui::sp(12.))
            .pt(crate::ui::sp(12.))
            .max_h(px(TRAY_MAX_H))
            .overflow_y_scroll()
            .children(items.into_iter().map(|w| self.render_waiting(w, cx)))
            .when(has_notes, |d| {
                d.child(div().flex_1()).child(
                    ui::labelled(
                        div().id("notes-clear"),
                        Role::Button,
                        t!("composer-notes-clear"),
                    )
                    .flex_none()
                    .px(crate::ui::sp(4.))
                    .rounded(crate::ui::rad(ui::RADIUS_SM))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .cursor_pointer()
                    .map(ui::focusable)
                    .hover(|s| s.text_color(theme::text_muted()))
                    .child(t!("composer-notes-clear"))
                    // action: none, empties the notes of this composer's draft
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus, cx);
                        this.clear_notes(cx);
                    })),
                )
            })
            .into_any_element(),
        )
    }

    fn render_waiting(&self, waiting: Waiting, cx: &mut Context<Self>) -> AnyElement {
        let draft = self.here();
        match waiting {
            Waiting::Picture(i) => {
                let path = draft.files[i].clone();
                let name = file_name(&path);
                let open = path.clone();
                ui::labelled(
                    div().id(("composer-picture", i)),
                    Role::Button,
                    t!("composer-attachment-open", name = &name),
                )
                .relative()
                .flex_none()
                .size(px(PICTURE))
                .rounded(crate::ui::rad(ui::RADIUS_LG))
                .overflow_hidden()
                .border_1()
                .border_color(theme::border_strong())
                .bg(theme::fill_hover())
                .cursor_pointer()
                .map(ui::focusable)
                .child(
                    img(path)
                        .size_full()
                        // gpui clips to the box, not to its corners.
                        .rounded(ui::nested(ui::RADIUS_LG, 1.))
                        .object_fit(ObjectFit::Cover)
                        .with_fallback(|| {
                            icon("image01", 16.)
                                .text_color(theme::text_subtle())
                                .into_any_element()
                        }),
                )
                // action: none, opens a file of this composer's draft beside it
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ComposerEvent::OpenAttachment(open.clone()))
                }))
                .child(
                    // Over the picture's corner, white on a dark disc
                    // whatever the theme: a picture can be any color.
                    bare_cross(("composer-picture-remove", i), &name, gpui::white())
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(16.))
                        .rounded_full()
                        .bg(gpui::black().opacity(0.65))
                        .hover(|s| s.bg(gpui::black().opacity(0.85)))
                        // action: none, takes a file out of this composer's draft
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            this.remove_file(i, cx);
                        })),
                )
                .into_any_element()
            }
            Waiting::File(i) => {
                let path = draft.files[i].clone();
                let name = file_name(&path);
                let open = path.clone();
                pressable(
                    waiting_chip(
                        ("composer-file", i),
                        super::paste::file_icon(&path),
                        name.clone(),
                        None,
                    ),
                    t!("composer-attachment-open", name = &name),
                )
                // action: none, opens a file of this composer's draft beside it
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ComposerEvent::OpenAttachment(open.clone()))
                }))
                .child(
                    cross(("composer-file-remove", i), &name)
                        // action: none, takes a file out of this composer's draft
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            this.remove_file(i, cx);
                        })),
                )
                .into_any_element()
            }
            Waiting::Paste(i) => {
                let paste = &draft.pastes[i];
                let name = t!("composer-paste-title");
                waiting_chip(
                    ("paste-chip", i),
                    "file01",
                    name.clone(),
                    Some(t!(
                        "composer-paste-size",
                        lines = paste.lines,
                        chars = format!("{:.1}", paste.chars as f32 / 1000.)
                    )),
                )
                .child(
                    cross(("paste-remove", i), &name)
                        // action: none, takes a paste out of this composer's draft
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            let pastes = &mut this.here_mut().pastes;
                            if i < pastes.len() {
                                pastes.remove(i);
                            }
                            cx.notify();
                        })),
                )
                .into_any_element()
            }
            Waiting::Session(i) => {
                let session = &draft.attached[i];
                waiting_chip(
                    ("context-chip", i),
                    "chatting01",
                    session.title.clone(),
                    Some(format!("{:.1}k", session.block.len() as f32 / 1000.).into()),
                )
                .child(
                    cross(("context-remove", i), &session.title)
                        // action: none, takes a dropped session out of this composer's draft
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            let list = &mut this.here_mut().attached;
                            if i < list.len() {
                                list.remove(i);
                            }
                            cx.notify();
                        })),
                )
                .into_any_element()
            }
            Waiting::Notes(kind, count) => {
                let label = notes_label(kind, count);
                pressable(
                    waiting_chip(
                        ("notes-chip", kind as usize),
                        note_icon(kind),
                        label.clone(),
                        None,
                    ),
                    label.clone(),
                )
                .aria_expanded(self.notes_open == Some(kind))
                // action: none, opens the list of this composer's own notes
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    // One list over the card at a time.
                    this.close_completion();
                    this.notes_open = Some(kind);
                    cx.notify();
                }))
                .child(
                    cross(("notes-remove", kind as usize), &label)
                        // action: none, takes the notes out of this composer's draft
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            this.remove_notes(kind, cx);
                        })),
                )
                .into_any_element()
            }
        }
    }

    /// The notes of one kind, each with its cross: what a notes chip opens,
    /// over the card as the completion list is.
    pub(super) fn render_notes_list(
        &self,
        kind: NoteKind,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let notes = &self.here().notes;
        let count = notes.iter().filter(|n| n.kind == kind).count();
        let rows = notes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind == kind)
            .map(|(i, note)| {
                let label = note.label();
                div()
                    .id(("note-row", i))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .h(px(ui::MENU_ROW_H))
                    .pl(crate::ui::sp(8.))
                    .pr(crate::ui::sp(4.))
                    .rounded(ui::menu_row_radius())
                    .ty(Type::Body)
                    .text_color(theme::text_muted())
                    .child(
                        icon(note_icon(kind), 14.)
                            .flex_none()
                            .text_color(theme::text_subtle()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .child(
                        cross(("note-remove", i), &label)
                            // action: none, takes a note out of this composer's draft
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                window.focus(&this.focus, cx);
                                this.remove_note(i, cx);
                            })),
                    )
            })
            .collect::<Vec<_>>();
        super::view::list_panel("notes-list", notes_label(kind, count), None)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.notes_open = None;
                cx.notify();
            }))
            .child(
                div()
                    .id("notes-rows")
                    .flex()
                    .flex_col()
                    .max_h(px(
                        ui::MENU_ROW_H * super::completion::COMPLETION_ROWS as f32
                    ))
                    .overflow_y_scroll()
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::notes::ChatNote;

    fn note(kind: NoteKind) -> ChatNote {
        ChatNote {
            kind,
            quote: "let ms = 100;".into(),
            note: "use the header".into(),
            path: None,
            lines: None,
            mark: None,
        }
    }

    #[test]
    fn the_tray_orders_what_waits_and_folds_the_notes_by_kind() {
        let mut draft = EnvDraft {
            files: ["spec.pdf", "a.png", "notes.txt", "b.jpg"]
                .map(PathBuf::from)
                .to_vec(),
            ..Default::default()
        };
        draft.pastes.push(paste::Paste::new("one\ntwo\n".into()));
        draft.attached.push(drag::AttachedContext {
            title: "Billing page".into(),
            block: "<context/>".into(),
        });
        draft.notes = vec![
            note(NoteKind::Review),
            note(NoteKind::Annotation),
            note(NoteKind::Review),
        ];
        assert_eq!(
            items(&draft),
            [
                // Pictures first, by their place in the draft's files.
                Waiting::Picture(1),
                Waiting::Picture(3),
                Waiting::File(0),
                Waiting::File(2),
                Waiting::Paste(0),
                Waiting::Session(0),
                Waiting::Notes(NoteKind::Annotation, 1),
                Waiting::Notes(NoteKind::Review, 2),
            ]
        );
    }

    #[test]
    fn an_empty_draft_has_no_tray() {
        assert!(items(&EnvDraft::default()).is_empty());
    }
}
