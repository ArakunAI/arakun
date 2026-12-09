//! Every connection the app lists: core's (agents, git, the GitHub CLI) and
//! the ones whose code is in the app, such as the Arakun account. A service
//! behind a cargo feature registers here behind the same feature.

use std::sync::Arc;

use crate::arakun_teams::connection::{self as account, ArakunAccount};
use crate::connection::{self, Registry, github::GitHubCli};

#[allow(dead_code)] // Settings › Connections, stacked on this, lists it.
pub fn registry() -> Registry {
    let mut r = connection::registry();
    // The app knows the Arakun account, so its GitHub CLI row can say when
    // the two are different GitHub users.
    r.register(Arc::new(
        GitHubCli::new().with_account(account::github_user()),
    ));
    r.register(Arc::new(ArakunAccount));
    r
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
}
