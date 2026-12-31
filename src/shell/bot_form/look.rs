//! A bot's look: its raccoon in the colors picked, an icon, or an image.

use super::super::bot_look::{Choice, Colors, avatar, color_row, icon_grid, image_part};
use super::*;
use crate::bots::look::{self, Face, Show};
use crate::color_picker::{ColorPicker, PickEvent};

/// The picture's side in the form.
const SIDE: f32 = 112.;

/// A part with a color of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Fur,
    Eyes,
    Icon,
    Background,
}

impl Part {
    fn id(self) -> &'static str {
        match self {
            Part::Fur => "bot-color-fur",
            Part::Eyes => "bot-color-eyes",
            Part::Icon => "bot-color-icon",
            Part::Background => "bot-color-background",
        }
    }

    fn label(self) -> SharedString {
        match self {
            Part::Fur => t!("bots-look-face"),
            Part::Eyes => t!("bots-new-eyes"),
            Part::Icon => t!("bots-look-icon"),
            Part::Background => t!("bots-new-background"),
        }
    }

    fn offered(self) -> &'static [&'static str] {
        match self {
            Part::Fur => &look::FURS,
            Part::Eyes => &look::EYES,
            Part::Icon => &look::ICON_COLORS,
            Part::Background => &look::BACKGROUNDS,
        }
    }

    fn of(self, p: &mut Picture) -> &mut String {
        match self {
            Part::Fur => &mut p.fur,
            Part::Eyes => &mut p.eyes,
            Part::Icon => &mut p.icon_color,
            Part::Background => &mut p.background,
        }
    }
}

/// The color picker, open on a part.
pub(super) struct Picking {
    part: Part,
    picker: Entity<ColorPicker>,
    _sub: Subscription,
}

/// `new` with the look and what the other looks have as in `now`.
pub(super) fn only_raccoon(now: &Picture, new: Picture) -> Picture {
    Picture {
        face: new.face,
        fur: new.fur,
        eyes: new.eyes,
        background: new.background,
        ..now.clone()
    }
}

impl BotForm {
    fn shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffles += 1;
        let new = Picture::shuffled(&format!("{}#{}", self.name_text(cx), self.shuffles));
        self.picking = None;
        self.picture = match self.picture.show {
            Show::Icon => Picture {
                icon: new.icon,
                icon_color: new.icon_color,
                background: new.background,
                ..self.picture.clone()
            },
            _ => only_raccoon(&self.picture, new),
        };
        self.picked = true;
        cx.notify();
    }

    fn show(&mut self, show: Show, cx: &mut Context<Self>) {
        self.picture.show = show;
        self.picking = None;
        cx.notify();
    }

    /// The image chosen is in, or could not be read.
    fn take_image(&mut self, kept: Result<String, String>, cx: &mut Context<Self>) {
        self.image_failed = kept.is_err();
        if let Ok(name) = kept {
            self.picture.image = Some(name);
            self.show(Show::Image, cx);
        }
        cx.notify();
    }

    fn set_color(&mut self, part: Part, color: String, cx: &mut Context<Self>) {
        *part.of(&mut self.picture) = color;
        self.picked = true;
        cx.notify();
    }

    fn open_picker(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking.take().is_some_and(|p| p.part == part) {
            cx.notify();
            return;
        }
        let now = part.of(&mut self.picture).clone();
        let picker = cx.new(|cx| ColorPicker::new(&now, window, cx));
        let sub = cx.subscribe_in(&picker, window, move |this, _, ev, window, cx| match ev {
            PickEvent::Changed(color) => this.set_color(part, color.clone(), cx),
            PickEvent::Done => this.close_picker(window, cx),
            PickEvent::Left => {
                this.picking = None;
                cx.notify();
            }
            PickEvent::Undone(was) => {
                this.set_color(part, was.clone(), cx);
                this.close_picker(window, cx);
            }
        });
        self.picking = Some(Picking {
            part,
            picker,
            _sub: sub,
        });
        cx.notify();
    }

    fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picking = None;
        window.focus(&self.first, cx);
        cx.notify();
    }

    fn render_colors(&self, part: Part, cx: &mut Context<Self>) -> gpui::Div {
        let mut picture = self.picture.clone();
        let picker = self.picking.as_ref().filter(|p| p.part == part);
        let row = Colors {
            id: part.id(),
            label: part.label(),
            gray: false,
            offered: part.offered(),
            now: Some(part.of(&mut picture)),
            picker: picker.map(|p| p.picker.clone()),
        };
        let pick = move |this: &mut Self,
                         c: Choice,
                         window: &mut Window,
                         cx: &mut Context<Self>| {
            match c {
                Choice::Color(c) => {
                    this.picking = None;
                    this.set_color(part, c.unwrap_or_default().to_string(), cx);
                }
                Choice::Other => this.open_picker(part, window, cx),
            }
        };
        color_row(row, pick, cx)
    }

    /// The picture as it will be, with Shuffle under it.
    fn render_shown(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_start()
            .gap(ui::sp(8.))
            .child(avatar(&self.picture, SIDE))
            .child(
                ui::button_with(
                    "bot-shuffle",
                    Some("refresh01"),
                    t!("bots-new-shuffle"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, picks a look in this dialog.
                .on_click(cx.listener(|this, _, _, cx| this.shuffle(cx))),
            )
    }

    fn render_face(&self, face: Face, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.picture.face == face;
        let label = match face {
            Face::Classic => t!("bots-look-classic"),
            Face::Tech => t!("bots-look-tech"),
        };
        let shown = Picture {
            face,
            show: Show::Raccoon,
            ..self.picture.clone()
        };
        div()
            .id(("bot-face", face as usize))
            .map(|d| ui::labelled(d, gpui::Role::RadioButton, label.clone()))
            .aria_toggled(ui::toggled(on))
            .map(ui::focusable)
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .p(ui::sp(6.))
            .pr(ui::sp(16.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .cursor_pointer()
            .ty(Type::Body)
            .map(|d| match on {
                true => d.border_color(theme::content()),
                false => d
                    .border_color(theme::border())
                    .text_color(theme::text_muted())
                    .hover(|d| d.bg(theme::fill_hover())),
            })
            .child(avatar(&shown, 40.))
            .child(label)
            // action: none, picks a face in this dialog.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.picture.face = face;
                this.picked = true;
                cx.notify();
            }))
    }

    /// The rows of a drawn look, and a word when it is lost on its background.
    fn beside(&self, first: AnyElement, parts: &[Part], cx: &mut Context<Self>) -> gpui::Div {
        let mut col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ui::sp(8.))
            .child(div().pb(ui::sp(4.)).child(first));
        for part in parts {
            col = col.child(self.render_colors(*part, cx));
        }
        if self.picture.is_lost() {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .pt(ui::sp(4.))
                    .child(small(t!("bots-look-lost"), theme::attention().into()))
                    .child(quiet(t!("bots-look-lost-line"))),
            );
        }
        div()
            .flex()
            .gap(ui::sp(16.))
            .child(self.render_shown(cx))
            .child(col)
    }

    fn render_raccoon(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut faces = div().flex().gap(ui::sp(8.));
        for face in Face::ALL {
            faces = faces.child(self.render_face(face, cx));
        }
        let parts = [Part::Fur, Part::Eyes, Part::Background];
        self.beside(faces.into_any_element(), &parts, cx)
    }

    fn render_icon(&self, cx: &mut Context<Self>) -> gpui::Div {
        let pick = |this: &mut Self, name: &'static str, cx: &mut Context<Self>| {
            this.picture.icon = name.into();
            cx.notify();
        };
        let grid = icon_grid(&look::ICONS, Some(self.picture.icon()), pick, cx);
        let parts = [Part::Icon, Part::Background];
        self.beside(grid.into_any_element(), &parts, cx)
    }

    fn render_image(&self, cx: &mut Context<Self>) -> AnyElement {
        let has = self.picture.image.is_some();
        let shown = has.then(|| avatar(&self.picture, SIDE));
        image_part(shown, SIDE, self.image_failed, Self::take_image, cx).into_any_element()
    }

    pub(super) fn render_look(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut kinds = ui::segmented();
        for (i, (show, label)) in [
            (Show::Raccoon, t!("bots-look-raccoon")),
            (Show::Icon, t!("bots-look-icon")),
            (Show::Image, t!("bots-look-image")),
        ]
        .into_iter()
        .enumerate()
        {
            kinds = kinds.child(
                ui::segment(("bot-form-look", i), None, label, self.picture.show == show)
                    // action: none, a choice in this dialog.
                    .on_click(cx.listener(move |this, _, _, cx| this.show(show, cx))),
            );
        }
        let shown = match self.picture.show {
            Show::Raccoon => self.render_raccoon(cx).into_any_element(),
            Show::Icon => self.render_icon(cx).into_any_element(),
            Show::Image => self.render_image(cx),
        };
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(quiet(t!("bots-look")))
                    .child(kinds),
            )
            .child(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_raccoon_leaves_the_other_looks_alone() {
        let now = Picture {
            show: Show::Icon,
            icon: "star".into(),
            image: Some("ab.png".into()),
            ..Picture::default()
        };
        let new = Picture::shuffled("x");
        let p = only_raccoon(&now, new.clone());
        assert_eq!((p.fur, p.background), (new.fur, new.background));
        assert_eq!((p.show, p.icon.as_str()), (Show::Icon, "star"));
        assert_eq!(p.image, now.image);
    }
}
