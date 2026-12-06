//! What a tab shows when the key lacks a scope it needs: the scope to add,
//! where to add it, and a way to read again. Only that tab stops.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::Tab;
use crate::posthog::scope;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon};

fn scope_chip(name: &str) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(ui::CONTROL_H))
        .px(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS_SM))
        .border_1()
        .border_color(theme::border())
        .bg(theme::fill_raised())
        .ty(Type::Mono)
        .text_color(theme::text())
        .child(name.to_string())
}

fn row(label: SharedString, chips: Vec<gpui::Div>) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(12.))
        .child(
            ui::text(Type::Body, theme::text_muted(), label)
                .w(px(140.))
                .flex_none()
                .pt(ui::sp(4.)),
        )
        .child(div().flex().flex_wrap().gap(ui::sp(8.)).children(chips))
}

/// The card for a `tab` (People) that needs `missing`. `works` names the
/// scopes calls already succeeded with; the text names the tabs that keep
/// working.
pub fn missing_scope(
    tab: Tab,
    missing: &str,
    email: &str,
    host: &str,
    works: &[&str],
    on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let url = scope::keys_url(host);
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(24.))
        .w_full()
        .max_w(px(560.))
        .mx_auto()
        .pt(ui::sp(48.))
        .child(
            div()
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border())
                .bg(theme::fill_raised())
                .child(icon("square-lock02", 16.).text_color(theme::text_muted())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(16.))
                .p(ui::sp(24.))
                .rounded(ui::rad(ui::RADIUS_XL))
                .border_1()
                .border_color(theme::border_subtle())
                .bg(theme::fill_raised())
                .child(ui::heading(t!(
                    "posthog-scope-title",
                    tab = tab.label().to_string()
                )))
                .child(ui::text(
                    Type::Body,
                    theme::text_muted(),
                    t!(
                        "posthog-scope-body",
                        account = crate::redact::value(email),
                        tab = tab.select()
                    ),
                ))
                .child(row(t!("posthog-scope-add"), vec![scope_chip(missing)]))
                .when(!works.is_empty(), |d| {
                    d.child(row(
                        t!("posthog-scope-works"),
                        works.iter().map(|s| scope_chip(s)).collect(),
                    ))
                })
                .child(
                    div()
                        .flex()
                        .gap(ui::sp(8.))
                        .child(
                            ui::button_with(
                                "ph-scope-open",
                                Some("link-square02"),
                                t!("posthog-scope-open"),
                                ButtonKind::Primary,
                                true,
                            )
                            .on_click(on_open),
                        )
                        .child(
                            ui::button_with(
                                "ph-scope-retry",
                                Some("refresh01"),
                                t!("posthog-scope-retry"),
                                ButtonKind::Outline,
                                true,
                            )
                            .on_click(on_retry),
                        ),
                )
                .child(ui::text(
                    Type::Mono,
                    theme::text_faint(),
                    url.trim_start_matches("https://").to_string(),
                )),
        )
        .child(ui::text(
            Type::Caption,
            theme::text_faint(),
            t!("posthog-scope-others", tab = tab.select()),
        ))
        .into_any_element()
}
