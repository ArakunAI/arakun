//! git as a connection: installed, with a name and email to commit with, and
//! the credential failures a push or pull meets, each with its fix.

use std::path::PathBuf;
use std::process::Command;

use gpui::SharedString;

use super::{Connection, Field, Form, Group, Install, Problem, SignIn, Status};
use crate::platform::GIT_LOCAL;

pub const ID: &str = "git";

/// Where git says how to keep a password or token for an HTTPS remote.
const HELPERS: &str = "https://git-scm.com/doc/credential-helpers";

/// The name and email git commits with, from its global config. Empty when unset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub email: String,
}

impl Identity {
    pub fn complete(&self) -> bool {
        !self.name.is_empty() && !self.email.is_empty()
    }
}

/// The name and email git commits with now.
pub fn identity() -> Identity {
    Git::default().identity()
}

pub struct Git {
    program: String,
    /// Read and written instead of the person's global config, for tests.
    global: Option<PathBuf>,
}

impl Default for Git {
    fn default() -> Self {
        Git {
            program: "git".into(),
            global: None,
        }
    }
}

impl Git {
    fn config(&self) -> Command {
        let mut cmd = crate::platform::command(&self.program);
        crate::git::unpinned(&mut cmd);
        if let Some(file) = &self.global {
            cmd.env("GIT_CONFIG_GLOBAL", file);
        }
        cmd.args(["config", "--global"]);
        cmd
    }

    pub fn identity(&self) -> Identity {
        let get = |key: &str| {
            crate::platform::output_within(self.config().arg(key), None, GIT_LOCAL)
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default()
        };
        Identity {
            name: get("user.name"),
            email: get("user.email"),
        }
    }

    fn identity_form(&self) -> SignIn {
        let id = self.identity();
        SignIn::Form(Form {
            fields: vec![
                Field {
                    key: "name",
                    label: crate::t!("connection-git-name"),
                    secret: false,
                    value: id.name,
                },
                Field {
                    key: "email",
                    label: crate::t!("connection-git-email"),
                    secret: false,
                    value: id.email,
                },
            ],
        })
    }

    /// The [`Problem`] in `error`, git's own text. `remote` gives the URL of
    /// the remote it was talking to, asked only when the text doesn't name it.
    pub fn problem(&self, error: &str, remote: impl FnOnce() -> Option<String>) -> Option<Problem> {
        let (status, fix) = match failure(error)? {
            Failure::Credentials(url) => {
                let url = url.or_else(remote);
                let fix = match url.as_deref().and_then(host_of) {
                    Some(Host { host, ssh: false }) if host == "github.com" => SignIn::Terminal {
                        program: "gh".into(),
                        args: vec!["auth".into(), "setup-git".into()],
                    },
                    _ => SignIn::Browser {
                        url: HELPERS.into(),
                    },
                };
                (Status::NeedsSignIn, Some(fix))
            }
            Failure::PublicKey(host) => {
                let host = host.or_else(|| remote().as_deref().and_then(ssh_host));
                (publickey_status(), host.map(ssh_test))
            }
            Failure::HostKey(host) => {
                let host = host.or_else(|| remote().as_deref().and_then(ssh_host));
                let what = match &host {
                    Some(h) => crate::t!("connection-git-host-key", host = h),
                    None => crate::t!("connection-git-host-key-unnamed"),
                };
                (Status::NeedsSetup { what }, host.map(ssh_test))
            }
            Failure::NoIdentity => (
                Status::NeedsSetup {
                    what: crate::t!("connection-git-identity"),
                },
                Some(self.identity_form()),
            ),
        };
        Some(Problem {
            connection: ID.into(),
            status,
            fix,
        })
    }
}

/// A key git over SSH was refused with. On Windows the OpenSSH agent that
/// holds the key is a service that is often off.
fn publickey_status() -> Status {
    #[cfg(windows)]
    {
        Status::NeedsSetup {
            what: crate::t!("connection-git-ssh-agent-windows"),
        }
    }
    #[cfg(not(windows))]
    {
        Status::NeedsSignIn
    }
}

/// `ssh -T git@<host>`: says whether the key works, and asks about a host
/// key it doesn't know yet.
fn ssh_test(host: String) -> SignIn {
    SignIn::Terminal {
        program: "ssh".into(),
        args: vec!["-T".into(), format!("git@{host}")],
    }
}

impl Connection for Git {
    fn id(&self) -> &str {
        ID
    }

    fn group(&self) -> Group {
        Group::Code
    }

    fn label(&self) -> SharedString {
        crate::t!("connection-git")
    }

    fn check(&self) -> Status {
        if crate::agent::launch::which(&self.program).is_none() {
            return Status::Missing {
                install: Install::Page("https://git-scm.com/downloads".into()),
            };
        }
        let id = self.identity();
        if !id.complete() {
            return Status::NeedsSetup {
                what: crate::t!("connection-git-identity"),
            };
        }
        Status::Ready {
            who: Some(id.email),
        }
    }

    fn sign_in(&self) -> Option<SignIn> {
        Some(self.identity_form())
    }

    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString> {
        let get = |key: &str| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map_or("", |(_, v)| v.trim())
        };
        let (name, email) = (get("name"), get("email"));
        if name.is_empty() || email.is_empty() {
            return Err(crate::t!("connection-git-identity-empty"));
        }
        for (key, value) in [("user.name", name), ("user.email", email)] {
            match crate::platform::output_within(self.config().args([key, value]), None, GIT_LOCAL)
            {
                Ok(o) if o.status.success() => {}
                Ok(o) => return Err(String::from_utf8_lossy(&o.stderr).trim().to_string().into()),
                Err(e) => return Err(e.to_string().into()),
            }
        }
        Ok(())
    }

    fn classify(&self, error: &str) -> Option<Problem> {
        self.problem(error, || None)
    }
}

/// What a git failure was about, with the URL or host it named.
#[derive(Debug, PartialEq)]
enum Failure {
    /// An HTTPS remote wanted a user name or password git couldn't ask for,
    /// or turned down the one it had.
    Credentials(Option<String>),
    PublicKey(Option<String>),
    HostKey(Option<String>),
    NoIdentity,
}

fn failure(error: &str) -> Option<Failure> {
    // The text between the quotes after `marker`: git quotes the URL.
    let quoted = |marker: &str| {
        let rest = &error[error.find(marker)? + marker.len()..];
        let rest = rest.trim_start().strip_prefix('\'')?;
        Some(rest[..rest.find('\'')?].to_string())
    };
    if error.contains("Please tell me who you are") {
        return Some(Failure::NoIdentity);
    }
    if error.contains("could not read Username") || error.contains("terminal prompts disabled") {
        return Some(Failure::Credentials(quoted("could not read Username for"))); // l10n: git's own words.
    }
    if error.contains("Authentication failed") {
        return Some(Failure::Credentials(quoted("Authentication failed for"))); // l10n: git's own words.
    }
    if error.contains("Host key verification failed")
        || error.contains("host key is known for")
        || error.contains("authenticity of host")
    {
        let named = quoted("authenticity of host") // l10n: ssh's own words.
            .and_then(|h| h.split(' ').next().map(str::to_string))
            .or_else(|| {
                let rest = &error[error.find("host key is known for ")? + 22..];
                rest.split_whitespace().next().map(str::to_string)
            });
        return Some(Failure::HostKey(named.filter(|h| valid_host(h))));
    }
    if error.contains("Permission denied (publickey") {
        // "git@github.com: Permission denied (publickey)."
        let host = error.lines().find_map(|l| {
            let before = l.split(": Permission denied").next()?;
            let host = before.rsplit('@').next()?.trim();
            (before != l && valid_host(host)).then(|| host.to_string())
        });
        return Some(Failure::PublicKey(host));
    }
    None
}

/// A host name that is safe to put on a command line: letters, digits, dots
/// and dashes, and not an option.
fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

#[derive(Debug, PartialEq)]
struct Host {
    host: String,
    ssh: bool,
}

/// The host of a remote URL, and whether git reaches it over SSH:
/// `https://host/…`, `ssh://user@host:22/…` or `user@host:path`.
fn host_of(url: &str) -> Option<Host> {
    let (ssh, rest) = match url.split_once("://") {
        Some((scheme, rest)) => (scheme == "ssh" || scheme.ends_with("+ssh"), rest),
        None if url.contains(':') => (true, url),
        None => return None,
    };
    let authority = rest.split('/').next()?;
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    valid_host(host).then(|| Host {
        host: host.to_string(),
        ssh,
    })
}

fn ssh_host(url: &str) -> Option<String> {
    host_of(url).filter(|h| h.ssh).map(|h| h.host)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A git whose global config is a new file in a folder of its own.
    fn git_with(config: &str) -> (Git, PathBuf) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "arakun-git-connection-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("gitconfig");
        std::fs::write(&file, config).unwrap();
        (
            Git {
                program: "git".into(),
                global: Some(file),
            },
            dir,
        )
    }

    fn classify(error: &str, remote: Option<&str>) -> Option<Problem> {
        Git::default().problem(error, || remote.map(str::to_string))
    }

    fn terminal(program: &str, args: &[&str]) -> Option<SignIn> {
        Some(SignIn::Terminal {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
        })
    }

    #[test]
    fn no_username_on_github_over_https_sets_up_gh() {
        let p = classify(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
            None,
        )
        .unwrap();
        assert_eq!(p.connection, "git");
        assert_eq!(p.status, Status::NeedsSignIn);
        assert_eq!(p.fix, terminal("gh", &["auth", "setup-git"]));
    }

    #[test]
    fn terminal_prompts_disabled_alone_reads_the_remote() {
        let p = classify(
            "fatal: terminal prompts disabled",
            Some("https://github.com/o/r.git"),
        )
        .unwrap();
        assert_eq!(p.fix, terminal("gh", &["auth", "setup-git"]));
    }

    #[test]
    fn failed_authentication_elsewhere_points_at_credential_helpers() {
        let p = classify(
            "remote: HTTP Basic: Access denied\nfatal: Authentication failed for 'https://gitlab.com/o/r.git/'",
            None,
        )
        .unwrap();
        assert_eq!(p.status, Status::NeedsSignIn);
        assert_eq!(
            p.fix,
            Some(SignIn::Browser {
                url: HELPERS.into()
            })
        );
    }

    #[test]
    fn a_refused_key_tests_ssh_with_the_host() {
        let p = classify(
            "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            None,
        )
        .unwrap();
        assert_eq!(p.fix, terminal("ssh", &["-T", "git@github.com"]));
        #[cfg(not(windows))]
        assert_eq!(p.status, Status::NeedsSignIn);
        #[cfg(windows)]
        assert!(matches!(p.status, Status::NeedsSetup { .. }));
    }

    #[test]
    fn an_unknown_host_key_tests_ssh_with_the_remotes_host() {
        let p = classify(
            "Host key verification failed.\nfatal: Could not read from remote repository.",
            Some("git@git.example.org:o/r.git"),
        )
        .unwrap();
        assert!(matches!(p.status, Status::NeedsSetup { .. }));
        assert_eq!(p.fix, terminal("ssh", &["-T", "git@git.example.org"]));
        let p = classify(
            "No ED25519 host key is known for codeberg.org and you have requested strict checking.\nHost key verification failed.",
            None,
        )
        .unwrap();
        assert_eq!(p.fix, terminal("ssh", &["-T", "git@codeberg.org"]));
    }

    #[test]
    fn a_host_that_looks_like_an_option_is_not_run() {
        let p = classify("-oProxyCommand=x: Permission denied (publickey).", None).unwrap();
        assert_eq!(p.fix, None);
        let p = classify(
            "Host key verification failed.",
            Some("ssh://-oProxyCommand=x/r"),
        )
        .unwrap();
        assert_eq!(p.fix, None);
    }

    #[test]
    fn no_identity_asks_for_one() {
        let (git, dir) = git_with("[user]\n\tname = Ada\n");
        let p = git
            .problem(
                "*** Please tell me who you are.\n\nRun\n\n  git config --global user.email \"you@example.com\"",
                || None,
            )
            .unwrap();
        assert!(matches!(p.status, Status::NeedsSetup { .. }));
        let Some(SignIn::Form(form)) = p.fix else {
            panic!("no form: {:?}", p.fix)
        };
        let values: Vec<(&str, &str)> = form
            .fields
            .iter()
            .map(|f| (f.key, f.value.as_str()))
            .collect();
        assert_eq!(values, [("name", "Ada"), ("email", "")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn other_failures_are_not_recognized() {
        assert_eq!(classify("fatal: not a git repository", None), None);
        assert_eq!(
            classify("! [rejected] main -> main (non-fast-forward)", None),
            None
        );
    }

    #[test]
    fn hosts_of_remote_urls() {
        let h = |u| host_of(u).map(|h| (h.host, h.ssh));
        assert_eq!(
            h("https://github.com/o/r"),
            Some(("github.com".into(), false))
        );
        assert_eq!(
            h("git@github.com:o/r.git"),
            Some(("github.com".into(), true))
        );
        assert_eq!(
            h("ssh://git@host.org:2222/r"),
            Some(("host.org".into(), true))
        );
        assert_eq!(h("/srv/repo.git"), None);
    }

    #[test]
    fn identity_is_read_each_time() {
        let (git, dir) = git_with("");
        assert_eq!(git.identity(), Identity::default());
        assert!(matches!(git.check(), Status::NeedsSetup { .. }));
        std::fs::write(
            git.global.as_ref().unwrap(),
            "[user]\n\tname = Ada\n\temail = ada@example.com\n",
        )
        .unwrap();
        assert_eq!(
            git.check(),
            Status::Ready {
                who: Some("ada@example.com".into())
            }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn submit_writes_the_global_config() {
        let (git, dir) = git_with("");
        assert!(git.submit(&[("name", " "), ("email", "a@b")]).is_err());
        git.submit(&[("name", " Ada Lovelace "), ("email", "ada@example.com")])
            .unwrap();
        assert_eq!(
            git.identity(),
            Identity {
                name: "Ada Lovelace".into(),
                email: "ada@example.com".into()
            }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_git_is_missing() {
        let git = Git {
            program: "arakun-no-such-git".into(),
            global: None,
        };
        assert!(matches!(git.check(), Status::Missing { .. }));
    }
}
