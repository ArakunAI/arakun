//! Connect on a service's card in a plan the agent drew in the chat. Arakun
//! makes up no integration of its own: the button finds the way to connect
//! that already exists, in this order:
//!
//! 1. An MCP server or claude.ai connector Claude Code already has for the
//!    service (what Settings › Marketplace › Servers lists): its row opens,
//!    and its sign-in starts when it needs one.
//! 2. Otherwise the Marketplace, searched for the service: a Claude Code
//!    plugin first, then the MCP Registry, with the install form open.
//! 3. Otherwise a message in the chat asks the agent to request the key with
//!    `request_secret` (Arakun's MCP server), whose private card takes it. The
//!    plan itself never has a field for a secret.

use std::path::{Path, PathBuf};

use gpui::{Context, Entity, Window};

use super::*;
use crate::agent::Thread;
use crate::agent::claude_ext::{self, Health, Server};
use crate::agent::marketplace::{self, PluginEntry, RegistryServer};
use crate::t;

/// What exists to connect a service with.
#[derive(Debug)]
enum Found {
    /// A server Claude Code has, and whether it needs a sign-in.
    Installed {
        name: String,
        sign_in: bool,
    },
    Plugin(PluginEntry),
    /// The registry's best match, if one is named for the service.
    Registry(Option<RegistryServer>),
    Nothing,
}

/// The words of a name, lower case: `claude.ai Google Calendar` →
/// `claude`, `ai`, `google`, `calendar`.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether `name` is for `service`: every word of the service is a word of
/// the name, or they read the same without spaces (`Google Calendar`,
/// `googlecalendar`). `Git` is not `GitHub`.
fn names(service: &str, name: &str) -> bool {
    let want = words(service);
    if want.is_empty() {
        return false;
    }
    let have = words(name);
    let joined = want.concat();
    want.iter().all(|w| have.contains(w)) || have.contains(&joined) || have.concat() == joined
}

/// Step 1: a server Claude Code has. One that works wins over one that needs
/// a sign-in, so a second, unused connector doesn't ask again.
fn installed(service: &str, servers: &[Server]) -> Option<Found> {
    let mut matching: Vec<&Server> = servers.iter().filter(|s| names(service, &s.name)).collect();
    matching.sort_by_key(|s| match s.health {
        Health::Connected => 0,
        Health::NeedsAuth => 1,
        _ => 2,
    });
    matching.first().map(|s| Found::Installed {
        name: s.name.clone(),
        sign_in: s.health == Health::NeedsAuth,
    })
}

/// Step 2: a plugin named for the service, or what the registry has for it.
fn in_market(service: &str, plugins: &[PluginEntry], registry: &[RegistryServer]) -> Option<Found> {
    let plugin = plugins
        .iter()
        .filter(|p| names(service, &p.name))
        .max_by_key(|p| (p.official, p.installs));
    if let Some(p) = plugin {
        return Some(Found::Plugin(p.clone()));
    }
    if registry.is_empty() {
        return None;
    }
    let named = registry
        .iter()
        .filter(|s| names(service, &s.short_name()) || names(service, &s.title))
        // A known company first, then the service's own namespace (`me.didit`)
        // over someone else's wrapper of it.
        .min_by_key(|s| (s.official.is_none(), !names(service, &s.publisher())))
        .cloned();
    Some(Found::Registry(named))
}

/// Blocking: reads Claude Code's files and asks the registry.
fn find(service: &str, cwd: &Path) -> Found {
    let x = claude_ext::load_quick(cwd);
    if let Some(found) = installed(service, &x.servers) {
        return found;
    }
    let plugins = marketplace::cached_plugins()
        .or_else(|| marketplace::plugins(cwd).ok())
        .unwrap_or_default();
    let registry = match marketplace::search(service, None) {
        Ok((list, _)) => list,
        // Unanswered is not "nothing there": the Marketplace shows the error.
        Err(e) => {
            eprintln!("arakun: connect: the MCP Registry did not answer: {e:#}");
            return in_market(service, &plugins, &[]).unwrap_or(Found::Registry(None));
        }
    };
    in_market(service, &plugins, &registry).unwrap_or(Found::Nothing)
}

impl Shell {
    /// Connect on a plan's card for `service`. `thread` is the chat to ask in
    /// when nothing else connects it; a subagent's view has none.
    pub(super) fn connect_service(
        &mut self,
        env: &Path,
        thread: Option<Entity<Thread>>,
        service: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd: PathBuf = env.to_path_buf();
        let query = service.clone();
        let find = cx.background_spawn(async move { find(&query, &cwd) });
        cx.spawn_in(window, async move |this, cx| {
            let found = find.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.show_found(found, thread, &service, window, cx)
            });
        })
        .detach();
    }

    fn show_found(
        &mut self,
        found: Found,
        thread: Option<Entity<Thread>>,
        service: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ask = matches!(found, Found::Nothing).then_some(thread).flatten();
        if let Some(thread) = ask {
            let prompt = t!("plan-connect-ask", service = service).to_string();
            thread.update(cx, |t, cx| t.send(prompt, cx));
            return;
        }
        self.open_extensions_tab(window, cx);
        self.views.extensions.update(cx, |v, cx| match found {
            Found::Installed { name, sign_in } => v.show_server(&name, sign_in, cx),
            Found::Plugin(p) => v.offer_plugin(&p, cx),
            Found::Registry(s) => v.offer_server(service, s, window, cx),
            Found::Nothing => v.offer_server(service, None, window, cx),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::claude_ext::Scope;

    fn server(name: &str, health: Health, scope: Scope) -> Server {
        Server {
            name: name.into(),
            scope,
            transport: "http".into(),
            target: String::new(),
            headers: Vec::new(),
            env: Vec::new(),
            health,
            rules: Vec::new(),
            diagnosis: None,
        }
    }

    fn plugin(name: &str, official: bool) -> PluginEntry {
        PluginEntry {
            id: format!("{name}@market"),
            name: name.into(),
            description: String::new(),
            marketplace: "market".into(),
            category: None,
            installs: 0,
            homepage: None,
            installed: false,
            publisher: None,
            official,
        }
    }

    fn registry(name: &str, title: &str) -> RegistryServer {
        RegistryServer {
            name: name.into(),
            title: title.into(),
            description: String::new(),
            version: "1".into(),
            website: None,
            repository: None,
            installs: Vec::new(),
            official: None,
        }
    }

    #[test]
    fn names_match_whole_words() {
        assert!(names("Stripe", "claude.ai Stripe"));
        assert!(names("stripe", "plugin:stripe:stripe"));
        assert!(names("Google Calendar", "claude.ai Google Calendar"));
        assert!(names("Google Calendar", "googlecalendar"));
        assert!(!names("Google Calendar", "claude.ai Google Drive"));
        assert!(!names("Git", "claude.ai GitHub"));
        assert!(!names("", "anything"));
    }

    #[test]
    fn an_installed_server_comes_first() {
        let servers = [
            server("claude.ai Gmail", Health::NeedsAuth, Scope::ClaudeAi),
            server("claude.ai Stripe", Health::NeedsAuth, Scope::ClaudeAi),
            server("stripe", Health::Connected, Scope::User),
        ];
        let Some(Found::Installed { name, sign_in }) = installed("Stripe", &servers) else {
            panic!()
        };
        // The one that works, with no sign-in.
        assert_eq!((name.as_str(), sign_in), ("stripe", false));
        let Some(Found::Installed { name, sign_in }) = installed("Gmail", &servers) else {
            panic!()
        };
        assert_eq!((name.as_str(), sign_in), ("claude.ai Gmail", true));
        assert!(installed("Didit", &servers).is_none());
    }

    #[test]
    fn then_the_marketplace() {
        let plugins = [
            plugin("stripe", false),
            plugin("stripe", true),
            plugin("linear", true),
        ];
        let Some(Found::Plugin(p)) = in_market("Stripe", &plugins, &[]) else {
            panic!()
        };
        assert!(p.official);
        let reg = [
            registry("io.github.someone/notes-mcp", "Notes"),
            registry("io.pipeworx/didit", "Didit (Unofficial)"),
            registry("me.didit/didit-mcp-server", "Didit MCP Server"),
        ];
        let Some(Found::Registry(Some(s))) = in_market("Didit", &plugins, &reg) else {
            panic!()
        };
        // The service's own server over a wrapper listed first.
        assert_eq!(s.publisher(), "didit.me");
        // Results, none named for it: the search shows them.
        assert!(matches!(
            in_market("Payroll", &plugins, &reg),
            Some(Found::Registry(None))
        ));
        // Nothing at all: the agent asks for the key.
        assert!(in_market("Payroll", &plugins, &[]).is_none());
    }
}
