//! Every connection the app lists: core's (agents, git, the GitHub CLI) and
//! the ones whose code is in the app, such as the Arakun account and the
//! services. A service behind a cargo feature registers here behind the same
//! feature.

pub mod sessions;

use std::sync::Arc;

use crate::arakun_teams::connection::{self as account, ArakunAccount};
use crate::connection::{self, Registry, github::GitHubCli};

pub fn registry() -> Registry {
    let mut r = connection::registry();
    // The app knows the Arakun account, so its GitHub CLI row can say when
    // the two are different GitHub users.
    r.register(Arc::new(
        GitHubCli::new().with_account(account::github_user()),
    ));
    r.register(Arc::new(ArakunAccount));
    r.register(Arc::new(crate::linear::connection::Linear));
    #[cfg(feature = "posthog")]
    r.register(Arc::new(crate::posthog::connection::PostHog));
    r.register(Arc::new(crate::doop::connection::Doop));
    #[cfg(feature = "cloudflare")]
    r.register(Arc::new(
        crate::cloudflare::connection::Cloudflare::default(),
    ));
    r.register(Arc::new(crate::password_manager::OnePassword::new(
        Arc::new(references_used),
    )));
    r.register(Arc::new(
        crate::extensions_view::connection::McpServers::default(),
    ));
    r.register(Arc::new(crate::github::pilot_connection::Pilot));
    r
}

/// Whether a project keeps a saved secret in a password manager.
fn references_used() -> bool {
    crate::state::load()
        .projects
        .iter()
        .flat_map(|p| &p.secrets)
        .any(|s| s.reference.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::Group;

    #[test]
    fn the_account_follows_the_github_cli() {
        let r = registry();
        let code: Vec<&str> = r.in_group(Group::Code).map(|c| c.id()).collect();
        let at = |id| code.iter().position(|c| *c == id);
        assert!(at(connection::github::ID) < at(account::ID), "{code:?}");
        assert!(at(connection::github::ID).is_some());
    }

    #[test]
    fn the_services_are_listed_behind_their_features() {
        let r = registry();
        let ids: Vec<&str> = r.in_group(Group::Services).map(|c| c.id()).collect();
        let mut want = vec!["linear"];
        if cfg!(feature = "posthog") {
            want.push("posthog");
        }
        want.push("doop");
        if cfg!(feature = "cloudflare") {
            want.push("cloudflare");
        }
        want.extend(["1password", "mcp", "arakun-pilot"]);
        assert_eq!(ids, want);
    }
}
