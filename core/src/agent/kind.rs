use std::collections::BTreeMap;
use std::sync::Mutex;

use gpui::{AnyElement, IntoElement, SharedString, Styled as _, img, px};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::l10n::Text;
use crate::{t, ui};

/// Which agent backs a session. What Arakun knows about each one is in its
/// [`AgentSpec`]: read a field of [`AgentKind::spec`] before adding a `match`.
/// It is stored as its [`AgentKind::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentKind {
    Claude,
    Droid,
    OpenCode,
    /// OpenAI's Codex CLI, signed in with ChatGPT or an API key.
    Codex,
    /// Cognition's Devin CLI, which speaks ACP itself (`devin acp`).
    Devin,
    /// xAI's Grok Build CLI (`grok`), which speaks ACP itself
    /// (`grok agent stdio`). It took over the Cursor CLI (`cursor-agent`) in
    /// November 2026, so its id is still `cursor`.
    GrokBuild,
    /// Google's Antigravity CLI (`agy`), which speaks ACP itself (`agy acp`).
    Antigravity,
    /// Cloudflare Workers AI, run by arakun itself (`workers_ai.rs`).
    WorkersAi,
    /// An agent from the ACP registry (`registry.rs`, ADR 0009).
    Registry(RegistryId),
    /// An agent of a newer Arakun, named by a stored file. Its sessions stay
    /// in the list under their own agent, but nothing can start it here.
    Unknown(UnknownId),
}

/// The id of an agent this build does not know, interned like [`RegistryId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UnknownId(&'static str);

/// A registry agent's id, interned so [`AgentKind`] stays `Copy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RegistryId(&'static str);

impl RegistryId {
    pub fn new(id: &str) -> Self {
        RegistryId(super::registry::intern(id))
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }
}

/// Everything Arakun knows about one agent that is data, not code. Code that
/// has to run something (find the CLI, start it) stays in `launch.rs` and
/// reads this.
#[derive(Debug)]
pub struct AgentSpec {
    /// The name the interface shows.
    pub label: &'static str,
    /// The name it had before, shown under [`AgentSpec::label`] so people
    /// still find it.
    pub formerly: Option<&'static str>,
    /// Stable lowercase id: the serde name, log file names and stored files.
    pub id: &'static str,
    /// Other names [`AgentKind::parse`] takes, lowercase.
    pub aliases: &'static [&'static str],
    /// The program the user installs. Workers AI signs in through OpenCode.
    pub cli: &'static str,
    /// Where to get [`AgentSpec::cli`].
    pub install_url: &'static str,
    /// The arguments after the CLI that sign in, in a terminal.
    pub login: Option<&'static [&'static str]>,
    /// The arguments after the CLI that sign out.
    pub logout: Option<&'static [&'static str]>,
    /// What to do when the agent says it is not authenticated.
    pub login_hint: Text,
    /// The hosts the CLI's sign-in may be sent to (`cli_login::check`).
    pub sign_in_hosts: &'static [&'static str],
    /// Why there is no Arakun account, under the agent's Sign in button. It
    /// says what that button runs.
    pub sign_in_notice: Text,
    /// The pinned npm package of the ACP adapter it runs through, if it does
    /// not speak ACP itself.
    pub adapter: Option<&'static str>,
    /// The variable whose command starts the agent instead.
    pub override_var: Option<&'static str>,
    /// Whether the sidebar's usage card can show its plan's limits. Codex,
    /// Grok Build and Antigravity wait until their plans' limits are read.
    pub plan: bool,
}

const CLAUDE: AgentSpec = AgentSpec {
    label: "Claude Code", // l10n: a product name
    formerly: None,
    id: "claude",
    aliases: &["claude-code", "claude code"], // l10n: names a user types
    cli: "Claude Code",                       // l10n: a product name
    install_url: "https://code.claude.com/docs/en/setup",
    login: Some(&["/login"]),
    logout: Some(&["/logout"]),
    login_hint: Text::Key("agent-kind-login-hint-claude"),
    sign_in_hosts: &["api.anthropic.com"],
    sign_in_notice: Text::Key("agent-kind-sign-in-notice-claude"),
    adapter: Some(super::launch::CLAUDE_ACP_PACKAGE),
    override_var: Some("ARAKUN_CLAUDE_ACP"),
    plan: true,
};

const DROID: AgentSpec = AgentSpec {
    label: "Droid",
    formerly: None,
    id: "droid",
    aliases: &["factory"],
    cli: "Droid",
    install_url: "https://docs.factory.com/cli/getting-started/quickstart",
    // Plain `droid` asks to sign in.
    login: Some(&[]),
    // Droid is signed out from Factory's side.
    logout: None,
    login_hint: Text::Key("agent-kind-login-hint-droid"),
    sign_in_hosts: &["api.factory.ai"],
    sign_in_notice: Text::Key("agent-kind-sign-in-notice-droid"),
    adapter: None,
    override_var: Some("ARAKUN_DROID"),
    plan: true,
};

/// OpenCode's sign-in serves OpenCode and Workers AI alike.
const OPENCODE_NOTICE: Text = Text::Key("agent-kind-sign-in-notice-opencode");

const OPENCODE: AgentSpec = AgentSpec {
    label: "OpenCode",
    formerly: None,
    id: "opencode",
    aliases: &["open-code"],
    cli: "OpenCode",
    install_url: "https://opencode.ai",
    // Asks for a provider and its key.
    login: Some(&["auth", "login"]),
    // Asks which provider.
    logout: Some(&["auth", "logout"]),
    login_hint: Text::Key("agent-kind-login-hint-opencode"),
    sign_in_hosts: &["opencode.ai"],
    sign_in_notice: OPENCODE_NOTICE,
    adapter: None,
    override_var: Some("ARAKUN_OPENCODE_ACP"),
    plan: true,
};

const CODEX: AgentSpec = AgentSpec {
    label: "Codex",
    formerly: None,
    id: "codex",
    aliases: &["chatgpt", "openai"],
    cli: "Codex",
    install_url: "https://github.com/openai/codex",
    // Signs in with ChatGPT in the browser.
    login: Some(&["login"]),
    logout: Some(&["logout"]),
    login_hint: Text::Key("agent-kind-login-hint-codex"),
    // Arakun reads only how Codex is signed in, never its tokens.
    sign_in_hosts: &[],
    sign_in_notice: Text::Key("agent-kind-sign-in-notice-codex"),
    adapter: Some(super::launch::CODEX_ACP_PACKAGE),
    override_var: Some("ARAKUN_CODEX_ACP"),
    plan: false,
};

const DEVIN: AgentSpec = AgentSpec {
    label: "Devin",
    formerly: None,
    id: "devin",
    aliases: &["cognition"],
    cli: "Devin",
    install_url: "https://docs.devin.ai/work-with-devin/devin-cli",
    login: Some(&["auth", "login"]),
    logout: Some(&["auth", "logout"]),
    login_hint: Text::Key("agent-kind-login-hint-devin"),
    // The server `devin auth login` signs in with; `devin_plan` reads the quota there.
    sign_in_hosts: &["server.codeium.com"],
    sign_in_notice: Text::Key("agent-kind-sign-in-notice-devin"),
    adapter: None,
    override_var: Some("ARAKUN_DEVIN_ACP"),
    plan: true,
};

const GROK_BUILD: AgentSpec = AgentSpec {
    label: "Grok Build",      // l10n: a product name
    formerly: Some("Cursor"), // l10n: a product name
    // Stored before the Cursor CLI became Grok Build; kept so sessions load.
    id: "cursor",
    aliases: &["grok", "grok-build", "cursor-agent", "cursor agent"], // l10n: names a user types
    cli: "Grok Build",                                                // l10n: a product name
    install_url: "https://docs.grok.com/build/overview",
    login: Some(&["login"]),
    logout: Some(&["logout"]),
    login_hint: Text::Key("agent-kind-login-hint-grok-build"),
    // Arakun checks only whether Grok Build is signed in.
    sign_in_hosts: &[],
    sign_in_notice: Text::Key("agent-kind-sign-in-notice-grok-build"),
    adapter: None,
    override_var: Some("ARAKUN_GROK_ACP"),
    plan: false,
};

const ANTIGRAVITY: AgentSpec = AgentSpec {
    label: "Antigravity",
    formerly: None,
    id: "antigravity",
    aliases: &["agy", "google-antigravity"],
    cli: "Antigravity",
    install_url: "https://antigravity.google/docs/install?tab=cli",
    // `agy acp --login` rather than plain `agy`: it only signs in and exits,
    // and works without a browser on this computer.
    login: Some(&["acp", "--login"]),
    // agy signs out from inside its own session (`/logout`).
    logout: None,
    login_hint: Text::Key("agent-kind-login-hint-antigravity"),
    // Arakun checks only whether agy's sign-in file is there.
    sign_in_hosts: &[],
    sign_in_notice: Text::Key("agent-kind-sign-in-notice-antigravity"),
    adapter: None,
    override_var: Some("ARAKUN_ANTIGRAVITY_ACP"),
    plan: false,
};

const WORKERS_AI: AgentSpec = AgentSpec {
    label: "Workers AI", // l10n: a product name
    formerly: None,
    id: "workers-ai",
    aliases: &["workersai", "workers ai"], // l10n: names a user types
    cli: "OpenCode",
    install_url: "https://opencode.ai",
    login: Some(&["auth", "login"]),
    logout: None,
    login_hint: Text::Key("agent-kind-login-hint-workers-ai"),
    sign_in_hosts: &["api.cloudflare.com"],
    sign_in_notice: OPENCODE_NOTICE,
    adapter: None,
    // Nothing to start: it runs in arakun (`Connection::in_process`).
    override_var: None,
    plan: false,
};

impl AgentKind {
    /// Every agent, in the order pickers show them.
    pub const ALL: [AgentKind; 8] = [
        AgentKind::Claude,
        AgentKind::Droid,
        AgentKind::OpenCode,
        AgentKind::Codex,
        AgentKind::Devin,
        AgentKind::GrokBuild,
        AgentKind::Antigravity,
        AgentKind::WorkersAi,
    ];

    /// The agents whose plans the sidebar's usage card can show ([`AgentSpec::plan`]).
    pub const WITH_PLAN: [AgentKind; 4] = [
        AgentKind::Claude,
        AgentKind::Droid,
        AgentKind::OpenCode,
        AgentKind::Devin,
    ];

    /// The built-in agents, then the registry's, in the order pickers show them.
    pub fn all() -> Vec<AgentKind> {
        Self::ALL
            .into_iter()
            .chain(
                super::registry::current()
                    .agents
                    .iter()
                    .map(|a| AgentKind::Registry(RegistryId::new(&a.id))),
            )
            .collect()
    }

    /// [`AgentKind::id`] as a file name: `registry:` has a colon, which
    /// Windows does not take, so a registry agent's is `registry-<id>`.
    pub fn file_stem(self) -> std::borrow::Cow<'static, str> {
        match self {
            AgentKind::Registry(id) => format!("registry-{}", id.as_str()).into(),
            _ => self.id().into(),
        }
    }

    /// The registry agent's id, for an agent from the registry.
    pub fn registry_id(self) -> Option<&'static str> {
        match self {
            AgentKind::Registry(id) => Some(id.as_str()),
            _ => None,
        }
    }

    pub fn spec(self) -> &'static AgentSpec {
        match self {
            AgentKind::Claude => &CLAUDE,
            AgentKind::Droid => &DROID,
            AgentKind::OpenCode => &OPENCODE,
            AgentKind::Codex => &CODEX,
            AgentKind::Devin => &DEVIN,
            AgentKind::GrokBuild => &GROK_BUILD,
            AgentKind::Antigravity => &ANTIGRAVITY,
            AgentKind::WorkersAi => &WORKERS_AI,
            AgentKind::Registry(id) => registry_spec(id),
            AgentKind::Unknown(id) => unknown_spec(id),
        }
    }

    pub fn label(self) -> &'static str {
        self.spec().label
    }

    /// Stable lowercase id, used for log file names and persistence.
    pub fn id(self) -> &'static str {
        self.spec().id
    }

    /// The agent a user names: a built-in agent's id, name or alias, or a
    /// registry agent's id (with or without `registry:`) or name.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        if let Some(kind) = Self::ALL.into_iter().find(|kind| {
            let spec = kind.spec();
            spec.id == s || spec.label.eq_ignore_ascii_case(&s) || spec.aliases.contains(&&*s)
        }) {
            return Some(kind);
        }
        if let Some(kind) = Self::stored(&s) {
            return Some(kind);
        }
        super::registry::current()
            .agents
            .iter()
            .find(|a| a.id == s || a.name.eq_ignore_ascii_case(&s))
            .map(|a| AgentKind::Registry(RegistryId::new(&a.id)))
    }

    /// The agent a stored id names exactly. A registry agent's id stays
    /// valid when the registry no longer lists it, so its sessions keep it.
    pub(crate) fn stored(id: &str) -> Option<Self> {
        if let Some(rest) = id.strip_prefix(super::registry::PREFIX) {
            return super::registry::valid_id(rest)
                .then(|| AgentKind::Registry(RegistryId::new(rest)));
        }
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// [`AgentKind::stored`], or for an id only a newer Arakun knows an agent
    /// that keeps it. `None` for what can't be an agent's id.
    fn saved(id: &str) -> Option<Self> {
        Self::stored(id).or_else(|| {
            super::registry::valid_id(id)
                .then(|| AgentKind::Unknown(UnknownId(super::registry::intern(id))))
        })
    }

    /// The agent a stored id names. What can't be an id (and the missing ones
    /// of old files) reads as Droid.
    pub fn from_id(id: &str) -> Self {
        Self::saved(id).unwrap_or(AgentKind::Droid)
    }

    /// Whether this build has the agent, so a session can start on it.
    pub fn is_known(self) -> bool {
        !matches!(self, AgentKind::Unknown(_))
    }

    /// Where to get the agent's CLI. Workers AI runs through OpenCode's sign-in.
    pub fn install_url(self) -> &'static str {
        self.spec().install_url
    }

    /// What to say when the agent's CLI is not on this computer: what is
    /// missing and where to get it, the same wherever it is noticed.
    pub fn missing(self) -> String {
        if !self.is_known() {
            return t!("agent-kind-unknown", agent = self.label()).to_string();
        }
        let spec = self.spec();
        t!("agent-kind-missing", cli = spec.cli, url = spec.install_url).to_string()
    }

    /// What the user should do when the agent says it is not authenticated.
    pub fn login_hint(self) -> SharedString {
        self.spec().login_hint.get()
    }

    /// "Formerly …", for an agent that was renamed: the line under its name.
    pub fn formerly(self) -> Option<SharedString> {
        let name = self.spec().formerly?;
        Some(t!("agent-kind-formerly", name = name))
    }

    /// The same logos the shell draws: Claude's starburst, Factory's mark for Droid,
    /// OpenCode's, Codex's, Devin's, Grok Build's and Antigravity's own; Workers AI gets the Cloudflare tab's globe.
    pub fn icon(self, size: f32) -> AnyElement {
        match self {
            AgentKind::Claude => img("providers/claude.svg")
                .size(px(size))
                .flex_none()
                .into_any_element(),
            AgentKind::Droid => ui::factory_logo(size).into_any_element(),
            AgentKind::OpenCode => ui::opencode_logo(size).into_any_element(),
            AgentKind::Codex => ui::codex_logo(size).into_any_element(),
            AgentKind::Devin => ui::devin_logo(size).into_any_element(),
            AgentKind::GrokBuild => ui::grok_build_logo(size).into_any_element(),
            AgentKind::Antigravity => ui::antigravity_logo(size).into_any_element(),
            AgentKind::WorkersAi => ui::icon("internet", size)
                .text_color(crate::theme::content())
                .into_any_element(),
            AgentKind::Registry(id) if super::registry::has_icon(id.as_str()) => gpui::svg()
                .path(format!(
                    "{}{}.svg",
                    super::registry::ICON_ASSETS,
                    id.as_str()
                ))
                .size(px(size))
                .flex_none()
                .text_color(crate::theme::content())
                .into_any_element(),
            AgentKind::Registry(_) | AgentKind::Unknown(_) => ui::icon("bot", size)
                .text_color(crate::theme::content())
                .into_any_element(),
        }
    }
}

impl Serialize for AgentKind {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for AgentKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let id = std::borrow::Cow::<str>::deserialize(d)?;
        AgentKind::saved(&id).ok_or_else(|| {
            // l10n: a parse error in a stored file, for the log.
            serde::de::Error::custom(format_args!("unknown agent `{id}`"))
        })
    }
}

/// The spec of a registry agent, made from its entry once and kept. One made
/// before the registry was read is made again once it lists the agent.
fn registry_spec(id: RegistryId) -> &'static AgentSpec {
    let mut specs = super::registry::specs()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(&(true, spec)) = specs.get(id.as_str()) {
        return spec;
    }
    let entry = super::registry::entry(id.as_str());
    if let (None, Some(&(false, spec))) = (&entry, specs.get(id.as_str())) {
        return spec;
    }
    let intern = super::registry::intern;
    let (label, url) = match &entry {
        Some(e) => (intern(&e.name), intern(e.url())),
        None => (id.as_str(), "https://agentclientprotocol.com/registry"),
    };
    let spec: &'static AgentSpec = Box::leak(Box::new(AgentSpec {
        label,
        formerly: None,
        id: intern(&format!("{}{}", super::registry::PREFIX, id.as_str())),
        aliases: &[],
        cli: label,
        install_url: url,
        login: None,
        logout: None,
        login_hint: Text::Key("agent-kind-login-hint-registry"),
        sign_in_hosts: &[],
        sign_in_notice: Text::Key("agent-kind-sign-in-notice-registry"),
        adapter: None,
        override_var: None,
        plan: false,
    }));
    specs.insert(id.as_str(), (entry.is_some(), spec));
    spec
}

/// The spec of an agent this build does not know: only its id is known.
fn unknown_spec(id: UnknownId) -> &'static AgentSpec {
    static SPECS: Mutex<BTreeMap<&str, &AgentSpec>> = Mutex::new(BTreeMap::new());
    let mut specs = SPECS.lock().unwrap_or_else(|e| e.into_inner());
    specs.entry(id.0).or_insert_with(|| {
        Box::leak(Box::new(AgentSpec {
            label: id.0,
            formerly: None,
            id: id.0,
            aliases: &[],
            cli: id.0,
            install_url: "https://arakun.ai",
            login: None,
            logout: None,
            login_hint: Text::Key("agent-kind-login-hint-registry"),
            sign_in_hosts: &[],
            sign_in_notice: Text::Key("agent-kind-sign-in-notice-registry"),
            adapter: None,
            override_var: None,
            plan: false,
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_parses_back_from_its_id() {
        for kind in AgentKind::ALL {
            assert_eq!(AgentKind::parse(kind.id()), Some(kind));
            assert_eq!(AgentKind::parse(kind.label()), Some(kind));
            assert_eq!(AgentKind::from_id(kind.id()), kind);
            // The id is the serde name, so stored threads keep their agent.
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.id())
            );
        }
        assert_eq!(AgentKind::parse("Devin"), Some(AgentKind::Devin));
        assert_eq!(AgentKind::parse("cursor-agent"), Some(AgentKind::GrokBuild));
        assert_eq!(AgentKind::parse("grok"), Some(AgentKind::GrokBuild));
        assert_eq!(AgentKind::parse("Cursor"), Some(AgentKind::GrokBuild));
        assert_eq!(AgentKind::parse("agy"), Some(AgentKind::Antigravity));
        assert_eq!(AgentKind::parse("ChatGPT"), Some(AgentKind::Codex));
        assert_eq!(AgentKind::parse("nobody"), None);
    }

    #[test]
    fn with_plan_follows_the_table() {
        let with_plan: Vec<AgentKind> = AgentKind::ALL
            .into_iter()
            .filter(|k| k.spec().plan)
            .collect();
        assert_eq!(AgentKind::WITH_PLAN.as_slice(), with_plan);
    }

    #[test]
    fn a_registry_agent_is_stored_under_its_prefixed_id() {
        let kind = AgentKind::from_id("registry:arakun-test-agent");
        assert_eq!(
            kind,
            AgentKind::Registry(RegistryId::new("arakun-test-agent"))
        );
        assert_eq!(kind.id(), "registry:arakun-test-agent");
        assert_eq!(kind.registry_id(), Some("arakun-test-agent"));
        assert_eq!(AgentKind::parse("registry:arakun-test-agent"), Some(kind));
        let json = serde_json::to_value(kind).unwrap();
        assert_eq!(json, serde_json::json!("registry:arakun-test-agent"));
        assert_eq!(serde_json::from_value::<AgentKind>(json).unwrap(), kind);
        // Not listed: named by its id.
        assert_eq!(kind.label(), "arakun-test-agent");
        assert_eq!(kind.spec().adapter, None);
        // A stored id that is not a folder name reads as Droid.
        assert_eq!(AgentKind::from_id("registry:../x"), AgentKind::Droid);
        assert!(serde_json::from_value::<AgentKind>(serde_json::json!("registry:../x")).is_err());
    }

    #[test]
    fn only_agents_with_an_adapter_need_npm() {
        for kind in AgentKind::ALL {
            let npm = kind.spec().adapter.is_some();
            assert_eq!(
                npm,
                matches!(kind, AgentKind::Claude | AgentKind::Codex),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn an_agent_of_a_newer_arakun_keeps_its_id() {
        let kind: AgentKind = serde_json::from_str("\"future\"").unwrap();
        assert!(!kind.is_known());
        assert_eq!(kind, AgentKind::from_id("future"));
        assert_eq!((kind.id(), kind.label()), ("future", "future"));
        assert_eq!(serde_json::to_string(&kind).unwrap(), "\"future\"");
        assert!(kind.missing().contains("Update Arakun"));
        // Nobody can ask for it by name, and it is in no list.
        assert_eq!(AgentKind::parse("future"), None);
        assert!(!AgentKind::all().contains(&kind));
        // What could not be a file's name is no agent.
        assert!(serde_json::from_str::<AgentKind>("\"../x\"").is_err());
        assert_eq!(AgentKind::from_id(""), AgentKind::Droid);
    }
}
