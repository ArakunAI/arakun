//! The Bandeja's menus: refresh, mark read and the watch list, and which
//! organizations and repositories show.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::GitHubView;
use crate::github::GitHub;
use crate::t;
use crate::theme;
use crate::ui::{self, Type, Typography as _, icon};
use std::collections::BTreeSet;

impl GitHubView {
    /// The header menu: refresh, mark all read, and the watch list.
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let g: &GitHub = self.github.read(cx);
        // Only what the focus shows: hidden threads would be marked unseen.
        let to_mark = g.unread_in_focus();
        let can_mark = !to_mark.is_empty();
        // The same threads, not just as many: one that left and one that
        // arrived would keep the count.
        let ids: BTreeSet<String> = to_mark.iter().cloned().collect();
        let armed = can_mark && self.confirm_all.as_ref() == Some(&ids);
        let mark_label = if armed {
            t!("github-queue-mark-read-confirm", count = to_mark.len())
        } else {
            t!("github-queue-mark-all-read", count = to_mark.len())
        };
        let watch = g.watch().to_vec();
        let mut chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(6.))
            .px(crate::ui::sp(8.));
        for (i, entry) in watch.into_iter().enumerate() {
            let name = entry.clone();
            chips = chips.child(
                ui::chip(("gh-watch", i), entry, false)
                    .child(icon("cancel01", 10.).text_color(theme::text_subtle()))
                    .tooltip(ui::tip_text(t!("github-queue-stop-notices")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.github.update(cx, |g, cx| g.remove_watch(&name, cx));
                    })),
            );
        }
        ui::menu_panel("gh-menu-panel", 300.)
            .child(
                ui::menu_item(
                    "gh-refresh",
                    "refresh01",
                    t!("github-queue-refresh"),
                    false,
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu_at = None;
                    this.refresh(cx);
                    cx.notify();
                })),
            )
            .child(
                ui::menu_item("gh-mark-all", "tick-double02", mark_label, armed, can_mark).when(
                    can_mark,
                    |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if this.confirm_all.as_ref() != Some(&ids) {
                                this.confirm_all = Some(ids.clone());
                                cx.notify();
                                return;
                            }
                            this.confirm_all = None;
                            this.menu_at = None;
                            let ids = to_mark.clone();
                            this.github.update(cx, |g, cx| g.mark_all_read(ids, cx));
                        }))
                    },
                ),
            )
            .child({
                let p = self.pilot.read(cx);
                let label = if p.config().is_some() || p.config_problem().is_some() {
                    t!("github-queue-pilot-settings")
                } else {
                    t!("github-queue-pilot-connect")
                };
                ui::menu_item("gh-pilot", "link01", label, false, true).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.menu_at = None;
                        cx.emit(super::GitHubViewEvent::ConnectPilot);
                        cx.notify();
                    },
                ))
            })
            // How pilot is doing, under its row: a quiet empty board and a
            // Worker that refuses the token look the same otherwise.
            .when_some(self.pilot.read(cx).status(), |d, (text, bad)| {
                d.child(
                    div()
                        .px(crate::ui::sp(8.))
                        .pl(crate::ui::sp(34.))
                        .pb(crate::ui::sp(4.))
                        .line_clamp(2)
                        .ty(Type::Caption)
                        .text_color(if bad {
                            theme::error().into()
                        } else {
                            theme::text_subtle()
                        })
                        .child(text),
                )
            })
            .child(ui::menu_divider())
            .child(ui::menu_heading(&t!("github-queue-notices")))
            .child(
                div()
                    .px(crate::ui::sp(8.))
                    .pb(crate::ui::sp(6.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!("github-queue-notices-hint")),
            )
            .child(chips)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(6.))
                    .pb(crate::ui::sp(4.))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .items_center()
                            .h(px(ui::CONTROL_H))
                            .px(crate::ui::sp(8.))
                            .rounded(ui::menu_row_radius())
                            .border_1()
                            .border_color(theme::border_strong())
                            .ty(Type::Label)
                            .font_weight(FontWeight::NORMAL)
                            .child(self.watch_input.clone()),
                    )
                    .child(
                        ui::button(
                            "gh-watch-add",
                            t!("github-queue-watch-add"),
                            ui::ButtonKind::Outline,
                            true,
                        )
                        .h(px(ui::CONTROL_H))
                        .on_click(cx.listener(|this, _, _, cx| this.add_watch(cx))),
                    ),
            )
            .when_some(self.watch_note.clone(), |d, note| {
                d.child(
                    div()
                        .px(crate::ui::sp(8.))
                        .pb(crate::ui::sp(4.))
                        .ty(Type::Caption)
                        .text_color(theme::error())
                        .child(note),
                )
            })
            .into_any_element()
    }
}

impl GitHubView {
    /// Which owners and repositories the tab shows. Several can be on; none
    /// shows everything.
    pub(super) fn render_focus_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let g: &GitHub = self.github.read(cx);
        let focus = g.focus().to_vec();
        let (owners, repos) = g.scopes();
        let on = |name: &str| focus.iter().any(|f| f.eq_ignore_ascii_case(name));
        // A focus entry with nothing in the queue right now still shows, so it can be turned off.
        let mut owners = owners;
        let mut repos = repos;
        for f in &focus {
            let list = if f.contains('/') {
                &mut repos
            } else {
                &mut owners
            };
            if !list.iter().any(|(k, _)| k.eq_ignore_ascii_case(f)) {
                list.push((f.clone(), 0));
            }
        }
        let row =
            |id: (&'static str, usize), name: String, count: usize, cx: &mut Context<Self>| {
                let picked = on(&name);
                let key = name.clone();
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .h(px(ui::MENU_ROW_H))
                    .px(crate::ui::sp(8.))
                    .rounded(ui::menu_row_radius())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::selection_hover()))
                    .ty(Type::Label)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(if picked {
                        theme::text()
                    } else {
                        theme::text_muted()
                    })
                    .child(div().flex_none().w(px(14.)).when(picked, |d| {
                        d.child(icon("tick02", 14.).text_color(theme::accent()))
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(super::mono(count.to_string(), theme::text_subtle()).flex_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.github
                            .update(cx, |g, cx| g.toggle_focus(Some(&key), cx));
                        this.after_focus_change(cx);
                    }))
            };
        let mut panel = ui::menu_panel("gh-focus-panel", 300.).child(
            ui::menu_item(
                "gh-focus-all",
                if focus.is_empty() { "tick02" } else { "github" },
                t!("github-queue-all-repositories"),
                false,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.github.update(cx, |g, cx| g.toggle_focus(None, cx));
                this.after_focus_change(cx);
            })),
        );
        if !owners.is_empty() {
            panel = panel
                .child(ui::menu_divider())
                .child(ui::menu_heading(&t!("github-queue-organizations")));
            for (i, (name, n)) in owners.into_iter().enumerate() {
                panel = panel.child(row(("gh-focus-owner", i), name, n, cx));
            }
        }
        if !repos.is_empty() {
            let mut list = div()
                .id("gh-focus-repos")
                .flex()
                .flex_col()
                .max_h(px(280.))
                .overflow_y_scroll();
            for (i, (name, n)) in repos.into_iter().enumerate() {
                list = list.child(row(("gh-focus-repo", i), name, n, cx));
            }
            panel = panel
                .child(ui::menu_divider())
                .child(ui::menu_heading(&t!("github-queue-repositories")))
                .child(list);
        }
        panel
            .child(
                div()
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(6.))
                    .pb(crate::ui::sp(4.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(t!("github-queue-focus-hint")),
            )
            .into_any_element()
    }
}

/// A group's heading in the queue: SMALL CAPS and a count on a chip.
pub(super) fn group_header(label: &str, n: usize) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(16.))
        .pt(crate::ui::sp(16.))
        .pb(crate::ui::sp(6.))
        .child(ui::overline(label))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(16.))
                .px(crate::ui::sp(6.))
                .rounded_full()
                .bg(theme::fill_selected())
                .ty(Type::Caption)
                .font_family(theme::FONT_MONO)
                .text_color(theme::text_muted())
                .child(n.to_string()),
        )
}
