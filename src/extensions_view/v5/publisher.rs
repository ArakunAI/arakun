//! A publisher's page: a company and what it makes. For now Browse's list
//! narrowed to them: their plugins, or their MCP servers when they make no
//! plugin. Home's Publishers row counts what each one makes.

use super::*;
use crate::agent::marketplace::RegistryServer;
use crate::agent::publishers;

/// Whether `name` (a company in `publishers`) makes the plugin `p`.
pub(super) fn makes_plugin(name: &str, p: &PluginEntry) -> bool {
    p.publisher
        .as_deref()
        .is_some_and(|by| by == name || publishers::by_name(by) == Some(name))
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
        add(p.publisher.as_deref().and_then(publishers::by_name));
    }
    for s in servers {
        add(s.official.as_deref().and_then(publishers::by_name));
    }
    for a in widget_authors {
        add(publishers::by_org(a));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out
}

impl ExtensionsView {
    pub(super) fn enter_publisher(&mut self, name: &str, cx: &mut Context<Self>) {
        // While the plugin catalog loads, start on Plugins: `render_publisher`
        // moves to their servers once it shows they make no plugin.
        let plugins = self
            .plugin_catalog()
            .is_none_or(|c| c.iter().any(|p| makes_plugin(name, p)));
        if plugins {
            self.show_market(Market::Plugins, cx);
        } else {
            self.show_market(Market::Registry, cx);
            // Browse's own company filter, for the servers they publish.
            self.ms.category = Some(name.to_string());
        }
    }

    pub(super) fn render_publisher(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Page::Publisher(name) = &self.pages.page
            && self.market == Market::Plugins
            && self
                .plugin_catalog()
                .is_some_and(|c| !c.iter().any(|p| makes_plugin(name, p)))
        {
            let name = name.clone();
            self.enter_publisher(&name, cx);
        }
        self.render_market(cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
