//! A connection that is a CLI with a sign-in of its own: an agent, `gh`, `cf`,
//! `op`. Arakun keeps no token for it; the CLI says whether it is signed in.

use std::time::Duration;

use gpui::SharedString;

use super::{Connection, Group, Install, Problem, SignIn, SignOut, Status};

pub struct CliConnection {
    pub id: String,
    pub group: Group,
    pub label: SharedString,
    /// The program, found on the agents' PATH.
    pub program: String,
    pub install: Install,
    /// The arguments that succeed when it is signed in (`auth status`).
    pub status: Vec<String>,
    pub sign_in: Option<Vec<String>>,
    pub sign_out: Option<Vec<String>>,
    /// What the CLI prints, in any case, when it has no sign-in.
    pub signed_out: &'static [&'static str],
    /// What it prints when its sign-in ran out.
    pub expired: &'static [&'static str],
    /// How long the status command may take.
    pub limit: Duration,
}

impl Connection for CliConnection {
    fn id(&self) -> &str {
        &self.id
    }

    fn group(&self) -> Group {
        self.group
    }

    fn label(&self) -> SharedString {
        self.label.clone()
    }

    fn check(&self) -> Status {
        let Some(path) = crate::agent::launch::which(&self.program) else {
            return Status::Missing {
                install: self.install.clone(),
            };
        };
        let out = crate::platform::output_within(
            crate::platform::command(path).args(&self.status),
            None,
            self.limit,
        );
        match out {
            Ok(o) if o.status.success() => Status::Ready { who: None },
            Ok(o) => {
                let text = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&o.stderr),
                    String::from_utf8_lossy(&o.stdout)
                );
                match self.classify(&text) {
                    Some(p) => p.status,
                    None => Status::Unknown {
                        why: first_line(&text).into(),
                    },
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Status::Offline,
            Err(e) => Status::Unknown {
                why: e.to_string().into(),
            },
        }
    }

    fn sign_in(&self) -> Option<SignIn> {
        self.sign_in.as_ref().map(|args| SignIn::Terminal {
            program: self.program.clone(),
            args: args.clone(),
        })
    }

    fn sign_out(&self) -> Option<SignOut> {
        self.sign_out.as_ref().map(|args| SignOut::Terminal {
            program: self.program.clone(),
            args: args.clone(),
        })
    }

    fn classify(&self, error: &str) -> Option<Problem> {
        let error = error.to_lowercase();
        let has = |phrases: &[&str]| phrases.iter().any(|p| error.contains(&p.to_lowercase()));
        // Expired first: a CLI whose sign-in ran out often says both.
        let status = if has(self.expired) {
            Status::Expired
        } else if has(self.signed_out) {
            Status::NeedsSignIn
        } else {
            return None;
        };
        Some(Problem {
            connection: self.id.clone(),
            status,
            fix: self.sign_in(),
        })
    }
}

/// The first line with words in it: a CLI's error, without its usage text.
fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli(program: &str, status: &[&str]) -> CliConnection {
        CliConnection {
            id: "test-cli".into(),
            group: Group::Code,
            label: "Test CLI".into(),
            program: program.into(),
            install: Install::Page("https://example.com/install".into()),
            status: status.iter().map(|s| s.to_string()).collect(),
            sign_in: Some(vec!["auth".into(), "login".into()]),
            sign_out: None,
            signed_out: &["not logged in", "run `test auth login`"],
            expired: &["token expired"],
            limit: Duration::from_secs(10),
        }
    }

    #[test]
    fn classify_knows_its_phrases_in_any_case() {
        let c = cli("test", &[]);
        let p = c.classify("Error: Not Logged In.").unwrap();
        assert_eq!(p.connection, "test-cli");
        assert_eq!(p.status, Status::NeedsSignIn);
        assert_eq!(
            p.fix,
            Some(SignIn::Terminal {
                program: "test".into(),
                args: vec!["auth".into(), "login".into()],
            })
        );
        assert_eq!(
            c.classify("401: token expired").unwrap().status,
            Status::Expired
        );
        assert_eq!(c.classify("disk full"), None);
    }

    #[test]
    fn a_missing_program_is_missing() {
        let c = cli("arakun-no-such-cli", &[]);
        assert_eq!(
            c.check(),
            Status::Missing {
                install: Install::Page("https://example.com/install".into())
            }
        );
    }

    #[test]
    fn sign_in_and_out_run_the_program() {
        let c = cli("test", &[]);
        assert!(matches!(c.sign_in(), Some(SignIn::Terminal { program, .. }) if program == "test"));
        assert_eq!(c.sign_out(), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_status_command_decides() {
        assert_eq!(
            cli("sh", &["-c", "exit 0"]).check(),
            Status::Ready { who: None }
        );
        assert_eq!(
            cli("sh", &["-c", "echo 'You are not logged in' >&2; exit 1"]).check(),
            Status::NeedsSignIn
        );
        assert_eq!(
            cli("sh", &["-c", "echo 'token expired'; exit 1"]).check(),
            Status::Expired
        );
        assert_eq!(
            cli("sh", &["-c", "echo 'something odd' >&2; exit 2"]).check(),
            Status::Unknown {
                why: "something odd".into()
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_status_command_that_hangs_is_offline() {
        let mut c = cli("sh", &["-c", "sleep 5"]);
        c.limit = Duration::from_millis(200);
        assert_eq!(c.check(), Status::Offline);
    }
}
