//! Keeps the services an agent has by itself out of a bot's sessions. A bot
//! may use what the person connected to it, through Arakun; a Slack the
//! person has in their own Codex would answer it without a question.
//!
//! Nothing of the person's is written to: each agent is told for that one
//! session, in the way it has for it. Claude Code is told in `service.rs`.
//! An agent without such a way gets no services from Arakun, and what it has
//! by itself is not held.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::store;
use crate::agent::AgentKind;
use crate::agent::launch::LaunchSpec;
use crate::agent::secret::{McpCommand, OWN_TOOLS, SERVER};
use crate::stored::{self, Keep};

const CODEX_VAR: &str = "CODEX_CONFIG";
const OPENCODE_VAR: &str = "OPENCODE_CONFIG_CONTENT";

/// Whether a bot on `kind` may use the services the person signed in to in
/// Arakun: those it has by itself can be kept out.
pub fn can_hold(kind: AgentKind) -> bool {
    matches!(
        kind,
        AgentKind::Claude | AgentKind::Codex | AgentKind::OpenCode | AgentKind::Droid
    )
}

/// Has the agent that `spec` starts in `cwd` leave out its own services, and
/// take Arakun's `server`, which gets the variables in `held`. An error means
/// it can't be told, so it must not start for a bot. Blocking, seconds.
pub fn keep_out(
    kind: AgentKind,
    spec: &mut LaunchSpec,
    mut server: Option<&mut McpCommand>,
    held: &[(String, OsString)],
    cwd: &Path,
) -> Result<(), String> {
    let mut env = Vec::new();
    for (name, value) in held {
        let value = value.to_str();
        let value = value.ok_or_else(|| format!("{name} is not valid Unicode"))?;
        env.push((name.clone(), value.to_string()));
    }
    if let Some(server) = &mut server {
        server.env.extend(env.iter().cloned());
    }
    match kind {
        AgentKind::Codex => {
            let mut names = Vec::new();
            for file in codex_files(cwd) {
                names.extend(codex_servers(&file)?);
            }
            let config = codex(variable(spec, CODEX_VAR).as_deref(), &names, &env)?;
            set(spec, CODEX_VAR, config.to_string());
        }
        AgentKind::OpenCode => {
            let theirs = opencode_config(spec, cwd)?;
            let config = opencode(variable(spec, OPENCODE_VAR).as_deref(), &theirs)?;
            set(spec, OPENCODE_VAR, config.to_string());
        }
        AgentKind::Droid => {
            let (file, mark) = droid_settings(&store::root())?;
            if let Some(server) = server {
                server.args.push(mark);
            }
            spec.args.push("--settings".into());
            spec.args.push(file.display().to_string());
        }
        _ => {}
    }
    Ok(())
}

/// `name` as the agent gets it: from `spec`, else from Arakun's environment.
fn variable(spec: &LaunchSpec, name: &str) -> Option<String> {
    let set = spec.env.iter().rev().find(|(k, _)| k == name);
    match set {
        Some((_, v)) => v.to_str().map(String::from),
        None => std::env::var(name).ok(),
    }
}

fn set(spec: &mut LaunchSpec, name: &str, value: String) {
    spec.env.retain(|(k, _)| k != name);
    spec.env.push((name.into(), OsString::from(value)));
}

/// The JSON object in `raw`, a variable of the agent's; an empty one when it
/// is not set.
fn object(name: &str, raw: Option<&str>) -> Result<Value, String> {
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return Ok(json!({}));
    };
    serde_json::from_str::<Value>(raw)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| format!("{name} is not a JSON object"))
}

// ---- Codex ----

/// The files Codex reads its servers from for a session in `cwd`. The adapter
/// trusts the folder, so a project's own count too.
fn codex_files(cwd: &Path) -> Vec<PathBuf> {
    let home = std::env::var_os("CODEX_HOME")
        .filter(|h| !h.is_empty())
        .map_or_else(|| crate::platform::home().join(".codex"), PathBuf::from);
    let mut files = vec![home.join("config.toml")];
    if cfg!(windows) {
        let data = std::env::var_os("ProgramData").filter(|d| !d.is_empty());
        let data = data.map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
        files.push(data.join(r"OpenAI\Codex\config.toml"));
    } else {
        files.push("/etc/codex/config.toml".into());
    }
    files.extend(cwd.ancestors().map(|d| d.join(".codex/config.toml")));
    files
}

/// The names of the MCP servers in the config at `file`.
fn codex_servers(file: &Path) -> Result<Vec<String>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("could not read {}: {e}", file.display())),
    };
    // The parse error is left out: it quotes the file, which may hold keys.
    let config: toml::Table =
        toml::from_str(&text).map_err(|_| format!("{} is not valid TOML", file.display()))?;
    let servers = config.get("mcp_servers").and_then(|v| v.as_table());
    Ok(servers
        .into_iter()
        .flat_map(|t| t.keys().cloned())
        .collect())
}

/// `raw`, the settings Codex gets over its own, with the servers in `names`,
/// the connected apps and the plugins off, and no second question for a tool
/// of a service: Arakun asks. Arakun's server is in there already, and gets
/// `env` too.
fn codex(raw: Option<&str>, names: &[String], env: &[(String, String)]) -> Result<Value, String> {
    let mut config = object(CODEX_VAR, raw)?;
    for part in ["mcp_servers", "features"] {
        if !config[part].is_object() {
            config[part] = json!({});
        }
    }
    for name in names.iter().filter(|n| *n != SERVER) {
        config["mcp_servers"][name] = json!({"enabled": false});
    }
    if config["mcp_servers"][SERVER].is_object() {
        let server = &mut config["mcp_servers"][SERVER];
        server["default_tools_approval_mode"] = "approve".into();
        // Arakun's own run commands: Codex asks as in any session.
        for tool in OWN_TOOLS {
            server["tools"][tool]["approval_mode"] = "auto".into();
        }
        for (name, value) in env {
            server["env"][name] = value.as_str().into();
        }
    }
    config["features"]["apps"] = false.into();
    config["features"]["plugins"] = false.into();
    Ok(config)
}

// ---- OpenCode ----

/// OpenCode's settings for a session in `cwd`, all its files together. They
/// may hold keys: never log or save them.
fn opencode_config(spec: &LaunchSpec, cwd: &Path) -> Result<Value, String> {
    let mut cmd = crate::platform::command(&spec.program);
    cmd.args(["debug", "config"]).current_dir(cwd);
    for name in &spec.unset {
        cmd.env_remove(name);
    }
    cmd.envs(spec.env.iter().map(|(k, v)| (k, v)));
    let failed = |why: String| format!("could not read OpenCode's settings: {why}");
    let out = crate::platform::output_within(&mut cmd, None, Duration::from_secs(30))
        .map_err(|e| failed(e.to_string()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    // A plugin may print lines of its own before it.
    let config = text
        .match_indices('{')
        .filter(|(i, _)| *i == 0 || text[..*i].ends_with('\n'))
        .find_map(|(i, _)| serde_json::from_str::<Value>(text[i..].trim()).ok());
    config
        .filter(Value::is_object)
        .ok_or_else(|| failed(format!("it ended with {}", out.status)))
}

/// `raw`, the settings OpenCode gets over its own, with every server of
/// `theirs` off. Its second version lists them one level deeper, and has a
/// switch the other way around.
fn opencode(raw: Option<&str>, theirs: &Value) -> Result<Value, String> {
    let mut config = object(OPENCODE_VAR, raw)?;
    let off = |config: &mut Value, all: &Value, switch: (&str, bool)| {
        for (name, server) in all.as_object().into_iter().flatten() {
            if server.is_object() {
                config[name][switch.0] = switch.1.into();
            }
        }
    };
    let deeper = &theirs["mcp"]["servers"];
    // A server of the first version may be called `servers` too.
    if deeper.is_object() && deeper["type"].is_null() {
        off(&mut config["mcp"]["servers"], deeper, ("disabled", true));
    } else {
        off(&mut config["mcp"], &theirs["mcp"], ("enabled", false));
    }
    if config["mcp"].is_null() {
        config.as_object_mut().map(|c| c.remove("mcp"));
    }
    Ok(config)
}

// ---- Droid ----

/// A settings file that has Droid take no server but the one with the mark in
/// its arguments, and that mark. Droid matches the words of a command, not
/// its name, so the mark is one nobody else writes. The same for every
/// session.
fn droid_settings(root: &Path) -> Result<(PathBuf, String), String> {
    let file = stored::File::<Value>::at(root.join("droid.json"), Keep::Cache, true);
    let mark = file
        .edit(|v| {
            let now = v["mcpPolicy"]["allowlist"][0].as_str();
            if let Some(mark) = now.filter(|m| m.len() >= 16) {
                let mark = mark.to_string();
                let good = droid_policy(&mark);
                // The saver puts a version beside it.
                let changed = v["mcpPolicy"] != good["mcpPolicy"];
                *v = good;
                return (changed, Ok(mark));
            }
            let mut bytes = [0u8; 12];
            if let Err(e) = getrandom::fill(&mut bytes) {
                return (false, Err(e.to_string()));
            }
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let mark = format!("held{hex}");
            *v = droid_policy(&mark);
            (true, Ok(mark))
        })
        .map_err(|e| e.to_string())??;
    Ok((file.path(), mark))
}

fn droid_policy(mark: &str) -> Value {
    json!({"mcpPolicy": {"enabled": true, "allowlist": [mark]}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arakun-own-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn codex_starts_without_its_servers_apps_and_plugins() {
        let dir = scratch("codex");
        let file = dir.join("config.toml");
        assert_eq!(codex_servers(&file), Ok(Vec::new()));
        std::fs::write(
            &file,
            "model = \"x\"\n[mcp_servers.\"my slack\"]\nurl = \"https://x\"\n[mcp_servers.notes]\ncommand = \"n\"\n[mcp_servers.notes.env]\nKEY = \"s3cret\"\n",
        )
        .unwrap();
        let names = codex_servers(&file).unwrap();
        assert_eq!(names, ["my slack", "notes"]);

        let raw = json!({
            "developer_instructions": "hint",
            "mcp_servers": {"arakun": {"command": "arakun", "env": {"TOKEN": "t"}}},
        })
        .to_string();
        let env = [("ARAKUN_HELD_BOT".to_string(), "pip".to_string())];
        let c = codex(Some(&raw), &names, &env).unwrap();
        assert_eq!(c["developer_instructions"], "hint");
        assert_eq!(c["mcp_servers"]["my slack"], json!({"enabled": false}));
        assert_eq!(c["mcp_servers"]["notes"]["enabled"], false);
        assert_eq!(c["mcp_servers"]["arakun"]["command"], "arakun");
        assert_eq!(
            c["mcp_servers"]["arakun"]["default_tools_approval_mode"],
            "approve"
        );
        // What it runs with a secret is asked for, and held.
        let run = &c["mcp_servers"]["arakun"]["tools"]["run_with_secrets"];
        assert_eq!(run["approval_mode"], "auto");
        assert_eq!(
            c["mcp_servers"]["arakun"]["env"],
            json!({"TOKEN": "t", "ARAKUN_HELD_BOT": "pip"})
        );
        assert_eq!(c["features"], json!({"apps": false, "plugins": false}));
        // One the person calls like Arakun's does not turn Arakun's off.
        let c = codex(Some(&raw), &["arakun".into()], &[]).unwrap();
        assert!(c["mcp_servers"]["arakun"].get("enabled").is_none());

        assert!(codex(Some("[1]"), &names, &[]).is_err());
        std::fs::write(&file, "KEY = s3cret").unwrap();
        let why = codex_servers(&file).unwrap_err();
        assert!(!why.contains("s3cret"), "{why}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_project_above_the_folder_counts_too() {
        let files = codex_files(Path::new("/w/repo/sub"));
        for dir in ["/w/repo/sub", "/w/repo", "/w"] {
            assert!(files.contains(&Path::new(dir).join(".codex/config.toml")));
        }
    }

    #[test]
    fn opencode_starts_without_its_servers_in_either_version() {
        let raw = json!({"instructions": ["a.md"]}).to_string();
        let one = json!({"mcp": {"notes": {"type": "local"}, "slack": {"enabled": true}}});
        assert_eq!(
            opencode(Some(&raw), &one).unwrap(),
            json!({
                "instructions": ["a.md"],
                "mcp": {"notes": {"enabled": false}, "slack": {"enabled": false}},
            })
        );
        let two = json!({"mcp": {"servers": {"notes": {"command": ["n"]}}}});
        assert_eq!(
            opencode(None, &two).unwrap(),
            json!({"mcp": {"servers": {"notes": {"disabled": true}}}})
        );
        assert_eq!(opencode(None, &json!({})).unwrap(), json!({}));
        assert!(opencode(Some("// a comment"), &one).is_err());
    }

    #[test]
    fn droid_takes_only_the_server_with_the_mark() {
        let dir = scratch("droid");
        let (file, mark) = droid_settings(&dir).unwrap();
        let read = || {
            let saved: Value = crate::durable::load_json(&file).unwrap();
            json!({"mcpPolicy": saved["mcpPolicy"]})
        };
        assert!(mark.len() > 20 && mark.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(read(), droid_policy(&mark));
        assert_eq!(droid_settings(&dir).unwrap().1, mark);
        // One edited by hand is put right.
        std::fs::write(
            &file,
            json!({"mcpPolicy": {"enabled": false, "allowlist": [mark, "npx"]}}).to_string(),
        )
        .unwrap();
        assert_eq!(droid_settings(&dir).unwrap().1, mark);
        assert_eq!(read(), droid_policy(&mark));
        let _ = std::fs::remove_dir_all(dir);
    }
}
