//! A publisher's page: a company and everything it makes. The header has its
//! name, the verified mark, its website and how many items it has; under it
//! the same list as the Category page (`mixed.rs`) with the type chips, over
//! its plugins, MCP servers, skills and widgets.
//!
//! Who makes what is matched by the GitHub organization, the domain or the
//! name the catalogs give (`publishers`), the same way Home counts it.

use super::super::widget_index::Card;
use super::mixed::{self, Row};
use super::*;
use crate::agent::marketplace::RegistryServer;
use crate::agent::publishers;
use crate::agent::skills_sh::{self, SkillEntry};
use gpui::Role;

/// The host of a URL: `https://www.figma.com/mcp` becomes `figma.com`.
fn host(url: &str) -> Option<&str> {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then_some(host)
}

/// The company a link belongs to: its GitHub organization, else its domain.
fn company_of_url(url: &str) -> Option<&'static str> {
    if let Some(org) = publishers::github_owner(url) {
        return publishers::by_org(org);
    }
    host(url).and_then(publishers::by_domain)
}

/// The company a plugin comes from: the author it names, else where its
/// homepage lives.
fn company_of_plugin(p: &PluginEntry) -> Option<&'static str> {
    p.publisher
        .as_deref()
        .and_then(publishers::by_name)
        .or_else(|| p.homepage.as_deref().and_then(company_of_url))
}

/// The company a server comes from: the namespace it is published under,
/// else its website or repository.
fn company_of_server(s: &RegistryServer) -> Option<&'static str> {
    s.official
        .as_deref()
        .and_then(publishers::by_name)
        .or_else(|| publishers::by_namespace(&s.name))
        .or_else(|| s.website.as_deref().and_then(company_of_url))
        .or_else(|| s.repository.as_deref().and_then(company_of_url))
}

/// Whether `name` (a company in `publishers`) makes the plugin `p`.
pub(super) fn makes_plugin(name: &str, p: &PluginEntry) -> bool {
    p.publisher.as_deref() == Some(name) || company_of_plugin(p) == Some(name)
}

pub(super) fn makes_server(name: &str, s: &RegistryServer) -> bool {
    s.official.as_deref() == Some(name) || company_of_server(s) == Some(name)
}

/// A skill's source is `owner/repo`; the owner is a GitHub organization.
fn makes_skill(name: &str, k: &SkillEntry) -> bool {
    publishers::by_org(k.owner()) == Some(name)
}

/// A widget's author is a GitHub owner.
fn makes_widget(name: &str, author: &str) -> bool {
    publishers::by_org(author) == Some(name)
}

/// How many plugins, servers and widgets each known company makes, most
/// first. `widget_authors` are GitHub owners.
pub(super) fn counts<'a>(
    plugins: impl Iterator<Item = &'a PluginEntry>,
    servers: impl Iterator<Item = &'a RegistryServer>,
    widget_authors: impl Iterator<Item = &'a str>,
) -> Vec<(&'static str, usize)> {
    let mut out: Vec<(&'static str, usize)> = Vec::new();
    let mut add = |company: Option<&'static str>| {
        let Some(c) = company else { return };
        match out.iter_mut().find(|(n, _)| *n == c) {
            Some((_, n)) => *n += 1,
            None => out.push((c, 1)),
        }
    };
    for p in plugins {
        add(company_of_plugin(p));
    }
    for s in servers {
        add(company_of_server(s));
    }
    for a in widget_authors {
        add(publishers::by_org(a));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out
}

/// Everything `name` makes, most installed first.
fn items<'a>(
    name: &str,
    plugins: impl Iterator<Item = &'a PluginEntry>,
    servers: impl Iterator<Item = &'a RegistryServer>,
    skills: impl Iterator<Item = &'a SkillEntry>,
    widgets: impl Iterator<Item = &'a Card>,
) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    rows.extend(
        plugins
            .filter(|p| makes_plugin(name, p))
            .map(|p| Row::Item(Item::Plugin(p.clone()))),
    );
    rows.extend(
        servers
            .filter(|s| makes_server(name, s))
            .map(|s| Row::Item(Item::Server(s.clone()))),
    );
    rows.extend(
        skills
            .filter(|k| makes_skill(name, k))
            .map(|k| Row::Item(Item::Skill(k.clone()))),
    );
    rows.extend(
        widgets
            .filter(|c| makes_widget(name, &c.author))
            .map(|c| Row::Widget(Box::new(c.clone()))),
    );
    mixed::sort(&mut rows);
    rows
}

/// The company's website, from the first domain `publishers` knows for it.
fn website(name: &str) -> Option<String> {
    publishers::PUBLISHERS
        .iter()
        .find(|(n, _, _)| *n == name)
        .and_then(|(_, _, domains)| domains.first())
        .map(|d| format!("https://{d}"))
}

/// What skills.sh is asked for: the company's first GitHub organization.
fn skill_query(name: &str) -> Option<&'static str> {
    publishers::PUBLISHERS
        .iter()
        .find(|(n, _, _)| *n == name)
        .and_then(|(_, orgs, _)| orgs.first().copied())
}

impl ExtensionsView {
    /// Opens the Publisher page: reads the catalogs it lists and asks
    /// skills.sh for the company's skills.
    pub(super) fn enter_publisher(&mut self, name: &str, cx: &mut Context<Self>) {
        self.set_kind(Kind::Marketplace, cx);
        self.market = Market::Plugins;
        self.ms.category = None;
        self.ms.selected = None;
        self.ms.installing = None;
        self.pages.type_filter = None;
        // Home scrolled on the same handle; the list starts at its top.
        self.pages.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.open_market(cx);
        if self.pages.pub_skills_for.as_deref() != Some(name) {
            self.pages.pub_skills.cancel();
            self.pages.pub_skills.data = None;
            self.pages.pub_skills.error = None;
            self.pages.pub_skills_for = Some(name.to_string());
        }
        if self.pages.pub_skills.data.is_none()
            && !self.pages.pub_skills.loading()
            && let Some(q) = skill_query(name)
        {
            self.pages.pub_skills.start(
                cx,
                |this| &mut this.pages.pub_skills,
                async move { skills_sh::search(q) },
                |this, found, _| match found {
                    Ok(list) => this.pages.pub_skills.data = Some(list),
                    Err(e) => this.pages.pub_skills.error = Some(format!("{e:#}").into()),
                },
            );
        }
    }

    /// Every plugin, MCP server, skill and widget `name` makes, for the list.
    pub(super) fn publisher_rows(&self, name: &str) -> Vec<Row> {
        let servers = self.home_servers();
        let skills = if self.pages.pub_skills_for.as_deref() == Some(name) {
            self.pages.pub_skills.data.as_deref().unwrap_or_default()
        } else {
            &[]
        };
        items(
            name,
            self.plugin_catalog().into_iter().flatten(),
            servers.iter(),
            skills.iter(),
            self.ws.cards.data.iter().flatten(),
        )
    }

    /// Whether something the page lists is still being read.
    fn publisher_loading(&self) -> bool {
        self.ms.catalog.loading()
            || self.ws.cards.loading()
            || self.pages.pub_skills.loading()
            || (self.plugin_catalog().is_none() && self.ms.catalog.error.is_none())
    }

    pub(super) fn render_publisher(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Page::Publisher(name) = self.pages.page.clone() else {
            return div().into_any_element();
        };
        let rows = self.publisher_rows(&name);
        let total = rows.len();
        let empty = if self.publisher_loading() {
            t!("extensions-category-loading")
        } else {
            t!("extensions-publisher-empty", name = name.as_str())
        };
        let back = ui::labelled(
            div().id("market-publisher-back"),
            Role::Button,
            t!("extensions-category-back"),
        )
        .flex()
        .flex_none()
        .items_center()
        .gap(ui::sp(4.))
        .h(px(ui::CONTROL_H))
        .px(ui::sp(6.))
        .rounded(ui::rad(ui::RADIUS_SM))
        .cursor_pointer()
        .ty(Type::Label)
        .text_color(theme::text_subtle())
        .hover(|d| d.text_color(theme::text()).bg(theme::fill_hover()))
        .child(icon("arrow-left01", 10.).text_color(theme::text_faint()))
        .child(t!("extensions-category-back"))
        // action: none, switches this view's page.
        .on_click(cx.listener(|this, _, _, cx| this.go(Page::Home, cx)));

        let mut header = div()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .child(mark_tile(logos::mark(&name, ""), 40.))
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
                            .gap(ui::sp(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .ty(Type::Title)
                                    .text_color(theme::text())
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(ui::sp(4.))
                                    .ty(Type::Caption)
                                    .text_color(Tone::Info.color())
                                    .child(
                                        icon("checkmark-circle02", 14.)
                                            .text_color(Tone::Info.color()),
                                    )
                                    .child(t!("extensions-home-verified")),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(t!("extensions-home-items", count = total)),
                    ),
            );
        if let Some(url) = website(&name) {
            header = header.child(
                ui::button_with(
                    "market-publisher-site",
                    Some("link-square02"),
                    t!("extensions-publisher-website"),
                    ButtonKind::Outline,
                    true,
                )
                // action: none, opens the company's site in the browser.
                .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        div()
            .id("market-publisher")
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
            .children(self.render_notes())
            .child(div().flex().child(back))
            .child(header)
            .child(self.render_mixed(rows, empty, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::marketplace::Install;

    fn plugin(name: &str, publisher: Option<&str>) -> PluginEntry {
        PluginEntry {
            id: format!("{name}@x"),
            name: name.into(),
            description: String::new(),
            marketplace: "x".into(),
            category: None,
            installs: 0,
            homepage: None,
            installed: false,
            publisher: publisher.map(str::to_string),
            official: publisher.is_some(),
        }
    }

    fn server(name: &str, official: Option<&str>, website: Option<&str>) -> RegistryServer {
        RegistryServer {
            name: name.into(),
            title: name.into(),
            description: String::new(),
            version: "1".into(),
            website: website.map(str::to_string),
            repository: None,
            installs: Vec::<Install>::new(),
            official: official.map(str::to_string),
        }
    }

    fn skill(source: &str, name: &str) -> SkillEntry {
        SkillEntry {
            id: format!("{source}/{name}"),
            source: source.into(),
            skill_id: name.into(),
            name: name.into(),
            installs: 0,
            description: String::new(),
        }
    }

    #[test]
    fn counts_only_known_companies_most_first() {
        let plugins = [
            plugin("a", Some("Anthropic")),
            plugin("b", Some("Anthropic")),
            plugin("c", Some("Google LLC")),
            plugin("d", Some("obra")),
            plugin("e", None),
        ];
        let got = counts(
            plugins.iter(),
            std::iter::empty(),
            ["cloudflare"].into_iter(),
        );
        assert_eq!(got, [("Anthropic", 2), ("Cloudflare", 1), ("Google", 1)]);
    }

    #[test]
    fn a_company_makes_what_its_name_says() {
        assert!(makes_plugin("Google", &plugin("x", Some("Google LLC"))));
        assert!(makes_plugin("Anthropic", &plugin("x", Some("Anthropic"))));
        assert!(!makes_plugin("Anthropic", &plugin("x", Some("obra"))));
        assert!(!makes_plugin("Anthropic", &plugin("x", None)));
    }

    #[test]
    fn a_link_names_its_company_by_organization_or_domain() {
        assert_eq!(company_of_url("https://github.com/figma/x"), Some("Figma"));
        assert_eq!(company_of_url("https://github.com/obra/x"), None);
        assert_eq!(company_of_url("https://www.figma.com/mcp"), Some("Figma"));
        assert_eq!(company_of_url("https://mcp.figma.com:443/x"), Some("Figma"));
        assert_eq!(company_of_url("https://example.com"), None);
        assert_eq!(host("https://user@www.linear.app/a?b"), Some("linear.app"));
    }

    #[test]
    fn a_plugin_without_an_author_matches_by_its_homepage() {
        let mut p = plugin("x", None);
        p.homepage = Some("https://github.com/anthropics/claude-code".into());
        assert!(makes_plugin("Anthropic", &p));
        p.homepage = Some("https://linear.app/docs".into());
        assert!(makes_plugin("Linear", &p));
        assert!(!makes_plugin("Anthropic", &p));
    }

    #[test]
    fn a_server_matches_by_namespace_domain_or_company() {
        let by_ns = server("com.figma.mcp/mcp", None, None);
        let by_site = server("x/y", None, Some("https://mcp.figma.com"));
        let by_company = server("x/z", Some("Figma"), None);
        let other = server("io.github.obra/y", None, Some("https://example.com"));
        for s in [&by_ns, &by_site, &by_company] {
            assert!(makes_server("Figma", s));
            assert!(!makes_server("GitHub", s));
        }
        assert!(!makes_server("Figma", &other));
    }

    #[test]
    fn skills_and_widgets_match_by_their_github_owner() {
        assert!(makes_skill("Figma", &skill("figma/skills", "a")));
        assert!(!makes_skill("Figma", &skill("obra/skills", "a")));
        assert!(makes_widget("Cloudflare", "Cloudflare"));
        assert!(!makes_widget("Cloudflare", "someone"));
    }

    #[test]
    fn a_page_lists_every_type_its_company_makes() {
        let plugins = [
            plugin("figma", Some("Figma")),
            plugin("other", Some("Sentry")),
        ];
        let servers = [
            server("com.figma.mcp/mcp", None, None),
            server("io.github.obra/z", None, None),
        ];
        let skills = [skill("figma/skills", "a"), skill("obra/skills", "b")];
        let rows = items(
            "Figma",
            plugins.iter(),
            servers.iter(),
            skills.iter(),
            std::iter::empty(),
        );
        let n = mixed::counts(rows.iter().map(Row::item_type));
        assert_eq!(n.all, 3);
        assert_eq!(n.of(mixed::ItemType::Plugin), 1);
        assert_eq!(n.of(mixed::ItemType::Server), 1);
        assert_eq!(n.of(mixed::ItemType::Skill), 1);
        assert_eq!(n.of(mixed::ItemType::Widget), 0);
        let none = items(
            "Zapier",
            plugins.iter(),
            servers.iter(),
            skills.iter(),
            std::iter::empty(),
        );
        assert!(none.is_empty());
    }

    #[test]
    fn a_company_has_a_website_and_a_skills_query() {
        assert_eq!(website("Figma").as_deref(), Some("https://figma.com"));
        assert_eq!(website("Nobody"), None);
        assert_eq!(skill_query("Figma"), Some("figma"));
        assert_eq!(skill_query("Nobody"), None);
    }
}
