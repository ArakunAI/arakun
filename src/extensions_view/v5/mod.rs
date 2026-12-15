//! The Marketplace's pages, one at a time: Home (Discover), a category, a
//! search, an item's details, a publisher, Installed and Community. Each
//! page lives in its own file with an `enter_*` that sets it up and a
//! `render_*` that draws it; `go` is the only way between them, and
//! `render_page` picks what to draw. The header over every page
//! (`nav.rs`) has the title, the Discover / Installed / Community switch,
//! the search box and the agent picker.
//!
//! Pages that are not built yet draw what the Marketplace had before:
//! Browse's lists for a search, and the Installed lists.
//! An item's details are a page of their own (`detail`), opened from a
//! list and left with Back.

use super::market::{Item, ItemStatus, Market};
use super::*;
use crate::agent::marketplace::{self, PluginEntry};
use crate::agent::skills_sh::SkillEntry;

mod category;
mod detail;
mod home;
mod installed;
mod mixed;
mod nav;
mod publisher;
mod search;

pub(super) use category::Cat;
pub(super) use detail::{Block, PAGE_W};

/// The page the Marketplace shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Page {
    #[default]
    Home,
    /// What the search box finds.
    Search,
    Category(Cat),
    /// A company or person and what they make, by name.
    Publisher(String),
    /// One item: the Browse page it is on and its key there.
    Detail {
        market: Market,
        // Not a secret: the item's id in its list.
        key: String,
    },
    Installed,
    /// Community widgets.
    Community,
}

/// The three segments of the switch in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Discover,
    Installed,
    Community,
}

impl Page {
    pub(super) fn tab(&self) -> Tab {
        match self {
            Page::Installed => Tab::Installed,
            Page::Community => Tab::Community,
            Page::Detail {
                market: Market::Widgets,
                ..
            } => Tab::Community,
            Page::Home
            | Page::Search
            | Page::Category(_)
            | Page::Publisher(_)
            | Page::Detail { .. } => Tab::Discover,
        }
    }

    /// Whether Browse's tabs (Plugins, MCP servers, Skills, Widgets) show
    /// over the page: on the pages that still draw Browse's lists.
    pub(super) fn browses(&self) -> bool {
        matches!(self, Page::Detail { .. })
    }

    /// Whether the page narrows Browse's lists, so the sections over them
    /// that show everything (Featured, the widgets shelf) stay off.
    pub(super) fn narrows(&self) -> bool {
        matches!(self, Page::Publisher(_))
    }

    /// Whether Browse's plugin list keeps `p` on this page.
    pub(super) fn keeps_plugin(&self, p: &marketplace::PluginEntry) -> bool {
        match self {
            Page::Publisher(name) => publisher::makes_plugin(name, p),
            _ => true,
        }
    }

    /// Whether Browse's server list keeps `s` on this page.
    pub(super) fn keeps_server(&self, s: &marketplace::RegistryServer) -> bool {
        match self {
            Page::Publisher(name) => s.official.as_deref() == Some(name.as_str()),
            _ => true,
        }
    }
}

/// What the pages keep between draws.
#[derive(Default)]
pub(super) struct PageState {
    pub(super) page: Page,
    /// The page a search typed on it left, to go back to when the box is
    /// emptied again.
    typed_from: Option<Page>,
    /// The page an item's details were opened from, for Back.
    back: Option<Page>,
    hero: home::Hero,
    /// The agent picker's menu is open.
    agent_menu: bool,
    /// Home scrolls on its own.
    scroll: ScrollHandle,
    /// The search box's placeholder as last set, so it is set only when it changes.
    hint: SharedString,
    /// The type chip picked over a mixed list (`mixed.rs`); `None` is All.
    type_filter: Option<mixed::ItemType>,
    /// The skills skills.sh listed for `cat_skills_for`.
    cat_skills: Loadable<Vec<SkillEntry>, SharedString>,
    cat_skills_for: Option<Cat>,
    /// The skills skills.sh listed for `pub_skills_for`, a publisher's name.
    pub_skills: Loadable<Vec<SkillEntry>, SharedString>,
    pub_skills_for: Option<String>,
}

impl ExtensionsView {
    /// Opens `page`.
    pub(super) fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.pages.agent_menu = false;
        // Setting a page up may word the search box for Browse; the header words it again.
        self.pages.hint = SharedString::default();
        if page != Page::Search {
            self.pages.typed_from = None;
        }
        match &page {
            Page::Home => self.enter_home(cx),
            Page::Search => self.enter_search(cx),
            Page::Category(c) => self.enter_category(*c, cx),
            Page::Publisher(name) => self.enter_publisher(&name.clone(), cx),
            // `open_item` and `open_widget` set the details up first.
            Page::Detail { .. } => {}
            Page::Installed => self.enter_installed(cx),
            Page::Community => self.enter_community(cx),
        }
        self.pages.page = page;
        cx.notify();
    }

    /// The page, under the header.
    pub(super) fn render_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.pages.page.clone() {
            Page::Home => self.render_home(cx),
            Page::Search => self.render_search(cx),
            Page::Category(_) => self.render_category(cx),
            Page::Publisher(_) => self.render_publisher(cx),
            Page::Detail { .. } => self.render_detail_page(cx),
            Page::Installed => self.render_installed_page(cx),
            Page::Community => self.render_community(cx),
        }
    }

    /// The search box changed: words typed on Home open the search, and
    /// emptying it there goes back.
    pub(super) fn page_query_changed(&mut self, cx: &mut Context<Self>) {
        let empty = self.query.read(cx).text().trim().is_empty();
        match &self.pages.page {
            Page::Home | Page::Category(_) | Page::Publisher(_) if !empty => {
                let from = self.pages.page.clone();
                self.go(Page::Search, cx);
                self.pages.typed_from = Some(from);
            }
            // A search typed over an item's details leaves them for the results.
            Page::Detail { .. } if !empty => {
                self.pages.back = None;
                self.go(Page::Search, cx);
            }
            Page::Search if empty => {
                if let Some(back) = self.pages.typed_from.take() {
                    self.go(back, cx);
                }
            }
            _ => {}
        }
    }

    /// Browse switched to `m` from its tabs: the page follows.
    pub(super) fn page_for_market(&mut self, m: Market) {
        if m == Market::Widgets {
            self.pages.page = Page::Community;
        } else if !self.pages.page.browses() {
            self.pages.page = Page::Search;
        } else if let Page::Detail { .. } = self.pages.page {
            self.pages.page = Page::Search;
        }
    }

    /// The Community page: the widgets Browse lists, with their details.
    fn enter_community(&mut self, cx: &mut Context<Self>) {
        // Refresh lives on Installed: opening Community asks again after a failed read.
        self.ws.cards.error = None;
        self.show_market(Market::Widgets, cx);
    }

    fn render_community(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_market(cx).into_any_element()
    }
}

/// An item's logo tile; one without a logo of its own gets a neutral
/// monogram rather than a color that says nothing.
pub(super) fn mark_tile(mark: logos::Mark, size: f32) -> Div {
    match mark {
        logos::Mark::Letter { ch, hex } if theme::CATEGORY.contains(&hex) => div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded(ui::rad(if size >= 28. {
                ui::RADIUS
            } else {
                ui::RADIUS_SM
            }))
            .bg(theme::fill_selected())
            .border_1()
            .border_color(theme::border())
            .ty(if size >= 40. {
                Type::Subtitle
            } else {
                Type::Label
            })
            .text_color(theme::text_muted())
            .child(ch.to_string()),
        mark => logos::tile(mark, size),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_lights_one_segment() {
        assert_eq!(Page::Home.tab(), Tab::Discover);
        assert_eq!(Page::Search.tab(), Tab::Discover);
        assert_eq!(Page::Category(Cat::Design).tab(), Tab::Discover);
        assert_eq!(Page::Publisher("Vercel".into()).tab(), Tab::Discover);
        assert_eq!(Page::Installed.tab(), Tab::Installed);
        assert_eq!(Page::Community.tab(), Tab::Community);
        let plugin = Page::Detail {
            market: Market::Plugins,
            key: "github@x".into(),
        };
        assert_eq!(plugin.tab(), Tab::Discover);
        let widget = Page::Detail {
            market: Market::Widgets,
            key: "ci-status".into(),
        };
        assert_eq!(widget.tab(), Tab::Community);
    }

    #[test]
    fn only_the_stub_pages_show_browses_tabs() {
        assert!(!Page::Home.browses());
        assert!(!Page::Installed.browses());
        assert!(!Page::Community.browses());
        assert!(!Page::Search.browses());
        assert!(!Page::Category(Cat::Code).browses());
        assert!(!Page::Publisher("GitHub".into()).browses());
    }

    fn plugin(name: &str, category: Option<&str>, publisher: Option<&str>) -> PluginEntry {
        PluginEntry {
            id: format!("{name}@claude-plugins-official"),
            name: name.into(),
            description: String::new(),
            marketplace: "claude-plugins-official".into(),
            category: category.map(str::to_string),
            installs: 0,
            homepage: None,
            installed: false,
            publisher: publisher.map(str::to_string),
            official: publisher.is_some(),
        }
    }

    #[test]
    fn a_publisher_page_narrows_browses_list() {
        let sentry = plugin("sentry", Some("monitoring"), Some("Sentry"));
        let figma = plugin("figma", Some("design"), Some("Figma"));
        let by_figma = Page::Publisher("Figma".into());
        assert!(by_figma.keeps_plugin(&figma));
        assert!(!by_figma.keeps_plugin(&sentry));
        assert!(Page::Search.keeps_plugin(&sentry));
    }
}
