//! Arakun's nine categories, the same for plugins, MCP servers and widgets,
//! and the Category page. The catalogs bring their own categories (plugins)
//! or none (servers, widgets), so an item's category is guessed from its
//! name first and its catalog category second.
//!
//! The page itself is a stub for now: Browse's plugin list, narrowed to the
//! category.

use super::*;
use crate::agent::marketplace::{PluginEntry, RegistryServer};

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
}

impl ExtensionsView {
    /// Opens the Category page: for now Browse's plugins in that category.
    pub(super) fn enter_category(&mut self, _cat: Cat, cx: &mut Context<Self>) {
        self.show_market(Market::Plugins, cx);
    }

    pub(super) fn render_category(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.render_market(cx).into_any_element()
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
