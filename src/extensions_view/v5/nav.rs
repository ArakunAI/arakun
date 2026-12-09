//! The header over every page: the title and the agent picker, then one
//! row with the Discover / Installed / Community switch and the search box.

use gpui::{Anchor, Role};

use super::*;

impl ExtensionsView {
    pub(in crate::extensions_view) fn render_header(&mut self, cx: &mut Context<Self>) -> Div {
        self.sync_hint(cx);
        let tab = self.pages.page.tab();
        let installed = self.installed_total();
        let community = self.widget_count();
        let mut switch = ui::segmented();
        for (i, (t, label, n)) in [
            (Tab::Discover, t!("extensions-tab-discover"), None),
            (Tab::Installed, t!("extensions-nav-installed"), installed),
            (Tab::Community, t!("extensions-tab-community"), community),
        ]
        .into_iter()
        .enumerate()
        {
            let name = match n {
                Some(n) => t!("extensions-tab-count", tab = label.as_ref(), count = n),
                None => label.clone(),
            };
            switch = switch.child(
                ui::segment(("market-tab", i), None, label, tab == t)
                    .aria_label(name)
                    .children(n.map(|n| {
                        div()
                            .text_color(theme::text_faint())
                            .font_weight(FontWeight::NORMAL)
                            .child(n.to_string())
                    }))
                    // action: none, switches this view's page.
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_tab(t, cx))),
            );
        }

        let search = div()
            .flex()
            .flex_1()
            .min_w(px(160.))
            .items_center()
            .gap(ui::sp(8.))
            .h(px(ui::BUTTON_H))
            .pl(ui::sp(12.))
            .pr(ui::sp(4.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_raised())
            .ty(Type::Body)
            .child(icon("search01", 14.).text_color(theme::text_faint()))
            .child(div().flex_1().min_w_0().child(self.query.clone()))
            .child(ui::shortcut(&["Ctrl", "F"]));

        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(ui::sp(16.))
            .px(ui::sp(ui::PAGE_PAD))
            .pt(ui::sp(24.))
            .pb(ui::sp(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(icon("store01", 18.).text_color(theme::text()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Title)
                            .text_color(theme::text())
                            .child(t!("sidebar-view-marketplace")),
                    )
                    .child(self.render_agent_picker(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(switch)
                    .child(search),
            )
    }

    fn pick_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let page = match tab {
            Tab::Discover => Page::Home,
            Tab::Installed => Page::Installed,
            Tab::Community => Page::Community,
        };
        // A search typed on one page is not carried to another.
        if self.pages.page.tab() != tab || page == Page::Home {
            self.query.update(cx, |q, cx| q.set_text("", cx));
        }
        self.go(page, cx);
    }

    /// Everything installed here, each item once: Installed's count.
    pub(super) fn installed_total(&self) -> Option<usize> {
        let [servers, plugins, skills, _] = self.installed_counts();
        Some(servers? + plugins? + skills? + self.ws.installed.len())
    }

    /// "All agents", top right: whose state the pages say. A menu of
    /// All agents and each agent.
    fn render_agent_picker(&mut self, cx: &mut Context<Self>) -> Div {
        let open = self.pages.agent_menu;
        let label = self.show.label();
        let trigger = ui::labelled(
            div().id("market-agents"),
            Role::Button,
            t!("extensions-agents-picker", agent = label.as_ref()),
        )
        .aria_expanded(open)
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .h(px(ui::BUTTON_H))
        .px(ui::sp(8.))
        .rounded(ui::rad(ui::RADIUS))
        .cursor_pointer()
        .ty(Type::Label)
        .text_color(theme::text_muted())
        .hover(|d| d.bg(theme::fill_hover()).text_color(theme::text()))
        .when(open, |d| d.bg(theme::fill_selected()))
        .child(icon("unfold-more", 12.).text_color(theme::text_subtle()))
        .child(label)
        // action: none, opens this view's agent menu.
        .on_click(cx.listener(|this, _, _, cx| {
            this.pages.agent_menu = !this.pages.agent_menu;
            cx.notify();
        }));
        div().relative().flex_none().child(trigger).when(open, |d| {
            let mut menu = ui::menu_panel("market-agents-menu", 180.)
                .aria_label(t!("extensions-show-for"))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.pages.agent_menu = false;
                    cx.notify();
                }));
            for (i, show) in Show::every().enumerate() {
                menu = menu.child(
                    ui::choice_row(("market-agent", i), show.label(), self.show == show)
                        .child(show.label())
                        // action: none, a setting of this view.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pages.agent_menu = false;
                            this.set_show(show, cx);
                        })),
                );
            }
            d.child(gpui::deferred(
                gpui::anchored()
                    .anchor(Anchor::TopRight)
                    .snap_to_window_with_margin(px(8.))
                    .child(ui::motion::enter(
                        div().pt(ui::sp(4.)).child(menu),
                        "market-agents-in",
                        ui::motion::From::Above,
                        4.,
                        ui::motion::FAST,
                    )),
            ))
        })
    }

    /// The search box says what it searches on this page.
    fn sync_hint(&mut self, cx: &mut Context<Self>) {
        let hint = match self.pages.page.tab() {
            // Installed's lists word it themselves (`set_kind`); set it again on the way back.
            Tab::Installed => {
                self.pages.hint = SharedString::default();
                return;
            }
            Tab::Community => t!("extensions-search-widgets"),
            // No count: skills.sh is searched, not listed, so a number would be short.
            Tab::Discover => t!("extensions-search-discover"),
        };
        if self.pages.hint != hint {
            self.pages.hint = hint.clone();
            self.query.update(cx, |q, cx| q.set_placeholder(hint, cx));
        }
    }
}
