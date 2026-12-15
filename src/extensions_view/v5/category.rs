//! Arakun's nine categories, the same for plugins, MCP servers and widgets,
//! and the Category page. The catalogs bring their own categories (plugins)
//! or none (servers, widgets), so an item's category is guessed from its
//! name first and its catalog category second.
//!
//! The page lists every type in one list (`mixed.rs`). An item that fits no
//! category is on no Category page, only in search.

use super::super::widget_index::Card;
use super::mixed::{self, Row};
use super::*;
use crate::agent::marketplace::{PluginEntry, RegistryServer};
use crate::agent::skills_sh::{self, SkillEntry};
use gpui::Role;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::extensions_view) enum Cat {
    Code,
    Issues,
    Deploys,
    Errors,
    Databases,
    Testing,
    Design,
    Docs,
    Security,
}

impl Cat {
    /// In the order Home shows them, three to a line.
    pub(in crate::extensions_view) const ALL: [Cat; 9] = [
        Cat::Code,
        Cat::Issues,
        Cat::Deploys,
        Cat::Errors,
        Cat::Databases,
        Cat::Testing,
        Cat::Design,
        Cat::Docs,
        Cat::Security,
    ];

    pub(in crate::extensions_view) fn label(self) -> SharedString {
        match self {
            Cat::Code => t!("extensions-cat-code"),
            Cat::Issues => t!("extensions-cat-issues"),
            Cat::Deploys => t!("extensions-cat-deploys"),
            Cat::Errors => t!("extensions-cat-errors"),
            Cat::Databases => t!("extensions-cat-databases"),
            Cat::Testing => t!("extensions-cat-testing"),
            Cat::Design => t!("extensions-cat-design"),
            Cat::Docs => t!("extensions-cat-docs"),
            Cat::Security => t!("extensions-cat-security"),
        }
    }

    pub(in crate::extensions_view) fn icon(self) -> &'static str {
        match self {
            Cat::Code => "file-code",
            Cat::Issues => "check-list",
            Cat::Deploys => "cloud-upload",
            Cat::Errors => "activity01",
            Cat::Databases => "server-stack01",
            Cat::Testing => "globe",
            Cat::Design => "paint-board",
            Cat::Docs => "note01",
            Cat::Security => "shield-alert",
        }
    }

    /// Words in a name that place it, checked in this order: a brand or a
    /// specific word wins over a general one ("github" is code, but
    /// "sentry" is errors even in a code plugin).
    const WORDS: [(Cat, &'static [&'static str]); 9] = [
        (
            Cat::Security,
            &[
                "security", "snyk", "semgrep", "auth0", "okta", "vault", "secret", "sonar",
            ],
        ),
        (
            Cat::Errors,
            &[
                "sentry",
                "datadog",
                "grafana",
                "newrelic",
                "dynatrace",
                "pagerduty",
                "monitor",
                "observability",
                "posthog",
                "logs",
            ],
        ),
        (
            Cat::Deploys,
            &[
                "vercel",
                "netlify",
                "cloudflare",
                "aws",
                "gcp",
                "azure",
                "deploy",
                "docker",
                "kubernetes",
                "terraform",
                "hashicorp",
                "digitalocean",
                "railway",
                "heroku",
                "cloud",
            ],
        ),
        (
            Cat::Databases,
            &[
                "supabase",
                "postgres",
                "mysql",
                "mongo",
                "redis",
                "neon",
                "planetscale",
                "prisma",
                "sqlite",
                "database",
                "sql",
                "clickhouse",
                "snowflake",
                "firebase",
                "turso",
            ],
        ),
        (
            Cat::Testing,
            &[
                "playwright",
                "puppeteer",
                "browser",
                "chrome",
                "selenium",
                "cypress",
                "test",
                "browserbase",
            ],
        ),
        (Cat::Design, &["figma", "design", "canva", "ui", "css"]),
        (
            Cat::Issues,
            &[
                "linear",
                "jira",
                "asana",
                "atlassian",
                "trello",
                "todoist",
                "monday",
                "clickup",
                "issue",
                "issues",
                "task",
                "tasks",
                "plan",
                "ticket",
            ],
        ),
        (
            Cat::Docs,
            &[
                "context7",
                "docs",
                "notion",
                "confluence",
                "documentation",
                "readme",
                "wiki",
                "knowledge",
                "memory",
                "md",
            ],
        ),
        (
            Cat::Code,
            &[
                "review",
                "github",
                "gitlab",
                "git",
                "commit",
                "pr",
                "lsp",
                "code",
                "refactor",
                "simplifier",
                "feature",
            ],
        ),
    ];

    /// The category a word of `name` names, else the catalog's `category`.
    pub(in crate::extensions_view) fn guess(name: &str, category: Option<&str>) -> Option<Cat> {
        let hay = name.to_lowercase();
        let words: Vec<&str> = hay
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        for (cat, list) in Cat::WORDS {
            let hit = list.iter().any(|k| match *k {
                // Short words only as a whole word: "pr" is not "prisma".
                "pr" | "ui" | "md" | "aws" | "gcp" | "sql" | "git" | "css" => words.contains(k),
                _ => words.iter().any(|w| w.starts_with(k)),
            });
            if hit {
                return Some(cat);
            }
        }
        match category? {
            "development" | "automation" => Some(Cat::Code),
            "productivity" => Some(Cat::Issues),
            "database" | "migration" => Some(Cat::Databases),
            "monitoring" => Some(Cat::Errors),
            "security" => Some(Cat::Security),
            "deployment" => Some(Cat::Deploys),
            "design" => Some(Cat::Design),
            "testing" => Some(Cat::Testing),
            "learning" => Some(Cat::Docs),
            _ => None,
        }
    }

    pub(in crate::extensions_view) fn of_plugin(p: &PluginEntry) -> Option<Cat> {
        Cat::guess(&p.name, p.category.as_deref())
    }

    pub(in crate::extensions_view) fn of_server(s: &RegistryServer) -> Option<Cat> {
        Cat::guess(&format!("{} {}", s.title, s.short_name()), None)
    }

    pub(in crate::extensions_view) fn of_skill(k: &SkillEntry) -> Option<Cat> {
        Cat::guess(&k.name, None)
    }

    pub(in crate::extensions_view) fn of_widget(c: &Card) -> Option<Cat> {
        Cat::guess(&c.name, None)
    }

    /// The words skills.sh is asked for: it has no list to browse.
    fn skill_query(self) -> &'static str {
        match self {
            Cat::Code => "code review", // l10n: a search word for skills.sh, in English
            Cat::Issues => "issues",
            Cat::Deploys => "deploy",
            Cat::Errors => "monitoring",
            Cat::Databases => "database",
            Cat::Testing => "testing",
            Cat::Design => "design",
            Cat::Docs => "documentation",
            Cat::Security => "security",
        }
    }
}

impl ExtensionsView {
    /// Opens the Category page: reads the catalogs it lists and asks
    /// skills.sh for the category's skills.
    pub(super) fn enter_category(&mut self, cat: Cat, cx: &mut Context<Self>) {
        self.set_kind(Kind::Marketplace, cx);
        self.market = Market::Plugins;
        self.ms.category = None;
        self.ms.selected = None;
        self.ms.installing = None;
        self.pages.type_filter = None;
        // Home scrolled on the same handle; the list starts at its top.
        self.pages.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.open_market(cx);
        if self.pages.cat_skills_for != Some(cat) {
            self.pages.cat_skills.cancel();
            self.pages.cat_skills.data = None;
            self.pages.cat_skills.error = None;
            self.pages.cat_skills_for = Some(cat);
        }
        if self.pages.cat_skills.data.is_none() && !self.pages.cat_skills.loading() {
            self.pages.cat_skills.start(
                cx,
                |this| &mut this.pages.cat_skills,
                async move { skills_sh::search(cat.skill_query()) },
                |this, found, _| match found {
                    Ok(list) => this.pages.cat_skills.data = Some(list),
                    Err(e) => this.pages.cat_skills.error = Some(format!("{e:#}").into()),
                },
            );
        }
    }

    /// Every plugin, MCP server, skill and widget of `cat`, for the list.
    pub(super) fn category_rows(&self, cat: Cat) -> Vec<Row> {
        let mut all: Vec<(Row, Option<Cat>)> = Vec::new();
        for p in self
            .plugin_catalog()
            .into_iter()
            .flatten()
            .filter(|p| self.ms.everything || p.official)
        {
            all.push((Row::Item(Item::Plugin(p.clone())), Cat::of_plugin(p)));
        }
        for s in self.home_servers() {
            let c = Cat::of_server(&s);
            all.push((Row::Item(Item::Server(s)), c));
        }
        if self.pages.cat_skills_for == Some(cat) {
            for k in self.pages.cat_skills.data.iter().flatten() {
                all.push((Row::Item(Item::Skill(k.clone())), Cat::of_skill(k)));
            }
        }
        for c in self.ws.cards.data.iter().flatten() {
            all.push((Row::Widget(Box::new(c.clone())), Cat::of_widget(c)));
        }
        let mut rows = mixed::categorized(all, cat);
        mixed::sort(&mut rows);
        rows
    }

    /// Whether something the page lists is still being read.
    fn category_loading(&self) -> bool {
        self.ms.catalog.loading()
            || self.ws.cards.loading()
            || self.pages.cat_skills.loading()
            || (self.plugin_catalog().is_none() && self.ms.catalog.error.is_none())
    }

    pub(super) fn render_category(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Page::Category(cat) = self.pages.page.clone() else {
            return div().into_any_element();
        };
        let rows = self.category_rows(cat);
        let empty = if self.category_loading() {
            t!("extensions-category-loading")
        } else {
            t!(
                "extensions-category-empty",
                category = cat.label().to_string()
            )
        };
        let back = ui::labelled(
            div().id("market-category-back"),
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
        div()
            .id("market-category")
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(12.))
                    .child(icon(cat.icon(), 18.).text_color(theme::text_subtle()))
                    .child(
                        div()
                            .ty(Type::Title)
                            .text_color(theme::text())
                            .child(cat.label()),
                    ),
            )
            .child(self.render_mixed(rows, empty, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_place_an_item_before_its_catalog_category() {
        assert_eq!(Cat::guess("sentry", Some("development")), Some(Cat::Errors));
        assert_eq!(
            Cat::guess("supabase", Some("database")),
            Some(Cat::Databases)
        );
        assert_eq!(
            Cat::guess("playwright", Some("testing")),
            Some(Cat::Testing)
        );
        assert_eq!(Cat::guess("context7", Some("development")), Some(Cat::Docs));
        assert_eq!(
            Cat::guess("code-review", Some("productivity")),
            Some(Cat::Code)
        );
        assert_eq!(
            Cat::guess("frontend-design", Some("development")),
            Some(Cat::Design)
        );
        assert_eq!(Cat::guess("vercel", Some("deployment")), Some(Cat::Deploys));
        assert_eq!(Cat::guess("linear", None), Some(Cat::Issues));
        assert_eq!(Cat::guess("security-guidance", None), Some(Cat::Security));
    }

    #[test]
    fn short_words_only_match_whole() {
        // "prisma" is a database, not a pull request.
        assert_eq!(Cat::guess("prisma", None), Some(Cat::Databases));
        assert_eq!(Cat::guess("pr-review-toolkit", None), Some(Cat::Code));
        assert_eq!(Cat::guess("uiux", None), None);
    }

    #[test]
    fn the_catalog_category_is_the_fallback() {
        assert_eq!(
            Cat::guess("ralph-loop", Some("development")),
            Some(Cat::Code)
        );
        assert_eq!(Cat::guess("whatever", Some("learning")), Some(Cat::Docs));
        assert_eq!(Cat::guess("whatever", Some("math")), None);
        assert_eq!(Cat::guess("whatever", None), None);
    }

    #[test]
    fn every_category_has_a_label_and_an_icon() {
        for c in Cat::ALL {
            assert!(!c.label().is_empty());
            assert!(!c.icon().is_empty());
        }
    }
}
