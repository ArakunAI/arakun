//! The ACP registry: agents Arakun does not ship, each with the package that
//! runs it. Arakun runs them as [`AgentKind::Registry`](super::AgentKind) (ADR
//! 0009). The list is fetched from the registry's CDN, kept in
//! `agents/registry.json` and fetched again once it is a day old; offline with
//! nothing kept, there are no registry agents.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

pub const URL: &str = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// How old the kept list may be before it is fetched again.
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// What a stored registry agent's id starts with, so it can't be taken for a
/// built-in agent's.
pub const PREFIX: &str = "registry:";

/// Registry entries for agents Arakun has itself: the built-in one wins.
const BUILT_IN: &[&str] = &[
    "claude-acp",
    "codex-acp",
    "cursor",
    "grok-build",
    "devin",
    "opencode",
    "opencode-v2",
    "antigravity-acp",
    "factory-droid",
];

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub agents: Vec<Entry>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    /// The agent's mark: a monochrome SVG on the registry's CDN.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub distribution: Distribution,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Distribution {
    #[serde(default)]
    pub npx: Option<Package>,
}

/// A package run with `npx`: `name@version`, pinned by the registry.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Package {
    pub package: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl Package {
    /// The package's name without its version: `@scope/name@1.2` is `@scope/name`.
    pub fn name(&self) -> &str {
        match self.package.rfind('@') {
            Some(at) if at > 0 => &self.package[..at],
            _ => &self.package,
        }
    }
}

impl Entry {
    /// Where to read about the agent.
    pub fn url(&self) -> &str {
        self.website
            .as_deref()
            .or(self.repository.as_deref())
            .unwrap_or("https://agentclientprotocol.com/registry")
    }
}

impl Registry {
    pub fn parse(json: &str) -> Result<Self> {
        let mut registry: Registry = serde_json::from_str(json).context("reading the registry")?;
        let mut seen = HashSet::new();
        registry.agents.retain(|a| {
            !BUILT_IN.contains(&a.id.as_str())
                && valid_id(&a.id)
                && a.distribution.npx.is_some()
                && seen.insert(a.id.clone())
        });
        registry.agents.sort_by_key(|a| a.name.to_lowercase());
        Ok(registry)
    }
}

/// An id that is safe as a folder and file name.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn cache_path() -> PathBuf {
    crate::paths::shared(crate::paths::AGENT_REGISTRY)
}

fn current_lock() -> &'static RwLock<Option<Arc<Registry>>> {
    static CURRENT: OnceLock<RwLock<Option<Arc<Registry>>>> = OnceLock::new();
    CURRENT.get_or_init(|| {
        let kept = std::fs::read_to_string(cache_path())
            .ok()
            .and_then(|s| Registry::parse(&s).ok())
            .map(Arc::new);
        RwLock::new(kept)
    })
}

/// The registry as last fetched; empty until it has been.
pub fn current() -> Arc<Registry> {
    current_lock()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// The entry for `id`, if the registry lists it.
pub fn entry(id: &str) -> Option<Entry> {
    current().agents.iter().find(|a| a.id == id).cloned()
}

/// Fetches the registry when the kept copy is missing or a day old, then the
/// icons not kept yet. Blocking.
pub fn refresh() {
    let fresh = std::fs::metadata(cache_path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < MAX_AGE);
    if fresh {
        return;
    }
    // Icons are fetched with the list, so a missing or failing one is tried
    // again a day later, not at every start.
    match fetch() {
        Ok(()) => fetch_icons(),
        Err(e) => eprintln!("arakun: ACP registry: {e:#}"),
    }
}

fn http() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(crate::tls::config())
        .user_agent(concat!("arakun/", env!("ARAKUN_VERSION")))
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn fetch() -> Result<()> {
    let body = http()
        .get(URL)
        .call()?
        .body_mut()
        .with_config()
        .limit(4 << 20)
        .read_to_string()?;
    let registry = Registry::parse(&body)?;
    let path = cache_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::stored::write(&path, body.as_bytes())?;
    *current_lock().write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(registry));
    Ok(())
}

/// Where the registry keeps its icons. Arakun fetches an icon from nowhere else.
const ICON_HOST: &str = "https://cdn.agentclientprotocol.com/";

/// `agents/registry/<id>/icon.svg`: the agent's icon, once fetched.
pub fn icon_path(id: &str) -> PathBuf {
    dir(id).join("icon.svg")
}

/// The asset path [`crate::assets::Assets`] serves [`icon_path`] under, so
/// `svg()` can tint it like the built-in agents' logos.
pub const ICON_ASSETS: &str = "registry-icons/";

/// Whether `id`'s icon is on disk. A found icon is remembered, so drawing a
/// menu checks the disk only for agents whose icon is missing.
pub fn has_icon(id: &str) -> bool {
    static FOUND: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    if found.lock().unwrap_or_else(|e| e.into_inner()).contains(id) {
        return true;
    }
    let there = valid_id(id) && icon_path(id).is_file();
    if there {
        found
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string());
    }
    there
}

/// The bytes of `id`'s icon, for the asset source.
pub fn icon_bytes(id: &str) -> Option<Vec<u8>> {
    valid_id(id)
        .then(|| std::fs::read(icon_path(id)).ok())
        .flatten()
}

/// The most icons one refresh fetches. The registry lists about 50 agents;
/// a list that names far more can't make Arakun fill the disk with icons.
const MAX_ICONS: usize = 100;

/// Fetches the icons of the listed agents that have none on disk yet.
fn fetch_icons() {
    let registry = current();
    let missing = missing_icons(&registry.agents, has_icon);
    if missing.is_empty() {
        return;
    }
    let http = http();
    for (id, url) in missing {
        if let Err(e) = fetch_icon(&http, id, url) {
            eprintln!("arakun: ACP registry: the icon of {id}: {e:#}");
        }
    }
}

/// The ids and icon URLs to fetch: those not on disk, on the registry's own
/// host, at most [`MAX_ICONS`].
fn missing_icons(agents: &[Entry], on_disk: impl Fn(&str) -> bool) -> Vec<(&str, &str)> {
    agents
        .iter()
        .filter(|a| !on_disk(&a.id))
        .filter_map(|a| {
            let url = a.icon.as_deref()?;
            url.starts_with(ICON_HOST).then_some((a.id.as_str(), url))
        })
        .take(MAX_ICONS)
        .collect()
}

fn fetch_icon(http: &ureq::Agent, id: &str, url: &str) -> Result<()> {
    let body = http
        .get(url)
        .call()?
        .body_mut()
        .with_config()
        .limit(256 << 10)
        .read_to_string()?;
    if !looks_like_svg(&body) {
        bail!("not an SVG");
    }
    let path = icon_path(id);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::stored::write(&path, body.as_bytes())?;
    Ok(())
}

/// An SVG document, as far as a glance can tell: anything else (an error
/// page, say) is not kept.
fn looks_like_svg(body: &str) -> bool {
    let head = body.trim_start();
    (head.starts_with("<svg") || head.starts_with("<?xml")) && body.contains("</svg>")
}

/// Interns `s` for the life of the process. Registry ids, names and packages
/// are few and change rarely, so what leaks stays small.
pub(crate) fn intern(s: &str) -> &'static str {
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(&kept) = seen.get(s) {
        return kept;
    }
    let kept: &'static str = Box::leak(s.to_owned().into_boxed_str());
    seen.insert(kept);
    kept
}

/// Specs made so far, by id, with whether the registry had the entry then.
pub(crate) fn specs()
-> &'static Mutex<HashMap<&'static str, (bool, &'static super::kind::AgentSpec)>> {
    static SPECS: OnceLock<Mutex<HashMap<&'static str, (bool, &'static super::kind::AgentSpec)>>> =
        OnceLock::new();
    SPECS.get_or_init(Default::default)
}

/// `agents/registry/<id>`: the agent's installed package.
pub fn dir(id: &str) -> PathBuf {
    crate::paths::shared(crate::paths::AGENT_REGISTRY_AGENTS).join(id)
}

/// The home folder a registry agent runs with, so it keeps its sign-in and
/// settings apart from every other agent's (ADR 0009). It is not under
/// [`dir`]: the sandbox shows every agent the packages, never the homes.
pub fn home(id: &str) -> PathBuf {
    crate::paths::shared(crate::paths::AGENT_HOMES).join(id)
}

/// The variables that point the agent at [`home`].
pub fn home_env(home: &Path) -> Vec<(String, OsString)> {
    let mut env = vec![("HOME".to_string(), home.as_os_str().to_owned())];
    if cfg!(windows) {
        env.push(("USERPROFILE".into(), home.as_os_str().to_owned()));
        env.push((
            "APPDATA".into(),
            home.join("AppData").join("Roaming").into(),
        ));
        env.push((
            "LOCALAPPDATA".into(),
            home.join("AppData").join("Local").into(),
        ));
    } else {
        for (var, sub) in [
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_STATE_HOME", ".local/state"),
            ("XDG_CACHE_HOME", ".cache"),
        ] {
            env.push((var.into(), home.join(sub).into()));
        }
    }
    env
}

/// The program npm installed for `package` under `dir`: the package's only
/// bin, or the one named like the package.
pub fn npm_bin_name(dir: &Path, package: &Package) -> Result<String> {
    let manifest = dir
        .join("node_modules")
        .join(package.name())
        .join("package.json");
    let json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&manifest)
            .with_context(|| format!("reading {}", manifest.display()))?,
    )?;
    bin_name(package.name(), &json["bin"])
}

fn bin_name(package: &str, bin: &serde_json::Value) -> Result<String> {
    let short = package.rsplit('/').next().unwrap_or(package);
    match bin {
        serde_json::Value::String(_) => Ok(short.to_string()),
        serde_json::Value::Object(bins) if bins.len() == 1 => {
            Ok(bins.keys().next().cloned().unwrap_or_default())
        }
        serde_json::Value::Object(bins) if bins.contains_key(short) => Ok(short.to_string()),
        _ => bail!("{package} names no single program to run"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SAMPLE: &str = r#"{
      "version": "1.0.0",
      "agents": [
        {"id": "gemini", "name": "Gemini CLI", "version": "0.72.0",
         "description": "Google's agent", "website": "https://geminicli.com",
         "license": "Apache-2.0",
         "distribution": {"npx": {"package": "@google/gemini-cli@0.72.0", "args": ["--acp"]}}},
        {"id": "goose", "name": "goose", "version": "1.61.1",
         "distribution": {"binary": {"linux-x86_64": {"archive": "https://x/goose.tar.bz2", "cmd": "./goose"}}}},
        {"id": "fast-agent", "name": "fast-agent", "version": "0.10.66",
         "distribution": {"uvx": {"package": "fast-agent-acp==0.10.66"}}},
        {"id": "claude-acp", "name": "Claude Agent", "version": "0.115.0",
         "distribution": {"npx": {"package": "@agentclientprotocol/claude-agent-acp@0.115.0"}}},
        {"id": "../evil", "name": "Evil", "version": "1",
         "distribution": {"npx": {"package": "evil@1"}}},
        {"id": "auggie", "name": "Auggie CLI", "version": "0.37.0",
         "distribution": {"npx": {"package": "@augmentcode/auggie@0.37.0", "args": ["--acp"],
                                  "env": {"AUGMENT_DISABLE_AUTO_UPDATE": "1"}}}}
      ],
      "extensions": []
    }"#;

    #[test]
    fn keeps_the_npx_agents_arakun_does_not_ship() {
        let registry = Registry::parse(SAMPLE).unwrap();
        let ids: Vec<&str> = registry.agents.iter().map(|a| a.id.as_str()).collect();
        // Sorted by name; the binary and uvx agents wait for their own pull requests.
        assert_eq!(ids, ["auggie", "gemini"]);
        let auggie = &registry.agents[0];
        let npx = auggie.distribution.npx.as_ref().unwrap();
        assert_eq!(npx.name(), "@augmentcode/auggie");
        assert_eq!(npx.args, ["--acp"]);
        assert_eq!(npx.env["AUGMENT_DISABLE_AUTO_UPDATE"], "1");
        assert_eq!(auggie.url(), "https://agentclientprotocol.com/registry");
        assert_eq!(registry.agents[1].url(), "https://geminicli.com");
    }

    #[test]
    fn a_package_name_drops_only_its_version() {
        let p = |s: &str| Package {
            package: s.into(),
            args: Vec::new(),
            env: BTreeMap::new(),
        };
        assert_eq!(p("@google/gemini-cli@0.72.0").name(), "@google/gemini-cli");
        assert_eq!(p("cline@3.0.76").name(), "cline");
        assert_eq!(p("@scope/bare").name(), "@scope/bare");
    }

    #[test]
    fn the_program_is_the_single_bin_or_the_one_named_like_the_package() {
        assert_eq!(bin_name("@a/tool", &json!("dist/cli.js")).unwrap(), "tool");
        assert_eq!(bin_name("x", &json!({"x-acp": "a.js"})).unwrap(), "x-acp");
        assert_eq!(
            bin_name("@a/tool", &json!({"tool": "a.js", "other": "b.js"})).unwrap(),
            "tool"
        );
        assert!(bin_name("x", &json!({"a": "a.js", "b": "b.js"})).is_err());
        assert!(bin_name("x", &json!(null)).is_err());
    }

    #[test]
    fn the_private_home_holds_every_config_folder() {
        let home = Path::new("/data/agents/registry/gemini/home");
        let env = home_env(home);
        assert_eq!(env[0], ("HOME".to_string(), home.as_os_str().to_owned()));
        assert!(
            env.iter().all(|(_, v)| Path::new(v).starts_with(home)),
            "{env:?}"
        );
    }

    #[test]
    fn only_an_svg_is_kept_as_an_icon() {
        assert!(looks_like_svg(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><path/></svg>"
        ));
        assert!(looks_like_svg("<?xml version=\"1.0\"?>\n<svg></svg>\n"));
        assert!(!looks_like_svg("<html><body>Not found</body></html>"));
        assert!(!looks_like_svg("<svg"));
    }

    #[test]
    fn icons_come_only_from_the_registry_host_and_only_so_many() {
        let entry = |id: String, icon: &str| Entry {
            id,
            name: "x".into(),
            version: "1".into(),
            description: String::new(),
            website: None,
            repository: None,
            license: None,
            icon: Some(icon.into()),
            distribution: Distribution::default(),
        };
        let ours = |id: &str| format!("{ICON_HOST}registry/v1/latest/{id}.svg");
        let agents = vec![
            entry("kept".into(), &ours("kept")),
            entry("elsewhere".into(), "https://evil.example/x.svg"),
            entry("gemini".into(), &ours("gemini")),
        ];
        let ids: Vec<&str> = missing_icons(&agents, |id| id == "kept")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, ["gemini"]);
        let many: Vec<Entry> = (0..MAX_ICONS + 50)
            .map(|i| entry(format!("a{i}"), &ours("a")))
            .collect();
        assert_eq!(missing_icons(&many, |_| false).len(), MAX_ICONS);
    }

    #[test]
    fn an_icon_is_read_only_for_a_valid_id() {
        assert_eq!(icon_bytes("../evil"), None);
        assert!(!has_icon("../evil"));
    }

    #[test]
    fn interning_gives_the_same_str_back() {
        let a = intern("gemini");
        let b = intern(&String::from("gemini"));
        assert!(std::ptr::eq(a, b));
    }
}
