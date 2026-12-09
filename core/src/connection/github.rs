//! The GitHub CLI: the `gh` session the GitHub tab, CI, branches and pull
//! requests read through. Arakun keeps no token for it.

use std::sync::Arc;
use std::time::Duration;

use gpui::SharedString;

use super::cli::CliConnection;
use super::{Connection, Group, Install, Problem, SignIn, SignOut, Status};

pub const ID: &str = "github-cli";

/// Where the GitHub CLI is installed from.
pub const INSTALL_URL: &str = "https://cli.github.com";

/// `gh auth status` checks the token with GitHub; past this it is Offline.
const STATUS_LIMIT: Duration = Duration::from_secs(20);

/// How long `gh api user` may take to say who is signed in.
const USER_LIMIT: Duration = Duration::from_secs(10);

/// The GitHub user another sign-in is, such as the Arakun account's.
pub type OtherUser = Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub struct GitHubCli {
    cli: CliConnection,
    /// The arguments that print the signed-in login.
    user: Vec<String>,
    /// The Arakun account's GitHub user, when the app has the account.
    account: Option<OtherUser>,
}

impl GitHubCli {
    pub fn new() -> Self {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Self {
            cli: CliConnection {
                id: ID.into(),
                group: Group::Code,
                // l10n: a product name.
                label: "GitHub CLI".into(),
                program: "gh".into(),
                install: Install::Page(INSTALL_URL.into()),
                status: args(&["auth", "status"]),
                sign_in: Some(args(&["auth", "login"])),
                sign_out: Some(args(&["auth", "logout"])),
                // What gh prints with no session ("You are not logged into
                // any GitHub hosts. To log in, run: gh auth login") and what
                // a failed call adds ("Try authenticating with: gh auth login").
                signed_out: &["gh auth login", "not logged into any"], // l10n: what gh prints.
                // A token GitHub turned down: it was revoked or ran out.
                expired: &["bad credentials", "token in keyring is invalid"], // l10n: what gh prints.
                limit: STATUS_LIMIT,
            },
            user: args(&["api", "user", "--jq", ".login"]),
            account: None,
        }
    }

    /// Compares `gh`'s user with the Arakun account's, so the row says when
    /// they are different people.
    pub fn with_account(mut self, account: OtherUser) -> Self {
        self.account = Some(account);
        self
    }

    /// The login `gh` is signed in as: one `gh api user`, bounded.
    pub fn user(&self) -> Option<String> {
        let path = crate::agent::launch::which(&self.cli.program)?;
        let out = crate::platform::output_within(
            crate::platform::command(path)
                .args(&self.user)
                .env("GH_PROMPT_DISABLED", "1")
                .env("NO_COLOR", "1"),
            None,
            USER_LIMIT,
        )
        .ok()?;
        let login = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !login.is_empty()).then_some(login)
    }

    /// `gh` is not installed: the problem a call that could not start it has.
    pub fn missing(&self) -> Problem {
        Problem {
            connection: ID.into(),
            status: Status::Missing {
                install: self.cli.install.clone(),
            },
            fix: None,
        }
    }
}

impl Default for GitHubCli {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether two sign-ins are different GitHub users. An account made by email
/// has its address for a login and no GitHub user to compare.
pub fn differ(own: &str, other: &str) -> bool {
    !other.contains('@') && !own.eq_ignore_ascii_case(other)
}

/// What a row says for who it is signed in as, naming the other sign-in when
/// it is someone else. `other_is_cli` says which row this is: the Arakun
/// account's names the GitHub CLI, and the other way round.
pub fn who(own: String, other: Option<&str>, other_is_cli: bool) -> String {
    match other {
        Some(other) if differ(&own, other) => if other_is_cli {
            crate::t!(
                "connection-github-other-user-cli",
                who = own.as_str(),
                other = other
            )
        } else {
            crate::t!(
                "connection-github-other-user-account",
                who = own.as_str(),
                other = other
            )
        }
        .to_string(),
        _ => own,
    }
}

impl Connection for GitHubCli {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Code
    }

    fn label(&self) -> SharedString {
        self.cli.label.clone()
    }

    fn check(&self) -> Status {
        match self.cli.check() {
            Status::Ready { .. } => {
                let account = self.account.as_ref().and_then(|a| a());
                Status::Ready {
                    who: self
                        .user()
                        .map(|login| who(login, account.as_deref(), false)),
                }
            }
            other => other,
        }
    }

    fn sign_in(&self) -> Option<SignIn> {
        self.cli.sign_in()
    }

    fn sign_out(&self) -> Option<SignOut> {
        self.cli.sign_out()
    }

    fn classify(&self, error: &str) -> Option<Problem> {
        self.cli.classify(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Runs `sh`, so only the Unix tests use it.
    #[cfg(unix)]
    fn fake(status: &str, user: &str) -> GitHubCli {
        let mut c = GitHubCli::new();
        c.cli.program = "sh".into();
        c.cli.status = vec!["-c".into(), status.into()];
        c.user = vec!["-c".into(), user.into()];
        c
    }

    #[test]
    fn classify_knows_what_gh_prints() {
        let c = GitHubCli::new();
        let status = |text: &str| c.classify(text).map(|p| p.status);
        assert_eq!(
            status("To get started with GitHub CLI, please run:  gh auth login\n"),
            Some(Status::NeedsSignIn)
        );
        assert_eq!(
            status("You are not logged into any GitHub hosts."),
            Some(Status::NeedsSignIn)
        );
        assert_eq!(
            status("gh: Bad credentials (HTTP 401)\nTry authenticating with:  gh auth login"),
            Some(Status::Expired)
        );
        assert_eq!(
            status("The token in keyring is invalid."),
            Some(Status::Expired)
        );
        assert_eq!(status("gh: Not Found (HTTP 404)"), None);
        let fix = c.classify("gh auth login").unwrap().fix;
        assert_eq!(
            fix,
            Some(SignIn::Terminal {
                program: "gh".into(),
                args: vec!["auth".into(), "login".into()],
            })
        );
    }

    #[test]
    fn missing_offers_the_install_page() {
        let p = GitHubCli::new().missing();
        assert_eq!(p.connection, ID);
        assert_eq!(
            p.status,
            Status::Missing {
                install: Install::Page(INSTALL_URL.into())
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_status_that_hangs_is_offline_not_signed_out() {
        let mut c = fake("sleep 5", "echo octocat");
        c.cli.limit = Duration::from_millis(200);
        assert_eq!(c.check(), Status::Offline);
    }

    #[cfg(unix)]
    #[test]
    fn ready_says_who() {
        assert_eq!(
            fake("exit 0", "echo octocat").check(),
            Status::Ready {
                who: Some("octocat".into())
            }
        );
        // gh api user failing leaves gh signed in, just unnamed.
        assert_eq!(
            fake("exit 0", "exit 1").check(),
            Status::Ready { who: None }
        );
        assert_eq!(
            fake("echo 'gh auth login' >&2; exit 1", "echo octocat").check(),
            Status::NeedsSignIn
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_different_account_user_is_named() {
        let c = fake("exit 0", "echo octocat").with_account(Arc::new(|| Some("hubot".into())));
        let Status::Ready { who: Some(who) } = c.check() else {
            panic!("not ready");
        };
        assert!(who.contains("octocat") && who.contains("hubot"), "{who}");

        let same = fake("exit 0", "echo octocat").with_account(Arc::new(|| Some("OctoCat".into())));
        assert_eq!(
            same.check(),
            Status::Ready {
                who: Some("octocat".into())
            }
        );
    }

    #[test]
    fn users_differ_by_login_not_case_and_never_with_an_email() {
        assert!(differ("octocat", "hubot"));
        assert!(!differ("octocat", "OctoCat"));
        assert!(!differ("octocat", "rik@example.com"));
        assert_eq!(who("octocat".into(), None, true), "octocat");
        assert_eq!(who("octocat".into(), Some("octocat"), true), "octocat");
        let cli = who("octocat".into(), Some("hubot"), true);
        let account = who("octocat".into(), Some("hubot"), false);
        assert_ne!(cli, account);
        assert!(cli.contains("hubot") && account.contains("hubot"));
    }
}
