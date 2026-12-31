//! How a bot, a group and a folder are drawn, and what their forms share to
//! change it: the icons, the swatches and the picker for any other color.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, ExternalPaths, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Window, div, px,
};

use crate::bots::look::{self, Badge, BadgeShow, Picture, Show};
use crate::bots::{picture, store};
use crate::color_picker::ColorPicker;
use crate::mascot::INK;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

/// `#rrggbb` as a color; anything else is `fallback`.
pub(super) fn hex(color: &str, fallback: Hsla) -> Hsla {
    look::parse_color(color).map_or(fallback, ui::rgb_color)
}

/// A background this bright takes ink, not white.
const BRIGHT: f32 = 0.42;

/// What reads on `color`: white, or ink on a bright one.
pub(super) fn on_color(color: &str) -> Hsla {
    match look::parse_color(color) {
        Some(c) if look::brightness(c) > BRIGHT => gpui::rgb(INK).into(),
        _ => gpui::white(),
    }
}

fn corner(side: f32) -> f32 {
    (side * 0.28).round()
}

fn tile(side: f32, background: Hsla) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(ui::rad(corner(side)))
        .bg(background)
}

fn image(file: PathBuf, side: f32, instead: impl Fn() -> AnyElement + 'static) -> AnyElement {
    gpui::img(file)
        .size(px(side))
        .flex_none()
        .rounded(ui::rad(corner(side)))
        .object_fit(gpui::ObjectFit::Cover)
        .with_fallback(instead)
        .into_any_element()
}

/// The bot's picture: its image, its icon, or its raccoon.
pub(super) fn avatar(picture: &Picture, side: f32) -> AnyElement {
    let Some(file) = picture::file(&store::root(), picture) else {
        return drawn(picture, side).into_any_element();
    };
    let picture = picture.clone();
    image(file, side, move || drawn(&picture, side).into_any_element())
}

fn drawn(picture: &Picture, side: f32) -> gpui::Div {
    let tile = tile(side, hex(&picture.background, theme::fill_hover()));
    if picture.show == Show::Icon {
        let color = hex(&picture.icon_color, gpui::white());
        return tile.child(icon(picture.icon(), (side * 0.56).round()).text_color(color));
    }
    tile.child(crate::mascot::face(
        picture.face,
        hex(&picture.fur, theme::content()),
        hex(&picture.eyes, theme::accent_on_ink()),
        (side * 0.82).round(),
    ))
}

/// The bot's picture without its background, for a ground of its own color:
/// `ink` reads on it.
pub(super) fn avatar_bare(picture: &Picture, side: f32, ink: Hsla) -> AnyElement {
    let bare = move |picture: &Picture| {
        if picture.show == Show::Icon {
            let color = match look::parse_color(&picture.icon_color) {
                Some(c) => ui::rgb_color(c),
                None => ink,
            };
            return icon(picture.icon(), (side * 0.7).round())
                .text_color(color)
                .into_any_element();
        }
        crate::mascot::face(
            picture.face,
            hex(&picture.fur, theme::content()),
            hex(&picture.eyes, theme::accent_on_ink()),
            side,
        )
        .into_any_element()
    };
    match picture::file(&store::root(), picture) {
        Some(file) => {
            let picture = picture.clone();
            image(file, (side * 0.75).round(), move || bare(&picture))
        }
        None => bare(picture),
    }
}

/// A group's icon: what the person gave it with its leader's face in the
/// corner, else the leader's face with another bot's. `ground` is what is
/// behind it.
pub(super) fn group_face(
    badge: &Badge,
    leader: &Picture,
    member: Option<&Picture>,
    side: f32,
    ground: Hsla,
) -> gpui::Div {
    let main = (side * 0.79).round();
    let (big, small) = match badge.show {
        BadgeShow::Usual => (avatar(leader, main), member),
        _ => (group_badge(badge, main), Some(leader)),
    };
    div()
        .relative()
        .flex_none()
        .size(px(side))
        .child(big)
        .children(small.map(|p| {
            div()
                .absolute()
                .right_0()
                .bottom_0()
                .p(ui::sp(2.))
                .rounded(ui::rad((side * 0.18).round()))
                .bg(ground)
                .child(avatar(p, side / 2.))
        }))
}

fn group_badge(badge: &Badge, side: f32) -> AnyElement {
    let file = badge.image().and_then(|i| picture::path(&store::root(), i));
    let color = badge.color.clone();
    let name = badge.icon();
    let drawn = move || {
        let (ground, ink) = match &color {
            Some(c) => (hex(c, theme::fill_selected()), on_color(c)),
            None => (theme::fill_selected(), theme::content()),
        };
        tile(side, ground)
            .child(icon(name, (side * 0.56).round()).text_color(ink))
            .into_any_element()
    };
    match file {
        Some(file) => image(file, side, drawn),
        None => drawn(),
    }
}

/// A folder's icon, never on a background: that is a bot.
pub(super) fn folder_face(badge: &Badge, side: f32) -> AnyElement {
    let file = badge.image().and_then(|i| picture::path(&store::root(), i));
    let (name, color) = match badge.show {
        BadgeShow::Usual => (look::BADGE_ICONS[0], theme::text_muted()),
        _ => (
            badge.icon(),
            badge.color.as_deref().map_or(theme::text_muted(), readable),
        ),
    };
    let drawn = move || {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .child(icon(name, (side * 0.75).round()).text_color(color))
            .into_any_element()
    };
    match file {
        Some(file) => image(file, side, drawn),
        None => drawn(),
    }
}

/// A color as a line on the app's own background: the light ones go darker
/// on a light theme.
fn readable(color: &str) -> Hsla {
    let mut c = hex(color, theme::text_muted());
    if theme::is_light() {
        c.l = c.l.min(0.42);
    } else {
        c.l = c.l.max(0.5);
    }
    c
}

/// What an icon shows, for its tooltip.
pub(super) fn icon_label(name: &str) -> SharedString {
    match name {
        "user" => t!("bots-icon-person"),
        "computer-terminal01" => t!("bots-icon-terminal"),
        "file-code" => t!("bots-icon-code"),
        "git-branch" => t!("bots-icon-branch"),
        "git-pull-request" => t!("bots-icon-pull-request"),
        "github" => t!("bots-icon-github"),
        "check-list" => t!("bots-icon-checklist"),
        "wrench01" => t!("bots-icon-wrench"),
        "settings01" => t!("bots-icon-gear"),
        "server-stack01" => t!("bots-icon-server"),
        "cube" => t!("bots-icon-box"),
        "shield-alert" => t!("bots-icon-shield"),
        "square-lock02" => t!("bots-icon-lock"),
        "flash" => t!("bots-icon-lightning"),
        "gauge" => t!("bots-icon-gauge"),
        "activity01" => t!("bots-icon-activity"),
        "chart-breakout-square" => t!("bots-icon-chart"),
        "calendar03" => t!("bots-icon-calendar"),
        "alarm-clock" => t!("bots-icon-alarm"),
        "inbox" => t!("bots-icon-inbox"),
        "message-multiple01" => t!("bots-icon-messages"),
        "at" => t!("bots-icon-mention"),
        "notification01" => t!("bots-icon-bell"),
        "note01" => t!("bots-icon-note"),
        "search01" => t!("bots-icon-search"),
        "globe" => t!("bots-icon-globe"),
        "store01" => t!("bots-icon-store"),
        "tag01" => t!("bots-icon-tag"),
        "paint-board" => t!("bots-icon-palette"),
        "image01" => t!("bots-icon-picture"),
        "video01" => t!("bots-icon-video"),
        "music-note01" => t!("bots-icon-music"),
        "ai-idea" => t!("bots-icon-idea"),
        "sparkles" => t!("bots-icon-sparkles"),
        "star" => t!("bots-icon-star"),
        "favourite" => t!("bots-icon-heart"),
        "ghost" => t!("bots-icon-ghost"),
        "sun03" => t!("bots-icon-sun"),
        "home01" => t!("bots-icon-home"),
        "folder01" => t!("bots-icon-folder"),
        _ => t!("bots-icon-bot"),
    }
}

/// The icons to pick from, with `now` marked.
pub(super) fn icon_grid<V: 'static>(
    icons: &'static [&'static str],
    now: Option<&str>,
    pick: impl Fn(&mut V, &'static str, &mut Context<V>) + Copy + 'static,
    cx: &mut Context<V>,
) -> gpui::Div {
    let mut grid = div().flex().flex_wrap().gap(ui::sp(6.));
    for (i, name) in icons.iter().enumerate() {
        let on = now == Some(name);
        let label = icon_label(name);
        grid = grid.child(
            div()
                .id(("bot-icon", i))
                .map(|d| ui::labelled(d, gpui::Role::RadioButton, label.clone()))
                .aria_toggled(ui::toggled(on))
                .tooltip(ui::tip_text(label))
                .map(ui::focusable)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(34.))
                .rounded(ui::rad(8.))
                .border_2()
                .cursor_pointer()
                .bg(theme::fill_raised())
                .border_color(if on {
                    theme::content()
                } else {
                    gpui::transparent_black()
                })
                .hover(|d| d.bg(theme::fill_hover()))
                .child(icon(name, 18.).text_color(theme::content()))
                // action: none, picks an icon in this dialog.
                .on_click(cx.listener(move |this, _, _, cx| pick(this, name, cx))),
        );
    }
    grid
}

/// Told the copy Arakun kept of an image, or why there is none.
type Kept<V> = fn(&mut V, Result<String, String>, &mut Context<V>);

fn keep_image<V: 'static>(from: PathBuf, then: Kept<V>, cx: &mut Context<V>) {
    cx.spawn(async move |this, cx| {
        let kept = cx
            .background_spawn(async move { picture::keep(&store::root(), &from) })
            .await;
        let _ = this.update(cx, |this, cx| then(this, kept, cx));
    })
    .detach();
}

/// The system's file dialog.
fn choose_image<V: 'static>(then: Kept<V>, cx: &mut Context<V>) {
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(t!("bots-look-choose")),
    });
    cx.spawn(async move |this, cx| {
        let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
        if let Some(from) = picked.and_then(|p| p.into_iter().next()) {
            let _ = this.update(cx, |_, cx| keep_image(from, then, cx));
        }
    })
    .detach();
}

/// The image of a look, `shown` once there is one, and how to give it: drop
/// a file here or choose it.
pub(super) fn image_part<V: 'static>(
    shown: Option<AnyElement>,
    side: f32,
    failed: bool,
    then: Kept<V>,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let choose = match &shown {
        Some(_) => t!("bots-look-change"),
        None => t!("bots-look-choose"),
    };
    let shown = shown.unwrap_or_else(|| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .rounded(ui::rad(corner(side)))
            .border_1()
            .border_dashed()
            .border_color(theme::border_strong())
            .child(icon("image-add01", 20.).text_color(theme::text_subtle()))
            .into_any_element()
    });
    let words =
        |text: SharedString, color: Hsla| div().ty(Type::Caption).text_color(color).child(text);
    div()
        .id("bot-form-image")
        .flex()
        .items_center()
        .gap(ui::sp(16.))
        .rounded(ui::rad(ui::RADIUS))
        .drag_over::<ExternalPaths>(|d, _, _, _| d.bg(theme::fill_hover()))
        .on_drop(cx.listener(move |_, paths: &ExternalPaths, _, cx| {
            if let Some(from) = paths.paths().first() {
                keep_image(from.clone(), then, cx);
            }
        }))
        .child(shown)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(ui::sp(6.))
                .child(div().ty(Type::Body).child(t!("bots-look-drop")))
                .child(words(t!("bots-look-kinds"), theme::text_subtle()))
                .when(failed, |d| {
                    d.child(words(t!("bots-look-failed"), theme::error().into()))
                })
                .child(
                    ui::button("bot-form-image-choose", choose, ButtonKind::Outline, true)
                        .mt(ui::sp(6.))
                        // action: none, opens the system's file dialog.
                        .on_click(cx.listener(move |_, _, _, cx| choose_image(then, cx))),
                ),
        )
}

/// What was clicked in a row of colors.
pub(super) enum Choice {
    Color(Option<&'static str>),
    /// The wheel: any other color.
    Other,
}

/// The colors of one part.
pub(super) struct Colors<'a> {
    pub id: &'static str,
    pub label: SharedString,
    /// One more swatch, before the rest: no color.
    pub gray: bool,
    pub offered: &'static [&'static str],
    pub now: Option<&'a str>,
    /// Open on the wheel.
    pub picker: Option<Entity<ColorPicker>>,
}

/// A row of swatches with the wheel after them.
pub(super) fn color_row<V: 'static>(
    row: Colors,
    pick: impl Fn(&mut V, Choice, &mut Window, &mut Context<V>) + Clone + 'static,
    cx: &mut Context<V>,
) -> gpui::Div {
    let Colors {
        id,
        label,
        gray,
        offered,
        now,
        picker,
    } = row;
    let is = |c: &str| now.is_some_and(|n| n.eq_ignore_ascii_case(c));
    let own = now.filter(|_| !offered.iter().any(|c| is(c)));
    let mut swatches = div().flex().items_center().gap(ui::sp(6.));
    let all = gray
        .then_some(None)
        .into_iter()
        .chain(offered.iter().map(|c| Some(*c)));
    for (i, color) in all.enumerate() {
        let on = color.map_or(now.is_none(), is);
        let name = t!("bots-new-swatch", part = label.as_ref(), n = i + 1);
        let fill = color.map_or(theme::fill_selected(), |c| hex(c, theme::fill_hover()));
        let pick = pick.clone();
        swatches = swatches.child(
            ui::swatch(SharedString::from(format!("{id}-{i}")), name, fill, on)
                .map(ui::focusable)
                // action: none, picks a color in this dialog.
                .on_click(cx.listener(move |this, _, window, cx| {
                    pick(this, Choice::Color(color), window, cx);
                })),
        );
    }
    let open = picker.is_some();
    let wheel = ui::color_wheel(
        SharedString::from(format!("{id}-other")),
        t!("bots-look-other-color", part = label.as_ref()),
        own.map(|c| hex(c, theme::fill_hover())),
    )
    .aria_expanded(open)
    .map(ui::focusable)
    // action: none, opens the color picker of this dialog.
    .on_click(cx.listener(move |this, _, window, cx| {
        pick(this, Choice::Other, window, cx);
    }));
    let picker = picker.map(|p| {
        div()
            .absolute()
            .left(px(38.))
            .bottom_0()
            .child(gpui::deferred(
                gpui::anchored()
                    .anchor(gpui::Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.))
                    .child(ui::motion::enter(
                        div().child(p),
                        "color-picker-in",
                        ui::motion::From::Above,
                        4.,
                        ui::motion::FAST,
                    )),
            ))
    });
    div()
        .flex()
        .items_center()
        .child(
            div()
                .flex_none()
                .w(px(84.))
                .ty(Type::Caption)
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(swatches)
        .child(
            div()
                .flex_none()
                .mx(ui::sp(8.))
                .w(px(1.))
                .h(px(16.))
                .bg(theme::border()),
        )
        .child(div().relative().child(wheel).children(picker))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bright_background_takes_ink() {
        assert_eq!(on_color("#ffb14f"), gpui::rgb(INK).into());
        assert_eq!(on_color("#3f66b5"), gpui::white());
        assert_eq!(on_color("nothing"), gpui::white());
    }

    #[test]
    fn every_icon_has_a_name_of_its_own() {
        let all = look::ICONS.iter().chain(&look::BADGE_ICONS);
        let icons: std::collections::HashSet<_> = all.collect();
        let names: std::collections::HashSet<_> = icons.iter().map(|i| icon_label(i)).collect();
        assert_eq!(names.len(), icons.len());
    }
}
