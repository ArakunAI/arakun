//! The Installed page. For now the lists Installed had before: MCP servers,
//! plugins, skills and permission rules for every agent, picked in the tabs
//! over the page, with when they were read and Refresh.

use super::*;

impl ExtensionsView {
    pub(super) fn enter_installed(&mut self, cx: &mut Context<Self>) {
        if self.kind == Kind::Marketplace {
            self.set_kind(Kind::Servers, cx);
        }
        self.refresh_if_stale(cx);
    }

    pub(super) fn render_installed_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.claude.loading()
            || self.plugin_busy.is_some()
            || self._droid_task.is_some()
            || self.plugins.is_none() && self.droid_at.is_some();
        // The older of the two reads: what the page says is no newer than that.
        let updated = match (self.claude_at, self.droid_at) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
        .map(|t| ago(t.elapsed()));
        let body: AnyElement = match &self.claude.data {
            Some(x) => self.render_installed(x, cx).into_any_element(),
            None => ui::loading(t!("extensions-loading")).into_any_element(),
        };
        div()
            .id("extensions-list")
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px(ui::sp(ui::PAGE_PAD))
            .pt(ui::sp(12.))
            .pb(ui::sp(32.))
            .gap(ui::sp(16.))
            .child(div().flex().justify_end().child(ui::refresh_control(
                "ext-refresh",
                busy,
                updated,
                cx.listener(|this, _, _, cx| this.refresh(cx)),
            )))
            .children(self.render_notes())
            .children(self.render_undo(cx))
            .children(self.render_cost_bar(cx))
            .child(body)
            .into_any_element()
    }
}
