//! The Search page: what the search box finds across every type, in the
//! list the Category page uses (`mixed.rs`), with its type chips. A company
//! the words name comes first, as a Publishers row.
//!
//! Matching and ordering are plain functions over types, so the tests need
//! no window.

use super::mixed::{self, Row};
use super::*;
use crate::agent::publishers;
use gpui::Role;

/// The most companies the Publishers row shows.
const PUBLISHERS: usize = 3;

/// A candidate for the results.
pub(in crate::extensions_view) struct Found {
    pub row: Row,
    /// Its category, if it fits one. An item with none is found like any other.
    pub cat: Option<Cat>,
    pub installed: bool,
    /// A source already matched it to the words (skills.sh does), so its
    /// text is not checked again.
    pub answered: bool,
}

/// The text of a row that the words are looked for in, besides its title.
fn details(row: &Row) -> String {
    match row {
        Row::Item(i) => {
            let (by, _) = i.by();
            format!("{} {}", i.description(), by.unwrap_or_default())
        }
        Row::Widget(c) => format!("{} {}", c.about, c.author),
    }
}

/// Whether every word of `query` is in `text` (lower case).
fn has_words(text: &str, query: &str) -> bool {
    query.split_whitespace().all(|w| text.contains(w))
}

/// How well the title answers the words: lower is better.
fn relevance(title: &str, query: &str) -> u8 {
    let title = title.to_lowercase();
    if title == query {
        0
    } else if title.starts_with(query) {
        1
    } else if title
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(query))
    {
        2
    } else if title.contains(query) {
        3
    } else {
        4
    }
}

/// Whether a known company published the row.
fn is_official(row: &Row) -> bool {
    match row {
        Row::Item(i) => i.by().1,
        Row::Widget(c) => c.verified,
    }
}

/// The rows that answer `query`: installed first, then the best match, then
/// the most installed, then by name.
pub(in crate::extensions_view) fn results(found: Vec<Found>, query: &str) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    // Search looks through everything, with or without a category.
    let all = mixed::searchable(
        found
            .into_iter()
            .map(|f| ((f.row, f.installed, f.answered), f.cat)),
    );
    let mut kept: Vec<(bool, u8, Row)> = all
        .into_iter()
        .filter(|(row, _, answered)| {
            *answered
                || has_words(
                    &format!("{} {}", row.title(), details(row)).to_lowercase(),
                    &query,
                )
        })
        .map(|(row, installed, _)| (!installed, relevance(&row.title(), &query), row))
        .collect();
    // On equal relevance an official publisher's item comes before a
    // community one, and skills.sh's skills (community by default) last.
    kept.sort_by_cached_key(|(not_installed, rel, row)| {
        (
            *not_installed,
            *rel,
            !is_official(row),
            row.item_type() == mixed::ItemType::Skill,
            std::cmp::Reverse(row.installs()),
            row.title().to_lowercase(),
        )
    });
    kept.into_iter().map(|(_, _, row)| row).collect()
}

/// The known companies the words name (by name or GitHub organization) that
/// make something in the list. `made` is how many each makes
/// (`publisher::counts`).
pub(in crate::extensions_view) fn matching_publishers(
    made: &[(&'static str, usize)],
    query: &str,
) -> Vec<(&'static str, usize)> {
    let q = query.trim().to_lowercase();
    if q.chars().count() < 2 {
        return Vec::new();
    }
    made.iter()
        .copied()
        .filter(|(name, _)| {
            name.to_lowercase().contains(&q)
                || publishers::PUBLISHERS
                    .iter()
                    .find(|(n, _, _)| n == name)
                    .is_some_and(|(_, orgs, _)| orgs.iter().any(|o| o.contains(q.as_str())))
        })
        .take(PUBLISHERS)
        .collect()
}

impl ExtensionsView {
    pub(super) fn enter_search(&mut self, cx: &mut Context<Self>) {
        self.set_kind(Kind::Marketplace, cx);
        // The list draws from the catalogs; Plugins is the one that reads them.
        self.market = Market::Plugins;
        self.ms.category = None;
        self.ms.selected = None;
        self.ms.installing = None;
        self.pages.type_filter = None;
        self.pages.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.open_market(cx);
        self.search_skills(cx);
    }

    /// Everything read so far that the words could find.
    fn search_rows(&self, query: &str) -> Vec<Found> {
        let mut all = Vec::new();
        for p in self
            .plugin_catalog()
            .into_iter()
            .flatten()
            .filter(|p| self.ms.everything || p.official)
        {
            let item = Item::Plugin(p.clone());
            all.push(Found {
                installed: self.installed(&item),
                cat: Cat::of_plugin(p),
                row: Row::Item(item),
                answered: false,
            });
        }
        for s in self.home_servers() {
            let cat = Cat::of_server(&s);
            let item = Item::Server(s);
            all.push(Found {
                installed: self.installed(&item),
                cat,
                row: Row::Item(item),
                answered: false,
            });
        }
        // skills.sh answers the words it was asked; an older answer is for others.
        if self.ms.skills_for == query {
            for k in self.ms.skills.data.iter().flatten() {
                let item = Item::Skill(k.clone());
                all.push(Found {
                    installed: self.installed(&item),
                    cat: Cat::of_skill(k),
                    row: Row::Item(item),
                    answered: true,
                });
            }
        }
        for c in self.ws.cards.data.iter().flatten() {
            all.push(Found {
                installed: self.ws.installed.contains_key(&c.id),
                cat: Cat::of_widget(c),
                row: Row::Widget(Box::new(c.clone())),
                answered: false,
            });
        }
        all
    }

    fn search_loading(&self) -> bool {
        self.ms.catalog.loading()
            || self.ws.cards.loading()
            || self.ms.skills.loading()
            || (self.plugin_catalog().is_none() && self.ms.catalog.error.is_none())
    }

    pub(super) fn render_search(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.query.read(cx).text().trim().to_string();
        let rows = results(self.search_rows(&query), &query);
        let empty = if query.is_empty() {
            t!("extensions-search-start")
        } else if self.search_loading() {
            t!("extensions-category-loading")
        } else {
            t!("extensions-search-empty", query = query.as_str())
        };
        let plugins = self.plugin_catalog().map(Vec::as_slice).unwrap_or_default();
        let servers = self.home_servers();
        let cards = self.ws.cards.data.as_deref().unwrap_or_default();
        let made = publisher::counts(
            plugins.iter(),
            servers.iter(),
            cards.iter().map(|c| c.author.as_str()),
        );
        let companies = matching_publishers(&made, &query);
        let mut page = div()
            .id("market-search")
            .track_scroll(&self.pages.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px(ui::sp(ui::PAGE_PAD))
            .pt(ui::sp(4.))
            .pb(ui::sp(24.))
            .gap(ui::sp(16.))
            .children(self.render_notes());
        if !companies.is_empty() {
            page = page.child(self.publisher_matches(&companies, cx));
        }
        page.child(self.render_mixed(rows, empty, cx))
            .into_any_element()
    }

    /// The Publishers row: the companies the words name.
    fn publisher_matches(
        &self,
        companies: &[(&'static str, usize)],
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col().gap(ui::sp(8.));
        for (name, n) in companies {
            let name = *name;
            let items = t!("extensions-home-items", count = *n);
            list = list.child(
                ui::labelled(
                    div().id(SharedString::from(format!("market-search-pub-{name}"))),
                    Role::Button,
                    t!(
                        "extensions-home-publisher-name",
                        name = name,
                        items = items.as_ref()
                    ),
                )
                .flex()
                .items_center()
                .gap(ui::sp(12.))
                .p(ui::sp(12.))
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border())
                .bg(theme::background())
                .cursor_pointer()
                .hover(|d| {
                    d.bg(theme::fill_raised())
                        .border_color(theme::border_strong())
                })
                .child(mark_tile(logos::mark(name, ""), 32.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(ui::sp(4.))
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .ty(Type::Label)
                                        .text_color(theme::text())
                                        .child(name),
                                )
                                .child(
                                    icon("checkmark-circle02", 12.).text_color(Tone::Info.color()),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(items),
                        ),
                )
                // action: none, opens the publisher's list in this view.
                .on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.go(Page::Publisher(name.to_string()), cx)
                    }),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(8.))
            .child(
                div()
                    .ty(Type::Label)
                    .text_color(theme::text_subtle())
                    .child(t!("extensions-home-publishers")),
            )
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::marketplace::RegistryServer;
    use crate::agent::skills_sh::SkillEntry;

    fn plugin(name: &str, about: &str, installs: u64) -> PluginEntry {
        PluginEntry {
            id: format!("{name}@x"),
            name: name.into(),
            description: about.into(),
            marketplace: "x".into(),
            category: None,
            installs,
            homepage: None,
            installed: false,
            publisher: None,
            official: false,
        }
    }

    fn server(name: &str) -> RegistryServer {
        RegistryServer {
            name: format!("io.x/{name}"),
            title: name.into(),
            description: String::new(),
            version: "1".into(),
            website: None,
            repository: None,
            installs: Vec::new(),
            official: None,
        }
    }

    fn skill(name: &str) -> SkillEntry {
        SkillEntry {
            id: format!("o/r/{name}"),
            source: "o/r".into(),
            skill_id: name.into(),
            name: name.into(),
            installs: 0,
            description: String::new(),
        }
    }

    fn found(row: Row, cat: Option<Cat>, installed: bool, answered: bool) -> Found {
        Found {
            row,
            cat,
            installed,
            answered,
        }
    }

    fn plug(name: &str, about: &str, installs: u64, installed: bool) -> Found {
        found(
            Row::Item(Item::Plugin(plugin(name, about, installs))),
            None,
            installed,
            false,
        )
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter().map(Row::title).collect()
    }

    fn sample() -> Vec<Found> {
        vec![
            found(
                Row::Item(Item::Plugin(plugin("sentry", "error tracking", 9))),
                Some(Cat::Errors),
                false,
                false,
            ),
            found(
                Row::Item(Item::Server(server("sentry-mcp"))),
                None,
                false,
                false,
            ),
            found(
                Row::Item(Item::Skill(skill("sentry-fix"))),
                None,
                false,
                true,
            ),
            found(
                Row::Item(Item::Plugin(plugin("figma", "design", 99))),
                Some(Cat::Design),
                false,
                false,
            ),
        ]
    }

    #[test]
    fn a_query_finds_rows_of_every_type() {
        let rows = results(sample(), "sentry");
        let n = mixed::counts(rows.iter().map(Row::item_type));
        assert_eq!(n.all, 3);
        for t in [
            mixed::ItemType::Plugin,
            mixed::ItemType::Server,
            mixed::ItemType::Skill,
        ] {
            assert_eq!(n.of(t), 1);
        }
        assert_eq!(n.of(mixed::ItemType::Widget), 0);
        assert!(!names(&rows).contains(&"figma".to_string()));
    }

    #[test]
    fn an_item_with_no_category_is_found() {
        let rows = results(sample(), "sentry-mcp");
        // The skill is skills.sh's answer, so it stays.
        assert_eq!(names(&rows), ["sentry-mcp", "sentry-fix"]);
    }

    #[test]
    fn words_are_looked_for_in_the_description_too() {
        assert_eq!(
            names(&results(sample(), "tracking")),
            ["sentry", "sentry-fix"]
        );
        assert_eq!(
            names(&results(sample(), "figma design")),
            ["figma", "sentry-fix"]
        );
        assert!(results(sample(), "  ").is_empty());
    }

    #[test]
    fn what_a_source_already_matched_is_kept() {
        // skills.sh matched this on words its name does not have.
        let all = vec![found(
            Row::Item(Item::Skill(skill("review"))),
            None,
            false,
            true,
        )];
        assert_eq!(names(&results(all, "pull request")), ["review"]);
    }

    #[test]
    fn installed_first_then_the_best_match_then_the_most_installed() {
        let all = vec![
            plug("my-sentry", "", 50, false),
            plug("sentry", "", 1, false),
            plug("sentry-pro", "", 10, false),
            plug("sentry-lite", "", 10, false),
            plug("sentry-old", "", 0, true),
        ];
        assert_eq!(
            names(&results(all, "sentry")),
            [
                "sentry-old",
                "sentry",
                "sentry-lite",
                "sentry-pro",
                "my-sentry"
            ]
        );
    }

    #[test]
    fn an_official_item_beats_a_community_skill_of_the_same_name() {
        let mut official = server("sentry");
        official.official = Some("Sentry".into());
        let all = vec![
            found(Row::Item(Item::Skill(skill("sentry"))), None, false, true),
            found(Row::Item(Item::Server(official)), None, false, false),
        ];
        let rows = results(all, "sentry");
        assert_eq!(rows[0].item_type(), mixed::ItemType::Server);
        // Installed still comes first.
        let all = vec![
            found(Row::Item(Item::Skill(skill("sentry"))), None, true, true),
            found(
                Row::Item(Item::Server(server("sentry"))),
                None,
                false,
                false,
            ),
        ];
        assert_eq!(
            results(all, "sentry")[0].item_type(),
            mixed::ItemType::Skill
        );
    }

    #[test]
    fn a_company_the_words_name_is_a_publisher_match() {
        let made = [("Anthropic", 4), ("Cloudflare", 2)];
        assert_eq!(matching_publishers(&made, "cloud"), [("Cloudflare", 2)]);
        // The GitHub organization names it too.
        assert_eq!(matching_publishers(&made, "anthropics"), [("Anthropic", 4)]);
        assert!(matching_publishers(&made, "c").is_empty());
        assert!(matching_publishers(&made, "zzz").is_empty());
    }
}
