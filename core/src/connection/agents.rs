//! The built-in agents and the registry's, each a [`Connection`]: whether the
//! agent's own CLI is signed in, and what signs it in. Arakun has no account
//! of its own for an agent (`cli_login`), so this only looks at what the CLI
//! keeps, never at a secret's value.

use std::path::PathBuf;

use gpui::SharedString;

use super::{Connection, Field, Form, Group, Install, Problem, SignIn, SignOut, Status};
use crate::agent::auth::{self, How};
use crate::agent::{AgentKind, launch, workers_ai};
use crate::t;

/// What an agent's connection id starts with: "agent:claude".
const PREFIX: &str = "agent:";

/// The connection id of `kind`.
pub fn id(kind: AgentKind) -> String {
    format!("{PREFIX}{}", kind.id())
}

/// The agent a connection id names, if it names one.
pub fn kind(id: &str) -> Option<AgentKind> {
    AgentKind::stored(id.strip_prefix(PREFIX)?)
}

/// One connection per agent, built-in ones first.
pub fn all() -> Vec<AgentConnection> {
    AgentKind::all()
        .into_iter()
        .map(AgentConnection::new)
        .collect()
}

/// Which of the agents a cloud environment's setup signs in have a sign-in on
/// this computer, by id. Reads files; keep it off the main thread.
pub fn signed_in() -> Vec<&'static str> {
    signed_in_of([AgentKind::Claude, AgentKind::Codex].map(AgentConnection::new))
}

fn signed_in_of(agents: impl IntoIterator<Item = AgentConnection>) -> Vec<&'static str> {
    agents
        .into_iter()
        .filter(|a| a.signed_in() == Ok(true))
        .map(|a| a.kind.id())
        .collect()
}

/// Where an agent's sign-in is looked for.
#[derive(Clone, Debug)]
enum Place {
    /// This computer: its home folders, environment and secret store.
    Here,
    /// A home folder and an environment of their own, for the tests. Every
    /// agent counts as installed, and nothing is kept in the secret store.
    #[cfg(test)]
    Folder {
        home: PathBuf,
        vars: std::collections::HashMap<String, String>,
        /// What [`Connection::submit`] kept, by registry agent.
        kept: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, auth::Kept>>>,
    },
}

impl Place {
    /// This user's home folder.
    fn home(&self) -> PathBuf {
        match self {
            Place::Here => crate::platform::home(),
            #[cfg(test)]
            Place::Folder { home, .. } => home.clone(),
        }
    }

    /// The home folder the agents run with (`ARAKUN_AGENT_HOME`).
    fn agent_home(&self) -> PathBuf {
        match self {
            Place::Here => crate::agent::agent_files::home(),
            #[cfg(test)]
            Place::Folder { home, .. } => home.clone(),
        }
    }

    /// A variable of the environment, when it is set and not empty.
    fn var(&self, key: &str) -> Option<String> {
        let value = match self {
            Place::Here => std::env::var(key).ok(),
            #[cfg(test)]
            Place::Folder { vars, .. } => vars.get(key).cloned(),
        };
        value.filter(|v| !v.trim().is_empty())
    }

    fn has_var(&self, keys: &[&str]) -> bool {
        keys.iter().any(|k| self.var(k).is_some())
    }

    fn installed(&self, kind: AgentKind) -> bool {
        match self {
            Place::Here => launch::runs_here(kind),
            #[cfg(test)]
            Place::Folder { .. } => true,
        }
    }

    /// The program that signs `kind` in: the one found here, else its name.
    fn program(&self, kind: AgentKind) -> String {
        let found = match self {
            Place::Here => launch::cli_bin(kind),
            #[cfg(test)]
            Place::Folder { .. } => None,
        };
        found.map_or_else(
            || program_name(kind).to_string(),
            |p| p.display().to_string(),
        )
    }

    /// Keeps the keys typed for a registry agent.
    fn keep_key(&self, id: &str, label: &str, kept: auth::Kept) -> Result<(), String> {
        match self {
            Place::Here => auth::keep(id, label, &kept),
            #[cfg(test)]
            Place::Folder { kept: store, .. } => {
                store.lock().unwrap().insert(id.to_string(), kept);
                Ok(())
            }
        }
    }

    fn workers_ai_kept(&self) -> Option<workers_ai::Credentials> {
        match self {
            Place::Here => workers_ai::kept(),
            #[cfg(test)]
            Place::Folder { .. } => None,
        }
    }
}

/// The name an agent's program has on the PATH.
fn program_name(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "claude",
        AgentKind::Droid => "droid",
        AgentKind::OpenCode | AgentKind::WorkersAi => "opencode",
        AgentKind::Codex => "codex",
        AgentKind::Devin => "devin",
        AgentKind::GrokBuild => "grok",
        AgentKind::Antigravity => "agy",
        AgentKind::Registry(id) => id.as_str(),
        AgentKind::Unknown(_) => kind.id(),
    }
}

pub struct AgentConnection {
    kind: AgentKind,
    id: String,
    place: Place,
}

impl AgentConnection {
    pub fn new(kind: AgentKind) -> Self {
        Self {
            kind,
            id: id(kind),
            place: Place::Here,
        }
    }

    /// Whether the agent's own files or the environment hold a sign-in, or
    /// why Arakun can't tell.
    fn signed_in(&self) -> Result<bool, SharedString> {
        let p = &self.place;
        let home = p.home();
        let var = |k: &str| p.var(k);
        let unseen = || t!("connection-agent-unseen", agent = self.kind.label());
        Ok(match self.kind {
            AgentKind::Claude => {
                let home = p.agent_home();
                crate::agent::plan::has_sign_in_at(&home, var)
                    || crate::agent::claude_auth::access_at(&home, var).is_some()
            }
            AgentKind::Codex => {
                let dir = p
                    .var("CODEX_HOME")
                    .map(PathBuf::from)
                    .filter(|d| d.is_absolute())
                    .unwrap_or_else(|| p.agent_home().join(".codex"));
                crate::agent::agent_files::load_json::<serde_json::Value>(&dir.join("auth.json"))
                    .is_some_and(|v| launch::codex_auth_label(&v).is_some())
                    || p.has_var(&["CODEX_API_KEY", "OPENAI_API_KEY"])
            }
            AgentKind::OpenCode => {
                let data = launch::xdg_dir(
                    p.var("XDG_DATA_HOME").map(Into::into),
                    &home,
                    ".local/share",
                );
                !launch::opencode_providers_in(&data).is_empty()
            }
            AgentKind::Devin => {
                launch::devin_credentials(p.var("XDG_DATA_HOME").map(Into::into), &home).is_file()
                    || p.has_var(&["WINDSURF_API_KEY"])
            }
            AgentKind::GrokBuild => {
                let grok = launch::grok_home(p.var("GROK_HOME").map(Into::into), &home);
                let cursor = launch::cursor_auth_file(
                    std::env::consts::OS,
                    p.var("XDG_CONFIG_HOME").map(Into::into),
                    p.var("APPDATA").map(Into::into),
                    &home,
                );
                std::fs::read(grok.join("auth.json")).is_ok_and(|b| launch::grok_auth_signed_in(&b))
                    || std::fs::read(cursor).is_ok_and(|b| launch::cursor_auth_signed_in(&b))
                    || p.has_var(&launch::GROK_KEY_VARS)
            }
            // agy keeps its sign-in in the system keyring when there is one,
            // which Arakun does not read: no file is no answer.
            AgentKind::Antigravity => {
                if launch::antigravity_token(&home).is_file() || p.has_var(&["GEMINI_API_KEY"]) {
                    true
                } else {
                    return Err(t!("connection-agent-in-keyring", agent = self.kind.label()));
                }
            }
            // droid's login is its own business; plain `droid` asks for it.
            AgentKind::Droid | AgentKind::Registry(_) | AgentKind::Unknown(_) => {
                return Err(unseen());
            }
            AgentKind::WorkersAi => return Err(t!("connection-agent-token-unchecked")),
        })
    }

    /// Workers AI runs in Arakun on a Cloudflare token. Whether the token
    /// works shows only when a session uses it.
    fn workers_ai(&self) -> Status {
        let p = &self.place;
        if p.var("ARAKUN_WORKERS_AI_URL").is_some() {
            return Status::Unknown {
                why: t!("connection-agent-token-unchecked"),
            };
        }
        match workers_ai::credentials_in(&|k| p.var(k), &p.home(), || p.workers_ai_kept()) {
            Ok(_) => Status::Unknown {
                why: t!("connection-agent-token-unchecked"),
            },
            Err(what) => Status::NeedsSetup { what },
        }
    }
}

impl Connection for AgentConnection {
    fn id(&self) -> &str {
        &self.id
    }

    fn group(&self) -> Group {
        Group::Agents
    }

    fn label(&self) -> SharedString {
        self.kind.label().into()
    }

    fn search_text(&self) -> SharedString {
        match self.kind.spec().formerly {
            Some(old) => format!("{} {old}", self.kind.label()).into(),
            None => self.label(),
        }
    }

    fn check(&self) -> Status {
        if self.kind == AgentKind::WorkersAi {
            return self.workers_ai();
        }
        if !self.place.installed(self.kind) {
            return Status::Missing {
                install: Install::Page(self.kind.install_url().into()),
            };
        }
        match self.signed_in() {
            Ok(true) => Status::Ready { who: None },
            Ok(false) => Status::NeedsSignIn,
            // What a registry agent said about its sign-in, while Arakun runs.
            Err(why) => auth::reported(self.kind)
                .filter(|_| matches!(self.kind, AgentKind::Registry(_)))
                .unwrap_or(Status::Unknown { why }),
        }
    }

    fn sign_in(&self) -> Option<SignIn> {
        if self.kind == AgentKind::WorkersAi {
            let kept = self.place.workers_ai_kept();
            return Some(SignIn::Form(Form {
                fields: vec![
                    Field {
                        key: "account",
                        label: t!("connection-workers-ai-account"),
                        secret: false,
                        value: kept.map(|k| k.account).unwrap_or_default(),
                    },
                    Field {
                        key: "token",
                        label: t!("connection-workers-ai-token"),
                        secret: true,
                        value: String::new(),
                    },
                ],
            }));
        }
        if let AgentKind::Registry(_) = self.kind {
            return registry_sign_in(auth::methods(self.kind));
        }
        let args = self.kind.spec().login?;
        Some(SignIn::Terminal {
            program: self.place.program(self.kind),
            args: args.iter().map(|a| a.to_string()).collect(),
        })
    }

    fn sign_out(&self) -> Option<SignOut> {
        if self.kind == AgentKind::WorkersAi {
            return self
                .place
                .workers_ai_kept()
                .is_some()
                .then_some(SignOut::Forget);
        }
        let args = self.kind.spec().logout?;
        Some(SignOut::Terminal {
            program: self.place.program(self.kind),
            args: args.iter().map(|a| a.to_string()).collect(),
        })
    }

    fn forget(&self) {
        if self.kind == AgentKind::WorkersAi {
            workers_ai::forget();
        }
    }

    fn submit(&self, values: &[(&str, &str)]) -> Result<(), SharedString> {
        let get = |key: &str| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.trim())
                .filter(|v| !v.is_empty())
        };
        if let AgentKind::Registry(id) = self.kind {
            let kept = key_typed(&auth::methods(self.kind), &get)
                .ok_or_else(|| t!("connection-agent-key-empty"))?;
            return self
                .place
                .keep_key(id.as_str(), self.kind.label(), kept)
                .map_err(SharedString::from);
        }
        if self.kind != AgentKind::WorkersAi {
            return Err(t!("connection-no-form"));
        }
        let (Some(account), Some(token)) = (get("account"), get("token")) else {
            return Err(t!("connection-workers-ai-empty"));
        };
        workers_ai::keep(account, token).map_err(SharedString::from)
    }

    fn classify(&self, error: &str) -> Option<Problem> {
        Some(Problem {
            connection: self.id.clone(),
            status: said(error)?,
            fix: self.sign_in(),
        })
    }
}

/// What signs a registry agent in: the form of its only key method, else
/// every method it lists, to pick from.
fn registry_sign_in(methods: Vec<auth::Method>) -> Option<SignIn> {
    match methods.as_slice() {
        [] => None,
        [
            auth::Method {
                how: How::Key { vars },
                ..
            },
        ] => Some(SignIn::Form(key_form(vars))),
        _ => Some(SignIn::Acp { methods }),
    }
}

/// The fields of a key method: one per variable the agent reads.
pub fn key_form(vars: &[auth::Var]) -> Form {
    Form {
        fields: vars
            .iter()
            .map(|v| Field {
                // Interned: a few names per agent, kept while Arakun runs.
                key: crate::agent::registry::intern(&v.name),
                label: v.label.clone().unwrap_or_else(|| v.name.clone()).into(),
                secret: v.secret,
                value: String::new(),
            })
            .collect(),
    }
}

/// The key method whose every variable that is not optional was typed, with
/// what was typed for it.
fn key_typed<'a>(
    methods: &[auth::Method],
    get: &dyn Fn(&str) -> Option<&'a str>,
) -> Option<auth::Kept> {
    methods.iter().find_map(|m| {
        let How::Key { vars } = &m.how else {
            return None;
        };
        let mut typed = std::collections::BTreeMap::new();
        for v in vars {
            match get(&v.name) {
                Some(value) => {
                    typed.insert(v.name.clone(), value.to_string());
                }
                None if v.optional => {}
                None => return None,
            }
        }
        Some(auth::Kept {
            method: m.id.clone(),
            vars: typed,
        })
    })
}

/// How an agent's error leaves its sign-in, when it says: the ways Claude
/// Code, Codex and the providers behind them say a sign-in ran out or is
/// missing. The session's footer offers the sign-in for these, and crash
/// reports file them as such.
pub fn said(error: &str) -> Option<Status> {
    let error = error.to_ascii_lowercase();
    let has = |phrases: &[&str]| phrases.iter().any(|p| error.contains(p));
    // Expired first: an expired token is often also "unauthorized".
    if has(EXPIRED) {
        Some(Status::Expired)
    } else if has(SIGNED_OUT) || says_status(&error) {
        Some(Status::NeedsSignIn)
    } else {
        None
    }
}

const EXPIRED: &[&str] = &[
    // l10n: an agent's English error this matches
    "token has expired",
    // l10n: an agent's English error this matches
    "token expired",
    // l10n: an agent's English error this matches
    "session expired",
];

const SIGNED_OUT: &[&str] = &[
    // l10n: an agent's English error this matches
    "is not signed in",
    // l10n: an agent's English error this matches
    "not logged in",
    // l10n: an agent's English error this matches
    "please run /login",
    // l10n: an agent's English error this matches
    "invalid api key",
    // l10n: an agent's English error this matches
    "not authenticated",
    "unauthenticated",
    // l10n: an agent's English error this matches
    "authentication required",
    // l10n: an agent's English error this matches
    "authentication failed",
    // l10n: an agent's English error this matches
    "authentication error",
    // Anthropic's API error type.
    "authentication_error",
    // l10n: an agent's English error this matches
    "auth required",
    // l10n: an agent's English error this matches
    "login required",
    "unauthorized",
    "forbidden",
];

/// An HTTP 401 or 403 standing on its own. A colon keeps `cli.js:403:12` one
/// word, so a line in a stack trace, like a port or an id, is not a status.
fn says_status(said: &str) -> bool {
    said.split(|c: char| c.is_whitespace() || "()[]{},;\"'".contains(c))
        .map(|word| word.trim_end_matches([':', '.']))
        .any(|word| word == "401" || word == "403")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty home folder of its own.
    fn home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "arakun-connection-agents-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(home: &std::path::Path, path: &str, body: &str) {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    fn at(kind: AgentKind, home: &std::path::Path, vars: &[(&str, &str)]) -> AgentConnection {
        AgentConnection {
            kind,
            id: id(kind),
            place: Place::Folder {
                home: home.to_path_buf(),
                vars: vars
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                kept: Default::default(),
            },
        }
    }

    fn ready() -> Status {
        Status::Ready { who: None }
    }

    #[test]
    fn ids_name_the_agent() {
        assert_eq!(id(AgentKind::Claude), "agent:claude");
        assert_eq!(kind("agent:workers-ai"), Some(AgentKind::WorkersAi));
        assert_eq!(kind("agent:nobody"), None);
        assert_eq!(kind("claude"), None);
        assert_eq!(kind("git"), None);
    }

    #[test]
    fn claude_is_signed_in_by_its_files_or_a_key() {
        let h = home("claude");
        assert_eq!(at(AgentKind::Claude, &h, &[]).check(), Status::NeedsSignIn);
        let key = [("ANTHROPIC_API_KEY", "sk-test")];
        assert_eq!(at(AgentKind::Claude, &h, &key).check(), ready());
        write(&h, ".claude.json", r#"{"oauthAccount": {}}"#);
        assert_eq!(at(AgentKind::Claude, &h, &[]).check(), ready());

        let h = home("claude-credentials");
        write(
            &h,
            ".claude/.credentials.json",
            r#"{"claudeAiOauth": {"accessToken": "x"}}"#,
        );
        assert_eq!(at(AgentKind::Claude, &h, &[]).check(), ready());
    }

    #[test]
    fn codex_is_signed_in_by_its_auth_file_or_a_key() {
        let h = home("codex");
        assert_eq!(at(AgentKind::Codex, &h, &[]).check(), Status::NeedsSignIn);
        let key = [("OPENAI_API_KEY", "sk-test")];
        assert_eq!(at(AgentKind::Codex, &h, &key).check(), ready());
        write(&h, ".codex/auth.json", r#"{"auth_mode": "chatgpt"}"#);
        assert_eq!(at(AgentKind::Codex, &h, &[]).check(), ready());
        // CODEX_HOME moves the file.
        let elsewhere = h.join("elsewhere");
        let moved = [("CODEX_HOME", elsewhere.to_str().unwrap())];
        assert_eq!(
            at(AgentKind::Codex, &h, &moved).check(),
            Status::NeedsSignIn
        );
    }

    #[test]
    fn the_agents_signed_in_are_named_by_id() {
        let h = home("signed-in");
        let agents = || [AgentKind::Claude, AgentKind::Codex].map(|k| at(k, &h, &[]));
        assert!(signed_in_of(agents()).is_empty());
        write(&h, ".codex/auth.json", r#"{"auth_mode": "chatgpt"}"#);
        assert_eq!(signed_in_of(agents()), ["codex"]);
        write(&h, ".claude.json", r#"{"oauthAccount": {}}"#);
        assert_eq!(signed_in_of(agents()), ["claude", "codex"]);
    }

    #[test]
    fn opencode_is_signed_in_with_any_provider() {
        let h = home("opencode");
        assert_eq!(
            at(AgentKind::OpenCode, &h, &[]).check(),
            Status::NeedsSignIn
        );
        write(&h, ".local/share/opencode/auth.json", "{}");
        assert_eq!(
            at(AgentKind::OpenCode, &h, &[]).check(),
            Status::NeedsSignIn
        );
        write(
            &h,
            ".local/share/opencode/auth.json",
            r#"{"anthropic": {"type": "api"}}"#,
        );
        assert_eq!(at(AgentKind::OpenCode, &h, &[]).check(), ready());
    }

    #[test]
    fn devin_is_signed_in_by_its_credentials_or_a_key() {
        let h = home("devin");
        assert_eq!(at(AgentKind::Devin, &h, &[]).check(), Status::NeedsSignIn);
        let key = [("WINDSURF_API_KEY", "k")];
        assert_eq!(at(AgentKind::Devin, &h, &key).check(), ready());
        write(&h, ".local/share/devin/credentials.toml", "");
        assert_eq!(at(AgentKind::Devin, &h, &[]).check(), ready());
    }

    #[test]
    fn grok_build_is_signed_in_by_its_auth_file_or_an_xai_key() {
        let h = home("grok");
        assert_eq!(
            at(AgentKind::GrokBuild, &h, &[]).check(),
            Status::NeedsSignIn
        );
        write(&h, ".grok/auth.json", "{}");
        assert_eq!(
            at(AgentKind::GrokBuild, &h, &[]).check(),
            Status::NeedsSignIn
        );
        write(&h, ".grok/auth.json", r#"{"cursor::session": {}}"#);
        assert_eq!(at(AgentKind::GrokBuild, &h, &[]).check(), ready());
        let h = home("grok-key");
        let key = [("XAI_API_KEY", "k")];
        assert_eq!(at(AgentKind::GrokBuild, &h, &key).check(), ready());
    }

    #[test]
    fn the_old_cursor_sign_in_still_counts() {
        let h = home("cursor");
        let file = match std::env::consts::OS {
            "windows" => "AppData/Roaming/Cursor/auth.json",
            "macos" => ".cursor/auth.json",
            _ => ".config/cursor/auth.json",
        };
        assert_eq!(
            at(AgentKind::GrokBuild, &h, &[]).check(),
            Status::NeedsSignIn
        );
        write(&h, file, r#"{"signedOut": true}"#);
        assert_eq!(
            at(AgentKind::GrokBuild, &h, &[]).check(),
            Status::NeedsSignIn
        );
        write(&h, file, "{}");
        assert_eq!(at(AgentKind::GrokBuild, &h, &[]).check(), ready());
        let h = home("cursor-key");
        let key = [("CURSOR_API_KEY", "k")];
        assert_eq!(at(AgentKind::GrokBuild, &h, &key).check(), ready());
    }

    #[test]
    fn antigravity_without_a_file_may_be_in_the_keyring() {
        let h = home("antigravity");
        assert!(matches!(
            at(AgentKind::Antigravity, &h, &[]).check(),
            Status::Unknown { .. }
        ));
        write(&h, ".gemini/antigravity-cli/antigravity-oauth-token", "");
        assert_eq!(at(AgentKind::Antigravity, &h, &[]).check(), ready());
    }

    #[test]
    fn an_agent_that_cant_tell_is_never_ready() {
        let h = home("cant-tell");
        // Even with every file and key the others read.
        write(&h, ".claude.json", r#"{"oauthAccount": {}}"#);
        let key = [("ANTHROPIC_API_KEY", "k"), ("FACTORY_API_KEY", "k")];
        assert!(matches!(
            at(AgentKind::Droid, &h, &key).check(),
            Status::Unknown { .. }
        ));
        let registry = AgentKind::Registry(crate::agent::RegistryId::new("some-agent"));
        assert!(matches!(
            at(registry, &h, &key).check(),
            Status::Unknown { .. }
        ));
    }

    #[test]
    fn workers_ai_without_credentials_needs_setup_with_a_form() {
        let h = home("workers-ai");
        let c = at(AgentKind::WorkersAi, &h, &[]);
        let Status::NeedsSetup { what } = c.check() else {
            panic!("{:?}", c.check());
        };
        assert!(what.contains("CLOUDFLARE_API_TOKEN"), "{what}");
        let Some(SignIn::Form(form)) = c.sign_in() else {
            panic!("no form");
        };
        let keys: Vec<(&str, bool)> = form.fields.iter().map(|f| (f.key, f.secret)).collect();
        assert_eq!(keys, [("account", false), ("token", true)]);
        assert_eq!(c.sign_out(), None);
        assert!(c.submit(&[("account", "abc"), ("token", " ")]).is_err());
    }

    #[test]
    fn workers_ai_with_a_token_cant_tell_if_it_works() {
        let h = home("workers-ai-token");
        let env = [
            ("CLOUDFLARE_API_TOKEN", "t"),
            ("CLOUDFLARE_ACCOUNT_ID", "a"),
        ];
        assert!(matches!(
            at(AgentKind::WorkersAi, &h, &env).check(),
            Status::Unknown { .. }
        ));
        write(
            &h,
            ".local/share/opencode/auth.json",
            r#"{"cloudflare-workers-ai": {"key": "t", "metadata": {"accountId": "a"}}}"#,
        );
        assert!(matches!(
            at(AgentKind::WorkersAi, &h, &[]).check(),
            Status::Unknown { .. }
        ));
    }

    #[test]
    fn sign_in_and_out_run_the_agents_own_commands() {
        let h = home("commands");
        let words = |s: Option<SignIn>| match s {
            Some(SignIn::Terminal { program, args }) => format!("{program} {}", args.join(" ")),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            words(at(AgentKind::GrokBuild, &h, &[]).sign_in()),
            "grok login"
        );
        assert_eq!(
            words(at(AgentKind::Codex, &h, &[]).sign_in()),
            "codex login"
        );
        assert_eq!(
            words(at(AgentKind::Claude, &h, &[]).sign_in()),
            "claude /login"
        );
        assert_eq!(
            at(AgentKind::OpenCode, &h, &[]).sign_out(),
            Some(SignOut::Terminal {
                program: "opencode".into(),
                args: vec!["auth".into(), "logout".into()],
            })
        );
        assert_eq!(at(AgentKind::Antigravity, &h, &[]).sign_out(), None);
    }

    #[test]
    fn a_status_code_counts_only_standing_on_its_own() {
        for e in [
            "HTTP 401",
            "request failed (403)",
            "status: 401",
            "Error 403: org policy",
        ] {
            assert_eq!(said(e), Some(Status::NeedsSignIn), "{e}");
        }
        // A line, port or id that happens to hold the digits.
        for e in [
            "at cli.js:4013:22",
            "at file.js:403:12",
            "listening on port 14030",
            "pid 40311 exited",
        ] {
            assert_eq!(said(e), None, "{e}");
        }
    }

    #[test]
    fn errors_that_mean_the_agent_is_not_signed_in_are_told_apart() {
        for e in [
            "Invalid API key · Please run /login",
            "401 Unauthorized",
            "Error: not logged in",
            "Claude Code is not signed in. Run claude login",
            "403 forbidden: org policy",
            // What the bare "auth" match caught.
            "Authentication required",
            "authentication failed for this request",
            "Not authenticated",
            "UNAUTHENTICATED: request had no credentials",
            r#"{"type":"error","error":{"type":"authentication_error"}}"#,
            "Cloudflare: Authentication error (10000)",
            "auth required",
        ] {
            assert_eq!(said(e), Some(Status::NeedsSignIn), "{e}");
        }
        for e in [
            "file not found",
            "rate limit reached",
            "Codex exited (exit status: 1).",
            // "auth" alone is not a sign-in.
            "the author field is missing",
            "OAuth server metadata for mcp.example.com could not be read",
        ] {
            assert_eq!(said(e), None, "{e}");
        }
    }

    #[test]
    fn an_expired_sign_in_is_told_from_a_missing_one() {
        for e in [
            "OAuth token has expired. Please obtain a new token or refresh your existing token.",
            "401 Unauthorized: token expired",
            "Your session expired, sign in again",
        ] {
            assert_eq!(said(e), Some(Status::Expired), "{e}");
        }
    }

    #[test]
    fn classify_names_the_agent_and_offers_its_sign_in() {
        let h = home("classify");
        let c = at(AgentKind::Devin, &h, &[]);
        let p = c.classify("Error: not logged in").unwrap();
        assert_eq!(p.connection, "agent:devin");
        assert_eq!(p.status, Status::NeedsSignIn);
        assert_eq!(
            p.fix,
            Some(SignIn::Terminal {
                program: "devin".into(),
                args: vec!["auth".into(), "login".into()],
            })
        );
        assert_eq!(c.classify("model gpt-9 not found"), None);
        // Workers AI's fix is its form.
        let w = at(AgentKind::WorkersAi, &h, &[]);
        assert!(matches!(
            w.classify("401 Unauthorized").unwrap().fix,
            Some(SignIn::Form(_))
        ));
    }

    fn registry(id: &str) -> AgentKind {
        AgentKind::Registry(crate::agent::RegistryId::new(id))
    }

    fn methods() -> Vec<auth::Method> {
        auth::parse(&serde_json::json!({"authMethods": [
            {"id": "oauth", "name": "Sign in with Google"},
            {"id": "api-key", "name": "Use an API key", "type": "env_var",
             "vars": [{"name": "FAKE_API_KEY", "label": "API key"},
                      {"name": "FAKE_REGION", "optional": true, "secret": false}]},
        ]}))
    }

    #[test]
    fn a_registry_agents_status_update_changes_its_connection() {
        let kind = registry("connection-status-test");
        let c = at(kind, &home("registry-status"), &[]);
        assert!(matches!(c.check(), Status::Unknown { .. }));
        auth::status_update(kind, &serde_json::json!({"authStatus": {"kind": "none"}}));
        assert_eq!(c.check(), Status::NeedsSignIn);
        auth::status_update(kind, &serde_json::json!({"authStatus": {"kind": "oauth"}}));
        assert_eq!(c.check(), ready());
    }

    #[test]
    fn a_registry_agent_offers_the_methods_it_lists() {
        let kind = registry("connection-methods-test");
        let c = at(kind, &home("registry-methods"), &[]);
        assert_eq!(c.sign_in(), None);
        auth::remember(kind, methods());
        assert_eq!(c.sign_in(), Some(SignIn::Acp { methods: methods() }));
        // Its only method takes a key: the form.
        let key_only: Vec<_> = methods().into_iter().skip(1).collect();
        auth::remember(kind, key_only);
        let Some(SignIn::Form(form)) = c.sign_in() else {
            panic!("{:?}", c.sign_in());
        };
        let keys: Vec<(&str, bool)> = form.fields.iter().map(|f| (f.key, f.secret)).collect();
        assert_eq!(keys, [("FAKE_API_KEY", true), ("FAKE_REGION", false)]);
    }

    #[test]
    fn a_registry_agents_key_is_kept_under_its_own_name() {
        let kind = registry("connection-submit-test");
        auth::remember(kind, methods());
        let c = at(kind, &home("registry-submit"), &[]);
        assert!(c.submit(&[("FAKE_API_KEY", " ")]).is_err());
        c.submit(&[("FAKE_API_KEY", " sk-1 ")]).unwrap();
        let Place::Folder { kept, .. } = &c.place else {
            unreachable!()
        };
        let kept = kept.lock().unwrap();
        let k = &kept["connection-submit-test"];
        assert_eq!(k.method, "api-key");
        assert_eq!(
            k.vars,
            [("FAKE_API_KEY".to_string(), "sk-1".to_string())].into()
        );
    }
}
