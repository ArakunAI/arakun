//! The Search page: what the search box finds. For now Browse's list of
//! the page it was on (Plugins unless another was picked), with its tabs.

use super::*;

impl ExtensionsView {
    pub(super) fn enter_search(&mut self, cx: &mut Context<Self>) {
        // A publisher page narrows Browse with its company filter; a search
        // from there looks through everything.
        if matches!(self.pages.page, Page::Publisher(_)) {
            self.ms.category = None;
        }
        if !self.pages.page.browses() || self.kind != Kind::Marketplace {
            let m = match self.market {
                Market::Widgets => Market::Plugins,
                m => m,
            };
            self.show_market(m, cx);
        }
    }

    pub(super) fn render_search(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_market(cx).into_any_element()
    }
}
