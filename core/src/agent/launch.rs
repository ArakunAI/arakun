//! Finding (and, for Claude and Codex, installing) the entry point of each agent:
//! ACP adapters for Claude and Codex, Factory's native `stream-jsonrpc` for Droid
//! unless `ARAKUN_DROID_ACP=1`, and the ACP servers OpenCode, Devin, Grok Build
//! and Antigravity have themselves (`opencode acp`, `devin acp`,
//! `grok agent stdio`, `agy acp`).

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result, anyhow, bail};

use super::AgentKind;

/// Pinned so an adapter release can't change the protocol under us; bump deliberately.
pub const CLAUDE_ACP_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp@0.118.1";
/// The Codex adapter brings a matching `@openai/codex`, so the user's own `codex`
/// can be another version without breaking the protocol between them.
pub const CODEX_ACP_PACKAGE: &str = "@agentclientprotocol/codex-acp@2.6.0";

pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, OsString)>,
    /// Variables of Arakun's own environment the agent must not get (a
    /// Claude seat token, for a session on the sign-in).
    pub unset: Vec<String>,
}

impl LaunchSpec {
    pub fn display(&self) -> String {
        let mut s = self.program.display().to_string();
        for a in &self.args {
            s.push(' ');
            s.push_str(a);
        }
        s
    }
}

pub(crate) fn home() -> PathBuf {
    crate::platform::home()
}

/// `~/.local/share/arakun/agents` (`%LOCALAPPDATA%\arakun\agents` on Windows), where adapters
/// are installed and agent stderr is logged.
pub fn agents_dir() -> PathBuf {
    crate::paths::shared(crate::paths::AGENTS)
}

pub fn log_path(kind: AgentKind) -> PathBuf {
    agents_dir().join(format!("{}.log", kind.file_stem()))
}

/// Opens the agent's log for appending. It moves aside to `<agent>.old.log`
/// once it passes 8 MB, checked as it is written.
pub fn open_log(kind: AgentKind) -> Option<crate::rotate::Writer> {
    crate::rotate::Writer::open(log_path(kind), 8 << 20).ok()
}

/// Apps started from a compositor keybinding often get a bare PATH without
/// `~/.local/bin`, which is where both CLIs install themselves.
fn search_path() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let current: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(login) = crate::platform::login_path_override() {
        // Keep the Arakun shim directory first, then prioritize the freshly
        // resolved login-shell PATH ahead of cached startup entries.
        for dir in current.iter().filter(|d| d.ends_with("arakun/bin")) {
            if !dirs.contains(dir) {
                dirs.push(dir.clone());
            }
        }
        for dir in std::env::split_paths(login) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    for dir in current {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    for extra in extra_dirs() {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    dirs
}

#[cfg(not(windows))]
fn extra_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![home().join(".local/bin")];
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/opt/homebrew/sbin"));
    }
    dirs.push(PathBuf::from("/usr/local/bin"));
    dirs.push(PathBuf::from("/usr/bin"));
    dirs
}

/// Where the CLIs land on Windows when the installer's PATH change has not reached arakun
/// yet: Factory's installer, `npm install -g`, Claude Code's native installer,
/// Grok Build's and Antigravity's.
#[cfg(windows)]
fn extra_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        home().join(".local").join("bin"),
        home().join("bin"),
        home().join(".grok").join("bin"),
    ];
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("agy").join("bin"));
    }
    // rustup puts it on the user PATH in the registry, which an Arakun started
    // earlier never reads: without it an agent's shell has no cargo.
    dirs.push(cargo_bin(&home(), std::env::var_os("CARGO_HOME")));
    dirs
}

/// Where rustup puts cargo: `CARGO_HOME`'s bin, by default `~/.cargo/bin`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn cargo_bin(home: &Path, cargo_home: Option<OsString>) -> PathBuf {
    cargo_home
        .filter(|h| !h.is_empty())
        .map_or_else(|| home.join(".cargo"), PathBuf::from)
        .join("bin")
}

pub fn child_path_env() -> OsString {
    std::env::join_paths(search_path()).unwrap_or_default()
}

fn is_executable(path: &Path) -> bool {
    crate::platform::is_executable(path)
}

/// The CLI the user installed for `kind`, the one that signs in and out:
/// for Claude the user's `claude`, else the binary bundled with the adapter's
/// SDK (both share `~/.claude`); for Workers AI, OpenCode.
pub fn cli_bin(kind: AgentKind) -> Option<PathBuf> {
    match kind {
        AgentKind::Claude => claude_cli(),
        AgentKind::Droid => droid_bin().ok(),
        AgentKind::OpenCode | AgentKind::WorkersAi => opencode_bin().ok(),
        AgentKind::Codex => codex_cli(),
        AgentKind::Devin => devin_bin().ok(),
        AgentKind::GrokBuild => grok_bin().ok(),
        AgentKind::Antigravity => agy_bin().ok(),
        AgentKind::Registry(_) | AgentKind::Unknown(_) => None,
    }
}

/// The agents a session can start on here: what a server tells the app and
/// phones to offer in its folders.
pub fn runnable() -> Vec<AgentKind> {
    let npm = which("npm").is_some();
    AgentKind::all()
        .into_iter()
        .filter(|&kind| runs_with(kind, npm))
        .collect()
}

/// Whether a session can start on `kind` here (see [`runnable`]).
pub fn runs_here(kind: AgentKind) -> bool {
    runs_with(kind, which("npm").is_some())
}

fn runs_with(kind: AgentKind, npm: bool) -> bool {
    let overridden = kind
        .spec()
        .override_var
        .is_some_and(|v| names_program(std::env::var(v).ok().as_deref()));
    could_run(kind, cli_bin(kind).is_some(), npm, overridden)
}

/// Whether `kind` starts here: its CLI is installed or replaced by an
/// override, or Arakun installs its adapter (or the registry's package) with
/// npm. Workers AI is run by Arakun itself and needs neither.
fn could_run(kind: AgentKind, cli: bool, npm: bool, overridden: bool) -> bool {
    let npm_installs = kind.spec().adapter.is_some() || kind.registry_id().is_some();
    kind == AgentKind::WorkersAi || cli || overridden || (npm && npm_installs)
}

/// The interactive sign-in for `kind`, to run in a terminal: [`cli_bin`]
/// with the agent's [`AgentSpec::login`](super::kind::AgentSpec::login).
pub fn login_command(kind: AgentKind) -> Option<Vec<String>> {
    let args = kind.spec().login?;
    Some(command_line(&cli_bin(kind)?, args))
}

/// [`login_command`] as one line for a shell on this computer: what a
/// server tells the app to run in a terminal here.
pub fn login_shell_line(kind: AgentKind) -> Option<String> {
    Some(shell_line(&login_command(kind)?))
}

/// `words` as one line for a shell, each quoted where it needs it.
pub fn shell_line(words: &[String]) -> String {
    let words: Vec<String> = words.iter().map(|w| shell_quote(w)).collect();
    words.join(" ")
}

/// The interactive sign-out for `kind`, to run in a terminal, if its CLI has one.
pub fn logout_command(kind: AgentKind) -> Option<Vec<String>> {
    let args = kind.spec().logout?;
    Some(command_line(&cli_bin(kind)?, args))
}

fn command_line(bin: &Path, args: &[&str]) -> Vec<String> {
    std::iter::once(bin.display().to_string())
        .chain(args.iter().map(|a| a.to_string()))
        .collect()
}

/// The user's `claude`, else the binary bundled with the adapter's SDK; both share `~/.claude`.
pub fn claude_cli() -> Option<PathBuf> {
    which("claude").or_else(|| {
        bundled_claude_candidates()?
            .into_iter()
            .find(|p| is_executable(p))
    })
}

/// The user's `codex`, else the one installed with the adapter. Both keep the
/// sign-in in `~/.codex` (or `CODEX_HOME`), so either one signs the adapter in.
pub fn codex_cli() -> Option<PathBuf> {
    which("codex").or_else(|| Some(codex_bundled_cli()).filter(|p| is_executable(p)))
}

fn codex_dir() -> PathBuf {
    agents_dir().join("codex")
}

/// npm writes a `.cmd` launcher for every bin on Windows; the bare name there is a sh script.
fn npm_bin(dir: &Path, name: &str) -> PathBuf {
    let name = if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_string()
    };
    dir.join("node_modules").join(".bin").join(name)
}

fn codex_adapter_bin() -> PathBuf {
    npm_bin(&codex_dir(), "codex-acp")
}

fn codex_bundled_cli() -> PathBuf {
    npm_bin(&codex_dir(), "codex")
}

/// How Codex is signed in, from the `auth_mode` of its `auth.json`: "ChatGPT"
/// or "API key". Reads that one key, never the tokens.
pub fn codex_sign_in() -> Option<&'static str> {
    let dir = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| super::agent_files::home().join(".codex"));
    let v: serde_json::Value = super::agent_files::load_json(&dir.join("auth.json"))?;
    codex_auth_label(&v)
}

/// The variable that holds Codex's API key when only the environment has one:
/// `CODEX_API_KEY` or `OPENAI_API_KEY`. Names it, never reads the key out.
pub fn codex_env_key() -> Option<&'static str> {
    ["CODEX_API_KEY", "OPENAI_API_KEY"]
        .into_iter()
        .find(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

pub(crate) fn codex_auth_label(auth: &serde_json::Value) -> Option<&'static str> {
    match auth["auth_mode"].as_str() {
        Some(m) if m.eq_ignore_ascii_case("chatgpt") => Some("ChatGPT"),
        Some(m) if m.eq_ignore_ascii_case("apikey") => Some("API key"),
        Some(_) => Some("Signed in"),
        // Older files have no mode: tokens mean ChatGPT, a key means a key.
        None if auth["tokens"].is_object() => Some("ChatGPT"),
        None if auth["OPENAI_API_KEY"].is_string() => Some("API key"),
        None => None,
    }
}

/// Codex takes the arakun hint as `developer_instructions`, which the adapter
/// reads from the JSON in `CODEX_CONFIG`. A value the user set keeps its keys;
/// instructions of their own come first.
fn codex_hint_env(cwd: Option<&Path>) -> Option<(String, OsString)> {
    const VAR: &str = "CODEX_CONFIG";
    let hint = agent_hint(AgentKind::Codex, cwd)?;
    let config = codex_config(std::env::var(VAR).ok().as_deref(), &hint)?;
    Some((VAR.to_string(), config.to_string().into()))
}

/// `None` when the user's `CODEX_CONFIG` is not a JSON object: theirs wins over the hint.
fn codex_config(theirs: Option<&str>, hint: &str) -> Option<serde_json::Value> {
    let mut config = match theirs {
        Some(raw) => serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .filter(serde_json::Value::is_object)?,
        None => serde_json::json!({}),
    };
    let text = match config["developer_instructions"].as_str() {
        Some(own) if !own.trim().is_empty() => format!("{own}\n\n{hint}"),
        _ => hint.to_string(),
    };
    config["developer_instructions"] = text.into();
    Some(config)
}

/// Adds an MCP server to the config Codex gets in `CODEX_CONFIG`: the hint's
/// value when there is one, else the user's own. A user value that is not a
/// JSON object is left alone, and so is a server of theirs with this name.
pub(super) fn codex_add_mcp(spec: &mut LaunchSpec, name: &str, server: serde_json::Value) {
    const VAR: &str = "CODEX_CONFIG";
    let at = spec.env.iter().position(|(k, _)| k == VAR);
    let raw = match at {
        Some(i) => spec.env[i].1.to_str().map(str::to_string),
        None => std::env::var(VAR).ok(),
    };
    let Some(config) = codex_config_with_mcp(raw.as_deref(), name, server) else {
        return;
    };
    let value = OsString::from(config.to_string());
    match at {
        Some(i) => spec.env[i].1 = value,
        None => spec.env.push((VAR.to_string(), value)),
    }
}

fn codex_config_with_mcp(
    raw: Option<&str>,
    name: &str,
    server: serde_json::Value,
) -> Option<serde_json::Value> {
    let mut config = match raw {
        Some(raw) => serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .filter(serde_json::Value::is_object)?,
        None => serde_json::json!({}),
    };
    if !config["mcp_servers"].is_object() {
        config["mcp_servers"] = serde_json::json!({});
    }
    if config["mcp_servers"].get(name).is_none() {
        config["mcp_servers"][name] = server;
    }
    Some(config)
}

/// Where the adapter's SDK keeps the Claude Code binary for this platform: one
/// npm optional dependency per platform, with a musl twin on Linux. `None` when
/// arakun does not know the package name for this OS or CPU.
fn bundled_claude_candidates() -> Option<Vec<PathBuf>> {
    let os = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        "linux" => "linux",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let exe = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    let base = agents_dir().join("node_modules").join("@anthropic-ai");
    let mut pkgs = vec![format!("claude-agent-sdk-{os}-{arch}")];
    if os == "linux" {
        pkgs.push(format!("claude-agent-sdk-{os}-{arch}-musl"));
    }
    Some(pkgs.into_iter().map(|p| base.join(p).join(exe)).collect())
}

/// The Claude Code binary to run directly: `CLAUDE_CODE_EXECUTABLE`, the one
/// bundled with the adapter, or one on the PATH. It signs in with the user's
/// Claude account (OAuth), so calls through it count against their plan.
pub fn claude_code_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CLAUDE_CODE_EXECUTABLE") {
        return Some(PathBuf::from(p));
    }
    newer_installed_claude()
        .or_else(|| {
            bundled_claude_candidates()?
                .into_iter()
                .find(|p| is_executable(p))
        })
        .or_else(|| which("claude"))
}

/// The Claude Code on the PATH when it is newer than the one bundled with the
/// adapter. The adapter's model list is that binary's, so a model Claude Code
/// added since the pinned adapter (Opus 5.6) shows up once the user updates it.
fn newer_installed_claude() -> Option<PathBuf> {
    let bundled = bundled_claude_version()?;
    let cli = which(if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    })?;
    let out = crate::platform::output_within(
        crate::platform::command(&cli).arg("--version"),
        None,
        std::time::Duration::from_secs(5),
    )
    .ok()
    .filter(|o| o.status.success())?;
    let installed = version_parts(
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()?,
    )?;
    (installed > bundled).then_some(cli)
}

/// The Claude Code version the adapter's SDK bundles, from its `package.json`.
fn bundled_claude_version() -> Option<Vec<u64>> {
    bundled_claude_version_in(&agents_dir())
}

fn bundled_claude_version_in(agents: &Path) -> Option<Vec<u64>> {
    // npm puts the SDK under the adapter or beside it. Node looks under it first.
    let json = ["node_modules/@agentclientprotocol/claude-agent-acp", ""]
        .iter()
        .find_map(|dir| {
            let sdk = "node_modules/@anthropic-ai/claude-agent-sdk/package.json";
            std::fs::read(agents.join(dir).join(sdk)).ok()
        })?;
    let v: serde_json::Value = serde_json::from_slice(&json).ok()?;
    version_parts(v["claudeCodeVersion"].as_str()?)
}

/// `2.1.354` → `[2, 1, 354]`; `None` for anything that isn't dotted numbers.
fn version_parts(v: &str) -> Option<Vec<u64>> {
    v.split('.').map(|p| p.parse().ok()).collect()
}

/// Whether the adapter will find a Claude Code binary to run. npm skips optional
/// dependencies under `omit=optional`, and antivirus software sometimes removes
/// the `.exe`; the adapter then fails every session with "native binary not found".
fn claude_binary_ok() -> bool {
    std::env::var_os("CLAUDE_CODE_EXECUTABLE").is_some()
        || bundled_claude_candidates().is_none_or(|c| c.iter().any(|p| is_executable(p)))
}

pub fn which(name: &str) -> Option<PathBuf> {
    if crate::platform::is_path(name) {
        let p = PathBuf::from(name);
        let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
        let file = p.file_name()?.to_string_lossy().into_owned();
        return crate::platform::find_in([dir], &file);
    }
    crate::platform::find_in(search_path(), name)
}

/// Whether an override variable names a program. A blank one is ignored, so it
/// must not skip the install prompt either.
fn names_program(raw: Option<&str>) -> bool {
    raw.is_some_and(|r| r.split_whitespace().next().is_some())
}

fn from_override(var: &str) -> Option<Result<LaunchSpec>> {
    let raw = std::env::var(var).ok()?;
    let mut parts = raw.split_whitespace();
    let program = parts.next()?;
    let args = parts.map(str::to_string).collect();
    Some(
        which(program)
            .ok_or_else(|| anyhow!("{var}={raw}: `{program}` is not an executable"))
            .map(|program| LaunchSpec {
                program,
                args,
                env: Vec::new(),
                unset: Vec::new(),
            }),
    )
}

/// Droid speaks its own `stream-jsonrpc` protocol unless `ARAKUN_DROID_ACP` asks
/// for the old ACP bridge (`droid exec --output-format acp`).
pub fn droid_native() -> bool {
    !crate::env_flag::on("ARAKUN_DROID_ACP")
}

pub fn droid_bin() -> Result<PathBuf> {
    let name = std::env::var("ARAKUN_DROID_BIN").unwrap_or_else(|_| "droid".into());
    which(&name).ok_or_else(|| {
        anyhow!(
            "`{name}` was not found on PATH or in ~/.local/bin. Install Factory's Droid CLI first ({}).",
            AgentKind::Droid.install_url()
        )
    })
}

/// `droid exec` in stream-jsonrpc mode. `ARAKUN_DROID_BIN` picks another binary.
/// `cwd` is where the session works: its project's memory goes in the hint.
pub fn resolve_droid_native(cwd: Option<&Path>) -> Result<LaunchSpec> {
    Ok(LaunchSpec {
        program: droid_bin()?,
        args: [
            "exec",
            "--input-format",
            "stream-jsonrpc",
            "--output-format",
            "stream-jsonrpc",
        ]
        .map(String::from)
        .into_iter()
        .chain(droid_hint_args(cwd))
        .collect(),
        env: vec![("PATH".into(), child_path_env())],
        unset: Vec::new(),
    })
}

/// Told to the agents arakun starts, so they can show their work in the window,
/// and, for a session working in `cwd`, what its project's memory holds.
/// Settings › General › Agents turns either off, and so do
/// `ARAKUN_AGENT_HINT=off` and `ARAKUN_MEMORY=off`.
/// `kind` is the agent told: the ones Arakun gives `request_secret` hear of it.
pub fn agent_hint(kind: AgentKind, cwd: Option<&Path>) -> Option<String> {
    if !crate::settings::agent_notes() {
        // Asked for by name, memory still goes in without the notes.
        if crate::settings::memory_forced().is_some_and(|f| f.on) {
            return cwd.map(crate::host::get().memory_prompt);
        }
        return None;
    }
    let memory = cwd
        .filter(|_| crate::settings::memory())
        .map(|dir| format!("\n\n{}", (crate::host::get().memory_prompt)(dir)))
        .unwrap_or_default();
    let secrets = super::secret::offered_to(kind);
    Some(format!("{}{memory}", base_hint(secrets)))
}

fn base_hint(secrets: bool) -> String {
    let secrets = if secrets { super::secret::HINT } else { "" };
    let commands = crate::cli::hint();
    format!("{HINT}{commands}{LAB_HINT}{secrets}{HINT_END}")
}

// `arakun lab` exists only in the coderlabs build. Told to an agent in a public
// build, it would run an unknown command, which opens a second window.
#[cfg(feature = "coderlabs")]
const LAB_HINT: &str =
    "- `arakun lab` shows the harness lab dashboard (Arakun Lab evals and experiments).\n";
#[cfg(not(feature = "coderlabs"))]
const LAB_HINT: &str = "";

/// The lines about each command come from `crate::cli::COMMANDS`.
const HINT: &str =
    "Running inside arakun. Optional `arakun` CLI commands (`arakun <cmd> --help` for flags):\n";

const HINT_END: &str = "Use them when showing something helps the user; they are optional.";

fn droid_hint_args(cwd: Option<&Path>) -> Vec<String> {
    agent_hint(AgentKind::Droid, cwd)
        .map(|hint| vec!["--append-system-prompt".to_string(), hint.to_string()])
        .unwrap_or_default()
}

/// `opencode auth login -p opencode-go`: skips the provider list and asks only for the
/// OpenCode Go API key.
pub fn opencode_go_login_command() -> Option<Vec<String>> {
    let bin = opencode_bin().ok()?;
    Some(
        [
            bin.display().to_string(),
            "auth".into(),
            "login".into(),
            "-p".into(),
            "opencode-go".into(),
        ]
        .into(),
    )
}

pub fn opencode_bin() -> Result<PathBuf> {
    let name = std::env::var("ARAKUN_OPENCODE_BIN").unwrap_or_else(|_| "opencode".into());
    which(&name).ok_or_else(|| {
        anyhow!(
            "`{name}` was not found on PATH or in ~/.local/bin. Install OpenCode first ({}).",
            AgentKind::OpenCode.install_url()
        )
    })
}

/// The user's `devin`. Arakun does not install it: Cognition's installer also
/// sets up its updates. `ARAKUN_DEVIN_BIN` picks another binary.
pub fn devin_bin() -> Result<PathBuf> {
    let name = std::env::var("ARAKUN_DEVIN_BIN").unwrap_or_else(|_| "devin".into());
    which(&name).ok_or_else(|| {
        anyhow!(
            "`{name}` was not found on PATH or in ~/.local/bin. Install the Devin CLI first ({}).",
            AgentKind::Devin.install_url()
        )
    })
}

/// Whether `devin auth login` has signed in: its credentials file exists.
/// Only checks that it is there; `devin_plan` is the one reader of the file.
pub fn devin_signed_in() -> bool {
    devin_credentials_path().is_file()
}

pub(crate) fn devin_credentials_path() -> PathBuf {
    devin_credentials(std::env::var_os("XDG_DATA_HOME"), &home())
}

/// Where Devin keeps its sign-in: `$XDG_DATA_HOME/devin/credentials.toml`,
/// else under `~/.local/share`. A relative `XDG_DATA_HOME` is ignored, as the
/// XDG spec says.
pub(crate) fn devin_credentials(xdg_data: Option<OsString>, home: &Path) -> PathBuf {
    xdg_data
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".local").join("share"))
        .join("devin")
        .join("credentials.toml")
}

/// The user's `agy`. Arakun does not install it: Google's installer also sets
/// up its updates. `ARAKUN_AGY_BIN` picks another binary.
pub fn agy_bin() -> Result<PathBuf> {
    let name = std::env::var("ARAKUN_AGY_BIN").unwrap_or_else(|_| "agy".into());
    which(&name).ok_or_else(|| {
        anyhow!(
            "`{name}` was not found on PATH or in ~/.local/bin. Install the Antigravity CLI first ({}).",
            AgentKind::Antigravity.install_url()
        )
    })
}

/// Whether agy keeps a sign-in file: `~/.gemini/antigravity-cli/antigravity-oauth-token`.
/// agy uses that file only when there is no system keyring, and Arakun does
/// not read the keyring, so `false` may still be signed in.
pub fn antigravity_signed_in() -> bool {
    antigravity_token(&home()).is_file()
}

pub(crate) fn antigravity_token(home: &Path) -> PathBuf {
    home.join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token")
}

/// `GEMINI_API_KEY` when the environment has it, for agy's Gemini API sign-in.
/// Names it, never reads the key out.
pub fn antigravity_env_key() -> Option<&'static str> {
    const VAR: &str = "GEMINI_API_KEY";
    std::env::var_os(VAR)
        .is_some_and(|v| !v.is_empty())
        .then_some(VAR)
}

/// The variable with Devin's API key when the environment has one. Names it,
/// never reads the key out.
pub fn devin_env_key() -> Option<&'static str> {
    const VAR: &str = "WINDSURF_API_KEY";
    std::env::var_os(VAR)
        .is_some_and(|v| !v.is_empty())
        .then_some(VAR)
}

/// The user's Grok Build CLI: `grok`, else `cursor-agent` from before the
/// Cursor CLI became Grok Build. Arakun does not install it: its installer
/// also keeps it up to date. The installer links the same binary as `agent`
/// too, but that name is too common to trust. `ARAKUN_GROK_BIN` picks
/// another binary.
pub fn grok_bin() -> Result<PathBuf> {
    let found = match std::env::var("ARAKUN_GROK_BIN") {
        Ok(name) => which(&name),
        Err(_) => which("grok").or_else(|| which("cursor-agent")),
    };
    found.ok_or_else(|| {
        anyhow!(
            "`grok` was not found on PATH or in ~/.local/bin. Install the Grok Build CLI first ({}).",
            AgentKind::GrokBuild.install_url()
        )
    })
}

/// The arguments that start `bin` as an ACP server: `grok agent stdio`, or
/// `acp` for a `cursor-agent` that is still the old Cursor CLI.
pub fn grok_acp_args(bin: &Path) -> Vec<String> {
    let legacy = bin
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().starts_with("cursor-agent"));
    let args: &[&str] = if legacy {
        &["acp"]
    } else {
        &["agent", "stdio"]
    };
    args.iter().map(|a| a.to_string()).collect()
}

/// Whether `grok login` has signed in, or the old `cursor-agent login` has.
/// Only the names of the sign-ins in grok's `auth.json` are read, never the
/// tokens.
pub fn grok_signed_in() -> bool {
    let home = home();
    let grok = grok_home(std::env::var_os("GROK_HOME"), &home).join("auth.json");
    let cursor = cursor_auth_file(
        std::env::consts::OS,
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("APPDATA"),
        &home,
    );
    std::fs::read(grok).is_ok_and(|b| grok_auth_signed_in(&b))
        || std::fs::read(cursor).is_ok_and(|b| cursor_auth_signed_in(&b))
}

/// Grok's own folder: `$GROK_HOME` when it is an absolute path, else `~/.grok`
/// on every system.
pub(crate) fn grok_home(var: Option<OsString>, home: &Path) -> PathBuf {
    var.map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".grok"))
}

/// [`grok_home`] when it is a folder of grok's own, which the sandbox hides from
/// other agents and shows to Grok Build. Not when it holds the home or another
/// hidden path: hiding it would hide too much, and showing it would show those.
pub(crate) fn grok_own_home(var: Option<OsString>, home: &Path) -> Option<PathBuf> {
    let g = grok_home(var, home);
    let wide = home.starts_with(&g)
        || crate::headless::sandbox::HIDE
            .iter()
            .map(|r| home.join(r))
            .any(|p| p != g && p.starts_with(&g));
    (!wide).then_some(g)
}

/// Whether grok's `auth.json` holds a sign-in: an object with at least one
/// named session in it.
pub(crate) fn grok_auth_signed_in(bytes: &[u8]) -> bool {
    serde_json::from_slice::<std::collections::HashMap<String, serde::de::IgnoredAny>>(bytes)
        .is_ok_and(|m| !m.is_empty())
}

pub(crate) fn cursor_auth_signed_in(bytes: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Mark {
        #[serde(default, rename = "signedOut")]
        signed_out: bool,
    }
    serde_json::from_slice::<Mark>(bytes).is_ok_and(|m| !m.signed_out)
}

/// Where the Cursor CLI keeps its sign-in, the way it finds the file itself:
/// `%APPDATA%\Cursor` on Windows, `~/.cursor` on macOS, and
/// `$XDG_CONFIG_HOME/cursor` (else `~/.config/cursor`) elsewhere.
pub(crate) fn cursor_auth_file(
    os: &str,
    xdg_config: Option<OsString>,
    appdata: Option<OsString>,
    home: &Path,
) -> PathBuf {
    let set = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = match os {
        "windows" => set(appdata)
            .unwrap_or_else(|| home.join("AppData").join("Roaming"))
            .join("Cursor"),
        "macos" => home.join(".cursor"),
        _ => set(xdg_config)
            .unwrap_or_else(|| home.join(".config"))
            .join("cursor"),
    };
    dir.join("auth.json")
}

/// The variables that hold a Grok Build API key: xAI's, and the old Cursor
/// CLI's.
pub(crate) const GROK_KEY_VARS: [&str; 4] = [
    "XAI_API_KEY",
    "GROK_CODE_XAI_API_KEY",
    "CURSOR_API_KEY",
    "CURSOR_AUTH_TOKEN",
];

/// The variable with a Grok Build API key when the environment has one.
/// Names it, never reads the key out.
pub fn grok_env_key() -> Option<&'static str> {
    GROK_KEY_VARS
        .into_iter()
        .find(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
}

/// The providers OpenCode keeps credentials for (`opencode auth login`), by
/// name only: the keys of its `auth.json`, never the secrets.
pub fn opencode_providers() -> Vec<String> {
    opencode_providers_in(&xdg_dir(
        std::env::var_os("XDG_DATA_HOME"),
        &home(),
        ".local/share",
    ))
}

/// `$XDG_..._HOME` when it is a full path, as the XDG spec says, else
/// `fallback` under `home`.
pub(crate) fn xdg_dir(var: Option<OsString>, home: &Path, fallback: &str) -> PathBuf {
    var.map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(fallback))
}

/// [`opencode_providers`] from the data folder `data` (`~/.local/share`).
pub(crate) fn opencode_providers_in(data: &Path) -> Vec<String> {
    let Some(v) = std::fs::read(data.join("opencode").join("auth.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    else {
        return Vec::new();
    };
    v.as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

/// OpenCode takes no system prompt over ACP or its command line, but its config
/// takes `instructions` (files added to the system prompt), and it merges
/// `OPENCODE_CONFIG_CONTENT` over the user's own config, concatenating arrays.
/// So the hint goes to a file per working directory, named in that variable;
/// a value the user set themselves keeps its keys and gets the file appended.
/// The same variable pins the model list to [`OPENCODE_MODELS`].
fn opencode_hint_env(cwd: Option<&Path>) -> Option<(String, OsString)> {
    use std::hash::{Hash as _, Hasher as _};
    const VAR: &str = "OPENCODE_CONFIG_CONTENT";
    let mut config = match std::env::var(VAR) {
        Ok(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(v) if v.is_object() => v,
            // Not plain JSON (JSONC, say): theirs wins over the hint.
            _ => return None,
        },
        Err(_) => serde_json::json!({}),
    };
    pin_opencode_models(&mut config);
    let Some(hint) = agent_hint(AgentKind::OpenCode, cwd) else {
        return Some((VAR.to_string(), config.to_string().into()));
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    cwd.hash(&mut hasher);
    let path = agents_dir()
        .join("opencode")
        .join(format!("hint-{:016x}.md", hasher.finish()));
    let wrote = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&path, hint));
    if let Err(e) = wrote {
        if let Some(mut log) = open_log(AgentKind::OpenCode) {
            let _ = writeln!(
                log,
                "=== could not write the arakun hint to {}: {e}",
                path.display()
            );
        }
        return None;
    }
    let path = serde_json::Value::String(path.display().to_string());
    match config["instructions"].as_array_mut() {
        Some(list) => list.push(path),
        None => config["instructions"] = serde_json::json!([path]),
    }
    Some((VAR.to_string(), config.to_string().into()))
}

/// The only models arakun's OpenCode sessions offer, for now, by provider:
/// OpenCode Go's Gemini Argon (the default) and Kimi K3.1 Pro, and two
/// Cloudflare Workers AI models. `ARAKUN_OPENCODE_ALL_MODELS=1` brings back every provider.
const OPENCODE_MODELS: &[(&str, &[&str])] = &[
    ("opencode-go", &["gemini-4-argon", "kimi-k3.1-pro"]),
    (
        "cloudflare-workers-ai",
        &[
            "@cf/deepseek-ai/deepseek-v4.1-flash-1017",
            "@cf/zai-org/glm-5.3",
        ],
    ),
];

/// `ARAKUN_OPENCODE_ALL_MODELS` lifts the pin.
pub fn opencode_all_models() -> bool {
    crate::env_flag::on("ARAKUN_OPENCODE_ALL_MODELS")
}

/// The pinned models as OpenCode names them, `provider/model`; the provider
/// ends at the first `/`. The first one is the default.
pub fn opencode_models() -> Vec<String> {
    OPENCODE_MODELS
        .iter()
        .flat_map(|(provider, models)| models.iter().map(move |m| format!("{provider}/{m}")))
        .collect()
}

fn pin_opencode_models(config: &mut serde_json::Value) {
    if !opencode_all_models() {
        pin_models(config, OPENCODE_MODELS);
    }
}

/// `enabled_providers` drops the other providers and each `whitelist` the
/// provider's other models, so the ACP model menu lists only these. Keys the
/// user already set win.
fn pin_models(config: &mut serde_json::Value, pins: &[(&str, &[&str])]) {
    let Some(obj) = config.as_object_mut() else {
        return;
    };
    let providers: Vec<&str> = pins.iter().map(|(p, _)| *p).collect();
    obj.entry("enabled_providers")
        .or_insert_with(|| serde_json::json!(providers));
    if let Some((provider, models)) = pins.first() {
        obj.entry("model")
            .or_insert_with(|| format!("{provider}/{}", models[0]).into());
    }
    let table = obj
        .entry("provider")
        .or_insert_with(|| serde_json::json!({}));
    if !table.is_object() {
        return;
    }
    for (provider, models) in pins {
        let entry = &mut table[*provider];
        if entry.is_null() || (entry.is_object() && entry.get("whitelist").is_none()) {
            entry["whitelist"] = serde_json::json!(models);
        }
    }
}

fn claude_adapter_bin() -> PathBuf {
    npm_bin(&agents_dir(), "claude-agent-acp")
}

/// An ACP adapter that has to be installed with npm before `kind` can start.
/// [`resolve`] returns it as its error until the user agrees, so they see what
/// goes where first. The adapter being there is the remembered answer: updates
/// and repairs of an installed one don't ask again.
#[derive(Clone, Debug, PartialEq)]
pub struct AdapterInstall {
    pub kind: AgentKind,
    pub package: &'static str,
    pub dir: PathBuf,
}

/// The flags [`npm_install`] adds. `--include=optional` beats an `omit=optional`
/// in the user's npm config: the Claude Code and Codex binaries are optional
/// dependencies.
const NPM_FLAGS: [&str; 4] = [
    "--include=optional",
    "--no-audit",
    "--no-fund",
    "--loglevel=error",
];

impl AdapterInstall {
    /// The command arakun runs, for the user to read or run by hand.
    pub fn command(&self) -> String {
        let dir = shell_quote(&self.dir.display().to_string());
        format!(
            "npm install --prefix {dir} {} {}",
            NPM_FLAGS[..3].join(" "),
            self.package
        )
    }

    /// The variable that starts another adapter instead.
    pub fn override_var(&self) -> &'static str {
        self.kind.spec().override_var.unwrap_or_default()
    }
}

/// Every line stands alone: hosts without the install prompt (the server, the
/// island) show this text as it is.
impl std::fmt::Display for AdapterInstall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.kind.registry_id().is_some() {
            writeln!(f, "{} is not installed yet.", self.kind.label())?;
            writeln!(f, "Package: {}", self.package)?;
            writeln!(f, "Folder: {}", self.dir.display())?;
            writeln!(f, "Command: {}", self.command())?;
            return write!(
                f,
                "Install it from the session in Arakun, or run the command yourself and retry."
            );
        }
        writeln!(
            f,
            "{} needs its ACP adapter, which is not installed yet.",
            self.kind.label()
        )?;
        writeln!(f, "Package: {}", self.package)?;
        writeln!(f, "Folder: {}", self.dir.display())?;
        writeln!(f, "Command: {}", self.command())?;
        write!(
            f,
            "Install it from the session in Arakun, or run the command yourself and retry. \
             {} starts another adapter instead.",
            self.override_var()
        )
    }
}

impl std::error::Error for AdapterInstall {}

/// `arg` as one word for the user's shell, so a folder with spaces, `$` or quotes
/// in it stays that folder when they paste the command.
fn shell_quote(arg: &str) -> String {
    // A backslash separates folders on Windows but escapes in sh.
    let safe = if cfg!(windows) {
        "\\/._-+:,@"
    } else {
        "/._-+:,@"
    };
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || safe.contains(c));
    if plain {
        arg.to_string()
    } else if cfg!(windows) {
        // cmd and PowerShell both take double quotes, and a Windows path can't hold one.
        format!("\"{arg}\"")
    } else {
        // Nothing expands inside single quotes; a quote itself ends, is escaped
        // and starts again.
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// What has to be installed before `kind` can start, if anything: only the
/// Claude and Codex adapters, and only when no override replaces them.
pub fn adapter_install(kind: AgentKind) -> Option<AdapterInstall> {
    if let AgentKind::Registry(id) = kind {
        let npx = super::registry::entry(id.as_str())?.distribution.npx?;
        let dir = super::registry::dir(id.as_str());
        return (!registry_installed(&dir, &npx)).then(|| AdapterInstall {
            kind,
            package: super::registry::intern(&npx.package),
            dir,
        });
    }
    let spec = kind.spec();
    let package = spec.adapter?;
    let (bin, dir) = match kind {
        AgentKind::Codex => (codex_adapter_bin(), codex_dir()),
        _ => (claude_adapter_bin(), agents_dir()),
    };
    let var = spec.override_var?;
    if names_program(std::env::var(var).ok().as_deref()) || is_executable(&bin) {
        return None;
    }
    Some(AdapterInstall { kind, package, dir })
}

/// Resolves how to start `kind` in ACP mode. Blocking: with `install`, a missing
/// Claude or Codex adapter is installed with npm into [`agents_dir`]; without it,
/// the error is an [`AdapterInstall`] that says what would be. `progress` gets a
/// short status line. `ARAKUN_DROID`, `ARAKUN_CLAUDE_ACP`, `ARAKUN_OPENCODE_ACP`,
/// `ARAKUN_CODEX_ACP`, `ARAKUN_DEVIN_ACP` and `ARAKUN_GROK_ACP` replace the
/// command.
pub fn resolve(
    kind: AgentKind,
    cwd: Option<&Path>,
    install: bool,
    progress: &dyn Fn(String),
) -> Result<LaunchSpec> {
    if let Some(needed) = adapter_install(kind) {
        if !install {
            return Err(needed.into());
        }
        progress(format!(
            "Installing {} into {}…",
            needed.package,
            needed.dir.display()
        ));
    }
    // The command the user put in the agent's variable replaces the usual one.
    let custom = kind.spec().override_var.and_then(from_override);
    let mut spec = match kind {
        AgentKind::Droid => match custom {
            Some(spec) => spec?,
            None => LaunchSpec {
                program: droid_bin()?,
                args: ["exec", "--output-format", "acp"]
                    .map(String::from)
                    .into_iter()
                    .chain(droid_hint_args(cwd))
                    .collect(),
                env: Vec::new(),
                unset: Vec::new(),
            },
        },
        AgentKind::Claude => match custom {
            Some(spec) => spec?,
            None => {
                let bin = claude_adapter_bin();
                // One repair per run: when an antivirus keeps deleting the binary,
                // reinstalling on every session start would only make each one slow.
                if !is_executable(&bin) {
                    install_claude_adapter()?;
                } else if !claude_binary_ok() && !REPAIR_TRIED.swap(true, Ordering::Relaxed) {
                    progress("Repairing the Claude Code ACP adapter…".into());
                    install_claude_adapter()?;
                } else if !claude_adapter_current() && !UPGRADE_TRIED.swap(true, Ordering::Relaxed)
                {
                    // A bumped pin: without this the first install would stay forever.
                    // If npm fails, the old adapter still works, so keep it.
                    progress("Updating the Claude Code ACP adapter…".into());
                    if let Err(e) = install_claude_adapter()
                        && let Some(mut log) = open_log(AgentKind::Claude)
                    {
                        let _ = writeln!(
                            log,
                            "=== updating to {CLAUDE_ACP_PACKAGE} failed, keeping the old one: {e:#}"
                        );
                    }
                }
                let mut env = Vec::new();
                if !claude_binary_ok() {
                    let name = if cfg!(windows) {
                        "claude.exe"
                    } else {
                        "claude"
                    };
                    let cli = which(name).ok_or_else(|| anyhow!(missing_claude_binary()))?;
                    env.push(("CLAUDE_CODE_EXECUTABLE".to_string(), cli.into_os_string()));
                } else if std::env::var_os("CLAUDE_CODE_EXECUTABLE").is_none()
                    && let Some(cli) = newer_installed_claude()
                {
                    env.push(("CLAUDE_CODE_EXECUTABLE".to_string(), cli.into_os_string()));
                }
                env.extend(claude_extra_model_env());
                env.extend(claude_todo_tools_env(std::env::var_os(CLAUDE_TODO_TOOLS)));
                LaunchSpec {
                    program: bin,
                    args: Vec::new(),
                    env,
                    unset: Vec::new(),
                }
            }
        },
        AgentKind::OpenCode => {
            let mut spec = match custom {
                Some(spec) => spec?,
                None => LaunchSpec {
                    program: opencode_bin()?,
                    args: vec!["acp".into()],
                    env: Vec::new(),
                    unset: Vec::new(),
                },
            };
            spec.env.extend(opencode_hint_env(cwd));
            spec
        }
        AgentKind::Codex => {
            let mut spec = match custom {
                Some(spec) => spec?,
                None => {
                    let bin = codex_adapter_bin();
                    if !is_executable(&bin) {
                        install_codex_adapter()?;
                    } else if !adapter_current(&codex_dir(), CODEX_ACP_PACKAGE)
                        && !CODEX_UPGRADE_TRIED.swap(true, Ordering::Relaxed)
                    {
                        progress("Updating the Codex ACP adapter…".into());
                        if let Err(e) = install_codex_adapter()
                            && let Some(mut log) = open_log(AgentKind::Codex)
                        {
                            let _ = writeln!(
                                log,
                                "=== updating to {CODEX_ACP_PACKAGE} failed, keeping the old one: {e:#}"
                            );
                        }
                    }
                    LaunchSpec {
                        program: bin,
                        args: Vec::new(),
                        env: Vec::new(),
                        unset: Vec::new(),
                    }
                }
            };
            spec.env.extend(codex_hint_env(cwd));
            // arakun does not call `authenticate`, so a key that is only in the
            // environment needs this. The adapter uses it only when Codex has no
            // sign-in, so a ChatGPT login still comes first.
            if codex_env_key().is_some() && std::env::var_os("DEFAULT_AUTH_REQUEST").is_none() {
                spec.env.push((
                    "DEFAULT_AUTH_REQUEST".into(),
                    r#"{"methodId":"api-key"}"#.into(),
                ));
            }
            spec
        }
        // Devin takes no system prompt over ACP or its command line, so it gets
        // no arakun hint; it reads the project's AGENTS.md itself.
        AgentKind::Devin => match custom {
            Some(spec) => spec?,
            None => LaunchSpec {
                program: devin_bin()?,
                args: vec!["acp".into()],
                env: Vec::new(),
                unset: Vec::new(),
            },
        },
        // Grok Build takes no system prompt over ACP either; it reads
        // AGENTS.md itself. Arakun never calls `authenticate`: signed in, it
        // takes `session/new` without it, and signed out it would open a browser.
        AgentKind::GrokBuild => match custom {
            Some(spec) => spec?,
            None => {
                let program = grok_bin()?;
                LaunchSpec {
                    args: grok_acp_args(&program),
                    program,
                    env: Vec::new(),
                    unset: Vec::new(),
                }
            }
        },
        // Like Devin, Antigravity takes no system prompt from arakun; it reads
        // the project's AGENTS.md itself.
        AgentKind::Antigravity => match custom {
            Some(spec) => spec?,
            None => LaunchSpec {
                program: agy_bin()?,
                args: vec!["acp".into()],
                env: Vec::new(),
                unset: Vec::new(),
            },
        },
        AgentKind::Registry(id) => resolve_registry(kind, id.as_str())?,
        AgentKind::Unknown(_) => bail!(kind.missing()),
        // Nothing to start: it runs in arakun (`Connection::in_process`).
        AgentKind::WorkersAi => LaunchSpec {
            program: PathBuf::from("arakun"),
            args: Vec::new(),
            env: Vec::new(),
            unset: Vec::new(),
        },
    };
    spec.env.push(("PATH".into(), child_path_env()));
    Ok(spec)
}

static INSTALL: Mutex<()> = Mutex::new(());
static REPAIR_TRIED: AtomicBool = AtomicBool::new(false);
static UPGRADE_TRIED: AtomicBool = AtomicBool::new(false);
static CODEX_UPGRADE_TRIED: AtomicBool = AtomicBool::new(false);

/// A model Claude Code can run but doesn't list yet, offered as its one custom
/// option (the adapter refuses any value outside the list). Drop it once the
/// list has it; a custom option of the user's own wins.
const CLAUDE_EXTRA_MODEL: (&str, &str) = ("claude-fable-5-2[1m]", "Fable 5.2");

fn claude_extra_model_env() -> Vec<(String, OsString)> {
    if std::env::var_os("ANTHROPIC_CUSTOM_MODEL_OPTION").is_some() {
        return Vec::new();
    }
    let (id, name) = CLAUDE_EXTRA_MODEL;
    vec![
        ("ANTHROPIC_CUSTOM_MODEL_OPTION".into(), id.into()),
        ("ANTHROPIC_CUSTOM_MODEL_OPTION_NAME".into(), name.into()),
        (
            "ANTHROPIC_CUSTOM_MODEL_OPTION_DESCRIPTION".into(),
            format!("{name} · Most capable for your hardest and longest-running tasks").into(),
        ),
    ]
}

const CLAUDE_TODO_TOOLS: &str = "CLAUDE_CODE_ENABLE_TODO_TOOLS";

/// Claude Code leaves out TaskCreate, TaskUpdate and TaskList for models newer than
/// Opus 4.7 unless this is set, and without them there is no task list to show in
/// the conversation. A value of the user's own wins, so they can still turn it off.
fn claude_todo_tools_env(user: Option<OsString>) -> Option<(String, OsString)> {
    user.is_none()
        .then(|| (CLAUDE_TODO_TOOLS.to_string(), OsString::from("1")))
}

/// Whether [`resolve`] starts Claude's adapter as it is: a command of the user's
/// own, or the pinned version installed whole, so nothing runs npm first.
pub fn claude_adapter_ready() -> bool {
    std::env::var_os("ARAKUN_CLAUDE_ACP").is_some()
        || (is_executable(&claude_adapter_bin()) && claude_binary_ok() && claude_adapter_current())
}

/// Whether the installed adapter is the pinned [`CLAUDE_ACP_PACKAGE`] version.
fn claude_adapter_current() -> bool {
    adapter_current(&agents_dir(), CLAUDE_ACP_PACKAGE)
}

/// Whether `package` (`name@version`) is installed under `dir` at that version.
fn adapter_current(dir: &Path, package: &str) -> bool {
    let (name, want) = package.rsplit_once('@').unwrap_or((package, ""));
    std::fs::read_to_string(dir.join("node_modules").join(name).join("package.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .is_some_and(|j| j["version"] == want)
}

fn missing_claude_binary() -> String {
    let path = bundled_claude_candidates()
        .and_then(|c| c.into_iter().next())
        .unwrap_or_else(agents_dir);
    format!(
        "Claude Code's own binary is missing: {} is not there, even after reinstalling the adapter. \
         An antivirus may have removed it (allow the folder {} and restart Arakun), \
         or set CLAUDE_CODE_EXECUTABLE to a claude binary. Details are in {}.",
        path.display(),
        agents_dir().display(),
        log_path(AgentKind::Claude).display()
    )
}

fn install_claude_adapter() -> Result<()> {
    let _guard = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    if is_executable(&claude_adapter_bin()) && claude_binary_ok() && claude_adapter_current() {
        return Ok(());
    }
    let npm = which("npm").ok_or_else(|| {
        anyhow!("npm was not found; it is needed once to install {CLAUDE_ACP_PACKAGE}. Install Node.js, which brings npm (https://nodejs.org), or set ARAKUN_CLAUDE_ACP.")
    })?;
    let dir = agents_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    npm_install(&npm, &dir, CLAUDE_ACP_PACKAGE, AgentKind::Claude)?;
    if !claude_binary_ok() {
        // A lockfile written without this platform's package keeps npm from ever
        // adding it (npm/cli#4828), so start over from nothing once.
        if let Some(mut log) = open_log(AgentKind::Claude) {
            let _ = writeln!(
                log,
                "=== the Claude Code binary is still missing; reinstalling from scratch"
            );
        }
        let _ = std::fs::remove_file(dir.join("package-lock.json"));
        let _ = std::fs::remove_dir_all(dir.join("node_modules"));
        npm_install(&npm, &dir, CLAUDE_ACP_PACKAGE, AgentKind::Claude)?;
    }
    if !is_executable(&claude_adapter_bin()) {
        bail!(
            "npm finished but {} is missing",
            claude_adapter_bin().display()
        );
    }
    Ok(())
}

/// Installs `kind`'s adapter, and with it the agent's own CLI, when it is
/// missing or old, so a first sign-in works before any session ran. Only
/// Claude Code and Codex have one. Blocking.
pub fn install_adapter(kind: AgentKind) -> Result<()> {
    match kind {
        AgentKind::Claude => install_claude_adapter(),
        AgentKind::Codex => install_codex_adapter(),
        AgentKind::Registry(id) => {
            let entry =
                super::registry::entry(id.as_str()).ok_or_else(|| anyhow!(not_listed(kind)))?;
            let npx = entry
                .distribution
                .npx
                .ok_or_else(|| anyhow!("Arakun cannot install {} yet", kind.label()))?;
            install_registry_agent(kind, &super::registry::dir(id.as_str()), &npx)
        }
        other => bail!("Arakun does not install {}", other.label()),
    }
}

fn not_listed(kind: AgentKind) -> String {
    format!(
        "{} is no longer in the ACP registry ({}), so Arakun cannot start it.",
        kind.label(),
        super::registry::URL
    )
}

/// Whether the registry's package is installed under `dir` at the pinned version.
fn registry_installed(dir: &Path, npx: &super::registry::Package) -> bool {
    adapter_current(dir, &npx.package)
        && super::registry::npm_bin_name(dir, npx)
            .is_ok_and(|bin| is_executable(&npm_bin(dir, &bin)))
}

/// Installs a registry agent's npm package into its folder, or updates it to
/// the version the registry now pins.
fn install_registry_agent(
    kind: AgentKind,
    dir: &Path,
    npx: &super::registry::Package,
) -> Result<()> {
    let _guard = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    if registry_installed(dir, npx) {
        return Ok(());
    }
    let npm = which("npm").ok_or_else(|| {
        anyhow!(
            "npm was not found; it is needed once to install {}. Install Node.js, which brings npm (https://nodejs.org).",
            npx.package
        )
    })?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    npm_install(&npm, dir, &npx.package, kind)?;
    if !registry_installed(dir, npx) {
        bail!("npm finished but {} has no program to run", npx.package);
    }
    Ok(())
}

/// A registry agent: its npm package, installed when missing or old, run with
/// the registry's arguments and variables in a home folder of its own.
fn resolve_registry(kind: AgentKind, id: &str) -> Result<LaunchSpec> {
    let entry = super::registry::entry(id).ok_or_else(|| anyhow!(not_listed(kind)))?;
    let npx = entry
        .distribution
        .npx
        .ok_or_else(|| anyhow!("Arakun cannot install {} yet", kind.label()))?;
    let dir = super::registry::dir(id);
    install_registry_agent(kind, &dir, &npx)?;
    let bin = super::registry::npm_bin_name(&dir, &npx)?;
    let home = super::registry::home(id);
    std::fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;
    let mut spec = registry_spec(npm_bin(&dir, &bin), &npx, &home);
    // The keys kept for this agent, and only its own (`auth::env`).
    spec.env.extend(super::auth::env(id));
    Ok(spec)
}

/// A registry agent's `terminal` sign-in: the program and environment it
/// runs with over ACP, plus the method's `args` and `env`.
pub(crate) fn registry_sign_in(
    kind: AgentKind,
    args: &[String],
    env: &[(String, String)],
) -> Result<LaunchSpec> {
    let AgentKind::Registry(id) = kind else {
        bail!("{} is not from the ACP registry", kind.label());
    };
    let mut spec = resolve_registry(kind, id.as_str())?;
    spec.args.extend(args.iter().cloned());
    spec.env
        .retain(|(k, _)| env.iter().all(|(name, _)| name != k));
    spec.env
        .extend(env.iter().map(|(k, v)| (k.clone(), OsString::from(v))));
    Ok(spec)
}

fn registry_spec(program: PathBuf, npx: &super::registry::Package, home: &Path) -> LaunchSpec {
    let mut env: Vec<(String, OsString)> = npx
        .env
        .iter()
        .map(|(k, v)| (k.clone(), OsString::from(v)))
        .collect();
    env.extend(super::registry::home_env(home));
    LaunchSpec {
        program,
        args: npx.args.clone(),
        env,
        unset: Vec::new(),
    }
}

/// The Codex adapter goes in a folder of its own, so starting the Claude adapter
/// over from nothing leaves it alone.
fn install_codex_adapter() -> Result<()> {
    let _guard = INSTALL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = codex_dir();
    if is_executable(&codex_adapter_bin()) && adapter_current(&dir, CODEX_ACP_PACKAGE) {
        return Ok(());
    }
    let npm = which("npm").ok_or_else(|| {
        anyhow!("npm was not found; it is needed once to install {CODEX_ACP_PACKAGE}. Install Node.js, which brings npm (https://nodejs.org), or set ARAKUN_CODEX_ACP.")
    })?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    npm_install(&npm, &dir, CODEX_ACP_PACKAGE, AgentKind::Codex)?;
    if !is_executable(&codex_adapter_bin()) {
        bail!(
            "npm finished but {} is missing",
            codex_adapter_bin().display()
        );
    }
    Ok(())
}

fn npm_install(npm: &Path, dir: &Path, package: &str, kind: AgentKind) -> Result<()> {
    let out = crate::platform::command(npm)
        .args(["install", "--prefix"])
        .arg(dir)
        .args(NPM_FLAGS)
        .arg(package)
        .env("PATH", child_path_env())
        .stdin(Stdio::null())
        .output()
        .context("running npm install")?;
    if let Some(mut log) = open_log(kind) {
        let _ = writeln!(log, "=== npm install {package} ({})", out.status);
        let _ = log.write_all(&out.stdout);
        let _ = log.write_all(&out.stderr);
    }
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.lines().rev().take(6).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        bail!(
            "Installing {package} failed ({}):\n{}",
            out.status,
            tail.join("\n")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_versions_compare_as_numbers() {
        assert!(version_parts("2.1.354") > version_parts("2.1.347"));
        assert!(version_parts("2.1.1000") > version_parts("2.1.999"));
        assert_eq!(version_parts("2.1.354"), Some(vec![2, 1, 354]));
        assert_eq!(version_parts("2.1.354-beta"), None);
        assert_eq!(version_parts(""), None);
    }

    #[test]
    fn finds_the_bundled_claude_version_hoisted_or_nested_under_the_adapter() {
        let base = std::env::temp_dir().join(format!("arakun-sdk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sdk = |dir: &Path, version: &str| {
            let pkg = dir.join("node_modules/@anthropic-ai/claude-agent-sdk");
            std::fs::create_dir_all(&pkg).unwrap();
            std::fs::write(
                pkg.join("package.json"),
                format!(r#"{{"version":"0.3.0","claudeCodeVersion":"{version}"}}"#),
            )
            .unwrap();
        };

        let hoisted = base.join("hoisted");
        sdk(&hoisted, "2.1.340");
        assert_eq!(bundled_claude_version_in(&hoisted), Some(vec![2, 1, 340]));

        let nested = base.join("nested");
        sdk(
            &nested.join("node_modules/@agentclientprotocol/claude-agent-acp"),
            "2.1.347",
        );
        assert_eq!(bundled_claude_version_in(&nested), Some(vec![2, 1, 347]));
        sdk(&nested, "2.1.340");
        assert_eq!(bundled_claude_version_in(&nested), Some(vec![2, 1, 347]));

        assert_eq!(bundled_claude_version_in(&base.join("empty")), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_agent_runs_with_its_cli_an_override_or_an_adapter_npm_installs() {
        use AgentKind::*;
        // Nothing installed: only Workers AI, which Arakun runs itself.
        let none: Vec<_> = AgentKind::ALL
            .into_iter()
            .filter(|&k| could_run(k, false, false, false))
            .collect();
        assert_eq!(none, [WorkersAi]);
        // npm alone brings the agents whose adapter Arakun installs.
        let npm: Vec<_> = AgentKind::ALL
            .into_iter()
            .filter(|&k| could_run(k, false, true, false))
            .collect();
        assert_eq!(npm, [Claude, Codex, WorkersAi]);
        assert!(could_run(Droid, true, false, false));
        assert!(could_run(GrokBuild, false, false, true));
        // A registry agent installs with npm, like an adapter.
        let gemini = Registry(crate::agent::RegistryId::new("arakun-test-agent"));
        assert!(could_run(gemini, false, true, false));
        assert!(!could_run(gemini, false, false, false));
    }

    #[test]
    fn a_registry_agent_runs_in_its_own_home_with_the_registry_settings() {
        let npx = super::super::registry::Package {
            package: "@google/gemini-cli@0.72.0".into(),
            args: vec!["--acp".into()],
            env: [("GEMINI_X".to_string(), "1".to_string())].into(),
        };
        let home = Path::new("/data/agents/registry/gemini/home");
        let spec = registry_spec(PathBuf::from("/bin/gemini"), &npx, home);
        assert_eq!(spec.args, ["--acp"]);
        let var = |name: &str| {
            spec.env
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(var("GEMINI_X"), Some("1".into()));
        assert_eq!(var("HOME"), Some(home.as_os_str().to_owned()));
        assert_eq!(
            log_path(AgentKind::Registry(crate::agent::RegistryId::new("gemini")))
                .file_name()
                .unwrap(),
            "registry-gemini.log"
        );
    }

    #[test]
    fn cargo_is_found_where_rustup_puts_it() {
        let user = Path::new("user");
        assert_eq!(cargo_bin(user, None), user.join(".cargo").join("bin"));
        assert_eq!(
            cargo_bin(user, Some(OsString::new())),
            user.join(".cargo").join("bin")
        );
        assert_eq!(
            cargo_bin(user, Some(OsString::from("rust"))),
            Path::new("rust").join("bin")
        );
        #[cfg(windows)]
        assert!(extra_dirs().contains(&cargo_bin(&home(), std::env::var_os("CARGO_HOME"))));
    }

    #[test]
    fn claude_todo_tools_are_on_unless_the_user_set_them() {
        assert_eq!(
            claude_todo_tools_env(None),
            Some((CLAUDE_TODO_TOOLS.to_string(), OsString::from("1")))
        );
        assert_eq!(claude_todo_tools_env(Some("0".into())), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_sign_in_line_keeps_a_folder_with_spaces_one_word() {
        let words = [
            "/home/a b/.local/bin/claude".to_string(),
            "/login".to_string(),
        ];
        assert_eq!(shell_line(&words), "'/home/a b/.local/bin/claude' /login");
        let plain = ["/usr/local/bin/codex".to_string(), "login".to_string()];
        assert_eq!(shell_line(&plain), "/usr/local/bin/codex login");
    }

    #[test]
    fn adapter_install_says_what_where_and_how() {
        let plan = AdapterInstall {
            kind: AgentKind::Codex,
            package: CODEX_ACP_PACKAGE,
            dir: PathBuf::from("/data/arakun/agents/codex"),
        };
        assert_eq!(
            plan.command(),
            format!(
                "npm install --prefix /data/arakun/agents/codex --include=optional --no-audit --no-fund {CODEX_ACP_PACKAGE}"
            )
        );
        let text = plan.to_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "Codex needs its ACP adapter, which is not installed yet."
        );
        assert_eq!(lines[1], format!("Package: {CODEX_ACP_PACKAGE}"));
        assert_eq!(lines[2], "Folder: /data/arakun/agents/codex");
        assert!(lines[4].contains("ARAKUN_CODEX_ACP"));
        // The thread finds the plan in the error `resolve` returns.
        let err: anyhow::Error = plan.clone().into();
        assert_eq!(err.downcast_ref::<AdapterInstall>(), Some(&plan));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_install_folder_stays_one_word_in_the_shell() {
        assert_eq!(shell_quote("/home/a/.local/share"), "/home/a/.local/share");
        assert_eq!(shell_quote("/Users/a b/x"), "'/Users/a b/x'");
        assert_eq!(shell_quote("/home/a$b/x"), "'/home/a$b/x'");
        assert_eq!(shell_quote("/home/a\\b/x"), "'/home/a\\b/x'");
        assert_eq!(shell_quote("/home/o'neil/x"), r"'/home/o'\''neil/x'");
        let plan = AdapterInstall {
            kind: AgentKind::Claude,
            package: CLAUDE_ACP_PACKAGE,
            dir: PathBuf::from("/Users/a b/Library/Application Support/arakun/agents"),
        };
        assert!(plan.command().starts_with(
            "npm install --prefix '/Users/a b/Library/Application Support/arakun/agents' "
        ));
        assert_eq!(plan.override_var(), "ARAKUN_CLAUDE_ACP");
    }

    #[test]
    fn a_blank_override_still_asks_before_installing() {
        assert!(!names_program(None));
        assert!(!names_program(Some("")));
        assert!(!names_program(Some("  \t")));
        assert!(names_program(Some("my-adapter --flag")));
    }

    #[test]
    fn only_the_npm_adapters_are_installed() {
        for kind in [
            AgentKind::Droid,
            AgentKind::OpenCode,
            AgentKind::Devin,
            AgentKind::GrokBuild,
            AgentKind::Antigravity,
            AgentKind::WorkersAi,
        ] {
            assert_eq!(adapter_install(kind), None);
        }
    }

    #[test]
    fn codex_auth_reads_only_the_mode() {
        let label = |v| codex_auth_label(&v);
        assert_eq!(
            label(serde_json::json!({"auth_mode": "chatgpt"})),
            Some("ChatGPT")
        );
        assert_eq!(
            label(serde_json::json!({"auth_mode": "apikey"})),
            Some("API key")
        );
        assert_eq!(label(serde_json::json!({"tokens": {}})), Some("ChatGPT"));
        assert_eq!(
            label(serde_json::json!({"OPENAI_API_KEY": "k"})),
            Some("API key")
        );
        assert_eq!(label(serde_json::json!({"OPENAI_API_KEY": null})), None);
    }

    #[test]
    fn the_hint_names_lab_only_in_a_build_that_has_it() {
        let hint = base_hint(false);
        assert_eq!(hint.contains("`arakun lab`"), cfg!(feature = "coderlabs"));
        assert!(hint.ends_with("they are optional."));
    }

    #[test]
    fn the_hint_names_request_secret_only_for_agents_that_have_it() {
        assert!(base_hint(true).contains("`request_secret`"));
        assert!(!base_hint(false).contains("request_secret"));
        assert!(base_hint(true).ends_with("they are optional."));
    }

    #[test]
    fn codex_gets_the_server_beside_the_users_own() {
        let server = serde_json::json!({"command": "arakun"});
        let config = codex_config_with_mcp(None, "arakun", server.clone()).unwrap();
        assert_eq!(config["mcp_servers"]["arakun"], server);
        let theirs =
            r#"{"developer_instructions": "be brief", "mcp_servers": {"docs": {"url": "x"}}}"#;
        let config = codex_config_with_mcp(Some(theirs), "arakun", server.clone()).unwrap();
        assert_eq!(config["developer_instructions"], "be brief");
        assert_eq!(config["mcp_servers"]["docs"]["url"], "x");
        assert_eq!(config["mcp_servers"]["arakun"], server);
        // A server of theirs with the name stays theirs; a config that is not JSON stays theirs.
        let named = r#"{"mcp_servers": {"arakun": {"command": "mine"}}}"#;
        let config = codex_config_with_mcp(Some(named), "arakun", server.clone()).unwrap();
        assert_eq!(config["mcp_servers"]["arakun"]["command"], "mine");
        assert_eq!(
            codex_config_with_mcp(Some("model = 1"), "arakun", server),
            None
        );
    }

    #[test]
    fn codex_config_adds_the_hint_after_the_users_own() {
        assert_eq!(
            codex_config(None, "hint"),
            Some(serde_json::json!({"developer_instructions": "hint"}))
        );
        let theirs = r#"{"model": "gpt-x", "developer_instructions": "be brief"}"#;
        assert_eq!(
            codex_config(Some(theirs), "hint"),
            Some(
                serde_json::json!({"model": "gpt-x", "developer_instructions": "be brief\n\nhint"})
            )
        );
        assert_eq!(codex_config(Some("not json"), "hint"), None);
        assert_eq!(codex_config(Some("[1]"), "hint"), None);
    }

    #[test]
    fn pinned_models_fill_only_what_the_user_left_out() {
        let mut config = serde_json::json!({});
        pin_models(&mut config, OPENCODE_MODELS);
        assert_eq!(
            config,
            serde_json::json!({
                "enabled_providers": ["opencode-go", "cloudflare-workers-ai"],
                "model": "opencode-go/gemini-4-argon",
                "provider": {
                    "opencode-go": { "whitelist": ["gemini-4-argon", "kimi-k3.1-pro"] },
                    "cloudflare-workers-ai": {
                        "whitelist": ["@cf/deepseek-ai/deepseek-v4.1-flash-1017", "@cf/zai-org/glm-5.3"]
                    },
                },
            })
        );
        let mut theirs = serde_json::json!({
            "model": "anthropic/x",
            "provider": { "opencode-go": { "whitelist": ["y"] } },
        });
        pin_models(&mut theirs, OPENCODE_MODELS);
        assert_eq!(theirs["model"], "anthropic/x");
        assert_eq!(
            theirs["provider"]["opencode-go"]["whitelist"],
            serde_json::json!(["y"])
        );
        assert_eq!(
            theirs["provider"]["cloudflare-workers-ai"]["whitelist"][1],
            "@cf/zai-org/glm-5.3"
        );
        assert_eq!(
            opencode_models(),
            [
                "opencode-go/gemini-4-argon",
                "opencode-go/kimi-k3.1-pro",
                "cloudflare-workers-ai/@cf/deepseek-ai/deepseek-v4.1-flash-1017",
                "cloudflare-workers-ai/@cf/zai-org/glm-5.3",
            ]
        );
    }

    // Windows has no absolute path without a drive letter.
    #[cfg(not(windows))]
    #[test]
    fn devin_credentials_follow_xdg_data_home() {
        let home = Path::new("/home/u");
        assert_eq!(
            devin_credentials(None, home),
            Path::new("/home/u/.local/share/devin/credentials.toml")
        );
        assert_eq!(
            devin_credentials(Some("/data".into()), home),
            Path::new("/data/devin/credentials.toml")
        );
        assert_eq!(
            devin_credentials(Some("relative".into()), home),
            Path::new("/home/u/.local/share/devin/credentials.toml")
        );
    }

    #[test]
    fn antigravity_token_is_under_gemini() {
        assert_eq!(
            antigravity_token(Path::new("/home/u")),
            Path::new("/home/u/.gemini/antigravity-cli/antigravity-oauth-token")
        );
    }

    #[test]
    fn antigravity_signs_in_with_acp_login() {
        let spec = AgentKind::Antigravity.spec();
        assert_eq!(
            command_line(Path::new("/home/u/.local/bin/agy"), spec.login.unwrap()),
            ["/home/u/.local/bin/agy", "acp", "--login"]
        );
        assert_eq!(spec.logout, None);
    }

    #[test]
    fn devin_signs_in_and_out_with_its_auth_command() {
        let bin = Path::new("/home/u/.local/bin/devin");
        let spec = AgentKind::Devin.spec();
        assert_eq!(
            command_line(bin, spec.login.unwrap()),
            ["/home/u/.local/bin/devin", "auth", "login"]
        );
        assert_eq!(
            command_line(bin, spec.logout.unwrap()),
            ["/home/u/.local/bin/devin", "auth", "logout"]
        );
    }

    #[test]
    fn plain_droid_signs_in_and_nothing_signs_it_out() {
        let spec = AgentKind::Droid.spec();
        assert_eq!(
            command_line(Path::new("droid"), spec.login.unwrap()),
            ["droid"]
        );
        assert!(spec.logout.is_none());
    }

    #[test]
    fn cursor_auth_file_is_where_the_cli_looks() {
        let home = Path::new("/home/u");
        assert_eq!(
            cursor_auth_file("linux", None, None, home),
            Path::new("/home/u/.config/cursor/auth.json")
        );
        assert_eq!(
            cursor_auth_file("linux", Some("/cfg".into()), None, home),
            Path::new("/cfg/cursor/auth.json")
        );
        assert_eq!(
            cursor_auth_file("linux", Some("".into()), None, home),
            Path::new("/home/u/.config/cursor/auth.json")
        );
        assert_eq!(
            cursor_auth_file("macos", Some("/cfg".into()), None, home),
            Path::new("/home/u/.cursor/auth.json")
        );
        assert_eq!(
            cursor_auth_file("windows", None, Some("/appdata".into()), home),
            Path::new("/appdata/Cursor/auth.json")
        );
    }

    #[test]
    fn grok_starts_over_stdio_and_the_old_cursor_cli_with_acp() {
        assert_eq!(
            grok_acp_args(Path::new("/home/u/.local/bin/grok")),
            ["agent", "stdio"]
        );
        assert_eq!(
            grok_acp_args(Path::new("/home/u/.local/bin/cursor-agent")),
            ["acp"]
        );
        assert_eq!(grok_acp_args(Path::new("C:/bin/cursor-agent.cmd")), ["acp"]);
    }

    #[test]
    fn grok_home_is_grok_home_when_absolute() {
        let home = Path::new("/home/u");
        // `/g` has no drive, so it is not absolute on Windows.
        let abs = std::env::temp_dir().join("g");
        assert_eq!(grok_home(None, home), home.join(".grok"));
        assert_eq!(grok_home(Some(abs.clone().into()), home), abs);
        assert_eq!(grok_home(Some("rel".into()), home), home.join(".grok"));
    }

    #[cfg(unix)]
    #[test]
    fn grok_own_home_is_never_wider_than_its_folder() {
        let home = Path::new("/home/u");
        assert_eq!(
            grok_own_home(Some("/data/grok".into()), home),
            Some("/data/grok".into())
        );
        assert_eq!(grok_own_home(None, home), Some("/home/u/.grok".into()));
        assert_eq!(grok_own_home(Some("/home/u/.config".into()), home), None);
        assert_eq!(grok_own_home(Some("/home/u".into()), home), None);
        assert_eq!(grok_own_home(Some("/".into()), home), None);
    }

    #[test]
    fn grok_is_signed_in_when_its_auth_file_names_a_session() {
        assert!(grok_auth_signed_in(br#"{"cursor::session":{"t":"x"}}"#));
        assert!(!grok_auth_signed_in(b"{}"));
        assert!(!grok_auth_signed_in(b"not json"));
    }

    #[test]
    fn cursor_is_signed_out_when_its_auth_file_says_so() {
        assert!(cursor_auth_signed_in(
            br#"{"accessToken":"x","refreshToken":"y"}"#
        ));
        assert!(cursor_auth_signed_in(br#"{"storedIn":"os-secret-store"}"#));
        assert!(!cursor_auth_signed_in(br#"{"signedOut":true}"#));
        assert!(!cursor_auth_signed_in(b"not json"));
    }
}
