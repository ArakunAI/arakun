//! An item's page. For now Browse's details beside its list: a plugin, an
//! MCP server or a skill on its Browse page, a widget on Community.

use super::*;

impl ExtensionsView {
    /// Opens the details of a plugin, an MCP server or a skill.
    pub(in crate::extensions_view) fn open_item(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let market = match item {
            Item::Plugin(_) => Market::Plugins,
            Item::Server(_) => Market::Registry,
            Item::Skill(_) => Market::Skills,
        };
        self.show_market(market, cx);
        self.select(item, window, cx);
        self.go(
            Page::Detail {
                market,
                key: item.key().to_string(),
            },
            cx,
        );
    }

    /// Opens a widget's details, where it shows what it can use before Add.
    pub(in crate::extensions_view) fn open_widget(&mut self, id: &str, cx: &mut Context<Self>) {
        self.show_market(Market::Widgets, cx);
        self.pick_widget(id, cx);
        self.go(
            Page::Detail {
                market: Market::Widgets,
                key: id.to_string(),
            },
            cx,
        );
    }

    pub(super) fn render_detail_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_market(cx).into_any_element()
    }
}
